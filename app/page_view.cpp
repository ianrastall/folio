#include "page_view.hpp"

#include <folio/book_view_model.hpp>

#include <titania/theme.hpp>

#include <QAction>
#include <QClipboard>
#include <QContextMenuEvent>
#include <QGuiApplication>
#include <QMenu>
#include <QPainter>
#include <QScrollBar>
#include <QWheelEvent>

#include <algorithm>
#include <cmath>
#include <set>

namespace {

constexpr double lineStep = 48;
constexpr double maxPixels = 48'000'000;
constexpr int dragThreshold = 3;
constexpr int prefetch = 2; // pages drawn beyond each end of the view
constexpr int keep = 4;     // pages kept beyond each end of the view

}

folio::ui::PageView::PageView(BookViewModel& book, QWidget* parent)
    : QAbstractScrollArea(parent)
    , book_(book)
{
    setFrameShape(QFrame::NoFrame);
    setFocusPolicy(Qt::StrongFocus);
    viewport()->setBackgroundRole(QPalette::Window);
    viewport()->setMouseTracking(false);
    setAccessibleName(QStringLiteral("Pages"));
    lastWheelStep_.start();

    connect(&book_, &BookViewModel::layoutChanged, this, &PageView::relayout);
    connect(&book_, &BookViewModel::stateChanged, this, &PageView::relayout);
    connect(&book_, &BookViewModel::pageRendered, this, [this](int page, const QImage& image) {
        images_[page] = image;
        failures_.erase(page);
        viewport()->update();
        requestPages();
    });
    connect(&book_, &BookViewModel::pageFailed, this, [this](int page, const QString& message) {
        failures_[page] = message;
        viewport()->update();
        if (!reportedProblem_) {
            reportedProblem_ = true;
            emit renderProblem(message);
        }
    });
    connect(&book_, &BookViewModel::selectionChanged, viewport(), qOverload<>(&QWidget::update));
    connect(&book_, &BookViewModel::searchChanged, viewport(), qOverload<>(&QWidget::update));
    connect(&book_, &BookViewModel::currentHitChanged, this, &PageView::showCurrentHit);

    // Actual size moves a row at a time, whatever moves the scroll bar.
    connect(verticalScrollBar(), &QScrollBar::actionTriggered, this, [this](int action) {
        if (!layout_.snapped()) {
            return;
        }
        int direction = 0;
        if (action == QAbstractSlider::SliderSingleStepAdd || action == QAbstractSlider::SliderPageStepAdd) {
            direction = 1;
        } else if (action == QAbstractSlider::SliderSingleStepSub || action == QAbstractSlider::SliderPageStepSub) {
            direction = -1;
        }
        if (direction != 0) {
            const int page = layout_.pageAt(offset() + 1);
            const int target = direction > 0 ? layout_.rowEnd(page) + 1 : layout_.rowStart(std::max(0, page - 1));
            const int clamped = std::clamp(target, 0, layout_.pageCount() - 1);
            verticalScrollBar()->setSliderPosition(
                static_cast<int>(std::lround(layout_.offsetFor(clamped, 0, viewport()->height()))));
        }
    });
    connect(verticalScrollBar(), &QScrollBar::sliderReleased, this, &PageView::snapToNearestRow);

    relayout();
}

double folio::ui::PageView::offset() const
{
    return verticalScrollBar()->value();
}

QPointF folio::ui::PageView::origin() const
{
    return {static_cast<double>(horizontalScrollBar()->value()), offset()};
}

QRectF folio::ui::PageView::viewRect(int page) const
{
    return layout_.pageRect(page).translated(-origin());
}

int folio::ui::PageView::currentPage() const
{
    return layout_.isEmpty() ? 0 : layout_.pageAt(offset() + 0.4 * viewport()->height());
}

void folio::ui::PageView::relayout()
{
    if (book_.state() != BookViewModel::State::Open || !book_.isPaged()) {
        layout_ = {};
        laidOut_ = false;
        updateScrollBars();
        viewport()->update();
        return;
    }
    const QSizeF size = viewport()->size();
    if (size.width() < 1 || size.height() < 1) {
        return;
    }
    // Keep the place: the top page and how far into its row the view is.
    int top = 0;
    double fraction = 0;
    double across = 0.5;
    if (laidOut_ && !layout_.isEmpty()) {
        top = layout_.pageAt(offset() + 1);
        fraction = layout_.fractionAt(offset());
        if (const int range = horizontalScrollBar()->maximum(); range > 0) {
            across = static_cast<double>(horizontalScrollBar()->value()) / range;
        }
    } else if (const auto position = book_.initialPosition(); position && !restored_) {
        top = static_cast<int>(position->index);
        fraction = position->fraction;
    }
    layout_.compute(book_.pageSizes(), size, book_.zoom(), book_.twoPages(), book_.rightToLeft());
    laidOut_ = true;
    restored_ = true;
    updateScrollBars();
    horizontalScrollBar()->setValue(static_cast<int>(std::lround(across * horizontalScrollBar()->maximum())));
    scrollTo(layout_.offsetFor(top, fraction, size.height()));
    reportPlace();
    requestPages();
    viewport()->update();
}

void folio::ui::PageView::updateScrollBars()
{
    const QSize size = viewport()->size();
    const QSizeF extent = layout_.extent();
    QScrollBar* vertical = verticalScrollBar();
    QScrollBar* horizontal = horizontalScrollBar();
    vertical->setRange(0, std::max(0, static_cast<int>(std::ceil(extent.height())) - size.height()));
    vertical->setPageStep(static_cast<int>(size.height() * 0.9));
    vertical->setSingleStep(static_cast<int>(lineStep));
    horizontal->setRange(0, std::max(0, static_cast<int>(std::ceil(extent.width())) - size.width()));
    horizontal->setPageStep(static_cast<int>(size.width() * 0.9));
    horizontal->setSingleStep(static_cast<int>(lineStep));
}

void folio::ui::PageView::scrollTo(double y)
{
    verticalScrollBar()->setValue(static_cast<int>(std::lround(y)));
}

void folio::ui::PageView::scrollBy(double dy)
{
    scrollTo(offset() + dy);
}

void folio::ui::PageView::stepRow(int direction)
{
    verticalScrollBar()->triggerAction(
        direction > 0 ? QAbstractSlider::SliderSingleStepAdd : QAbstractSlider::SliderSingleStepSub);
}

void folio::ui::PageView::snapToNearestRow()
{
    if (layout_.snapped() && !layout_.isEmpty()) {
        goToPage(layout_.pageAt(offset() + viewport()->height() / 2.0));
    }
}

void folio::ui::PageView::scrollContentsBy(int, int)
{
    reportPlace();
    requestPages();
    viewport()->update();
}

void folio::ui::PageView::reportPlace()
{
    if (layout_.isEmpty()) {
        return;
    }
    const int top = layout_.pageAt(offset() + 1);
    const int current = currentPage();
    book_.setPlace(top, layout_.fractionAt(offset()), current, layout_.rowEnd(current), layout_.scale(current));
}

void folio::ui::PageView::requestPages()
{
    if (layout_.isEmpty()) {
        return;
    }
    const int count = layout_.pageCount();
    const int first = layout_.pageAt(offset());
    const int last = layout_.rowEnd(layout_.lastPageAbove(offset() + viewport()->height()));
    const int current = currentPage();
    const double ratio = devicePixelRatioF();

    std::vector<std::pair<int, BookViewModel::RenderRequest>> wanted;
    for (int page = std::max(0, first - prefetch); page <= std::min(count - 1, last + prefetch); ++page) {
        const QRectF rect = layout_.pageRect(page).adjusted(1, 1, -1, -1);
        double width = std::max(1.0, rect.width() * ratio);
        double height = std::max(1.0, rect.height() * ratio);
        if (width * height > maxPixels) {
            const double shrink = std::sqrt(maxPixels / (width * height));
            width *= shrink;
            height *= shrink;
        }
        const int w = static_cast<int>(std::lround(width));
        const int h = static_cast<int>(std::lround(height));
        const auto image = images_.find(page);
        if (failures_.contains(page) || (image != images_.end() && image->second.width() == w)) {
            continue;
        }
        wanted.emplace_back(std::abs(page - current), BookViewModel::RenderRequest{page, w, h});
    }
    std::ranges::stable_sort(wanted, {}, &std::pair<int, BookViewModel::RenderRequest>::first);
    std::vector<BookViewModel::RenderRequest> requests;
    for (const auto& [distance, request] : wanted) {
        requests.push_back(request);
    }
    book_.setWantedPages(std::move(requests));

    // Pages well out of view give their memory back.
    std::erase_if(images_, [&](const auto& entry) { return entry.first < first - keep || entry.first > last + keep; });
}

void folio::ui::PageView::paintEvent(QPaintEvent*)
{
    QPainter painter(viewport());
    if (layout_.isEmpty()) {
        return;
    }
    painter.setRenderHint(QPainter::SmoothPixmapTransform);
    const QColor accent = titania::effectiveAccent();
    const QPalette& colors = palette();
    const int first = layout_.pageAt(offset());
    const int last = layout_.rowEnd(layout_.lastPageAbove(offset() + viewport()->height()));
    const auto& hits = book_.searchResults()->hits();

    const auto mark = [&](const QRectF& page, const std::vector<core::Rect>& rects, double opacity, bool outline) {
        QColor fill = accent;
        fill.setAlphaF(static_cast<float>(opacity));
        for (const auto& r : rects) {
            const QRectF area(page.left() + r.left * page.width(), page.top() + r.top * page.height(),
                std::max(1.0, (r.right - r.left) * page.width()), std::max(1.0, (r.bottom - r.top) * page.height()));
            painter.fillRect(area, fill);
            if (outline) {
                painter.setPen(QPen(accent, 2));
                painter.setBrush(Qt::NoBrush);
                painter.drawRect(area);
            }
        }
    };

    for (int page = first; page <= last && page < layout_.pageCount(); ++page) {
        const QRectF outer = viewRect(page);
        const QRectF inner = outer.adjusted(1, 1, -1, -1);
        painter.setPen(QPen(colors.color(QPalette::Mid), 1));
        painter.setBrush(colors.color(QPalette::Base));
        painter.drawRect(outer.adjusted(0.5, 0.5, -0.5, -0.5));
        if (const auto image = images_.find(page); image != images_.end()) {
            painter.drawImage(inner, image->second);
        } else if (const auto failure = failures_.find(page); failure != failures_.end()) {
            painter.setPen(colors.color(QPalette::PlaceholderText));
            painter.drawText(inner, Qt::AlignCenter | Qt::TextWordWrap, QStringLiteral("This page could not be drawn."));
        }
        for (std::size_t i = 0; i < hits.size(); ++i) {
            if (hits[i].page == page) {
                const bool current = static_cast<int>(i) == book_.currentHit();
                mark(inner, hits[i].rects, current ? 0.45 : 0.25, current);
            }
        }
        if (book_.selectionPage() == page) {
            mark(inner, book_.selection().rects, 0.35, false);
        }
    }
}

void folio::ui::PageView::resizeEvent(QResizeEvent* event)
{
    QAbstractScrollArea::resizeEvent(event);
    relayout();
}

void folio::ui::PageView::changeEvent(QEvent* event)
{
    QAbstractScrollArea::changeEvent(event);
    if (event->type() == QEvent::PaletteChange || event->type() == QEvent::StyleChange) {
        viewport()->update();
    }
}

void folio::ui::PageView::wheelEvent(QWheelEvent* event)
{
    const int delta = event->angleDelta().y();
    if (event->modifiers().testFlag(Qt::ControlModifier)) {
        wheelAccumulator_ += delta;
        if (std::abs(wheelAccumulator_) >= 120) {
            stepZoom(wheelAccumulator_ > 0 ? 1 : -1);
            wheelAccumulator_ = 0;
        }
        event->accept();
        return;
    }
    if (layout_.snapped() && delta != 0) {
        wheelAccumulator_ += delta;
        if (std::abs(wheelAccumulator_) >= 120 && lastWheelStep_.elapsed() >= 120) {
            stepRow(wheelAccumulator_ > 0 ? -1 : 1);
            lastWheelStep_.restart();
            wheelAccumulator_ = 0;
        }
        event->accept();
        return;
    }
    wheelAccumulator_ = 0;
    QAbstractScrollArea::wheelEvent(event);
}

void folio::ui::PageView::keyPressEvent(QKeyEvent* event)
{
    switch (event->key()) {
    case Qt::Key_Space:
        verticalScrollBar()->triggerAction(event->modifiers().testFlag(Qt::ShiftModifier)
                ? QAbstractSlider::SliderPageStepSub
                : QAbstractSlider::SliderPageStepAdd);
        return;
    default:
        QAbstractScrollArea::keyPressEvent(event);
    }
}

std::optional<std::pair<int, QPointF>> folio::ui::PageView::pagePoint(QPointF point, int onlyPage) const
{
    if (layout_.isEmpty()) {
        return std::nullopt;
    }
    const int page = onlyPage >= 0 ? onlyPage : layout_.pageUnder(point + origin());
    if (page < 0) {
        return std::nullopt;
    }
    const QRectF rect = viewRect(page).adjusted(1, 1, -1, -1);
    return std::pair{page,
        QPointF(std::clamp((point.x() - rect.left()) / rect.width(), 0.0, 1.0),
            std::clamp((point.y() - rect.top()) / rect.height(), 0.0, 1.0))};
}

void folio::ui::PageView::mousePressEvent(QMouseEvent* event)
{
    if (event->button() != Qt::LeftButton) {
        QAbstractScrollArea::mousePressEvent(event);
        return;
    }
    dragging_ = false;
    pressPage_ = -1;
    pressPoint_ = event->position().toPoint();
    if (const auto hit = pagePoint(event->position())) {
        pressPage_ = hit->first;
        pressFraction_ = hit->second;
    }
}

void folio::ui::PageView::mouseMoveEvent(QMouseEvent* event)
{
    if (pressPage_ < 0 || !event->buttons().testFlag(Qt::LeftButton)) {
        return;
    }
    if (!dragging_ && (event->position().toPoint() - pressPoint_).manhattanLength() < dragThreshold) {
        return;
    }
    dragging_ = true;
    // A selection stays within the page it started on.
    if (const auto hit = pagePoint(event->position(), pressPage_)) {
        book_.select(pressPage_, pressFraction_, hit->second, false);
    }
}

void folio::ui::PageView::mouseReleaseEvent(QMouseEvent* event)
{
    if (event->button() == Qt::LeftButton && !dragging_) {
        book_.clearSelection();
    }
    dragging_ = false;
    pressPage_ = -1;
}

void folio::ui::PageView::mouseDoubleClickEvent(QMouseEvent* event)
{
    if (event->button() != Qt::LeftButton) {
        return;
    }
    if (const auto hit = pagePoint(event->position())) {
        book_.select(hit->first, hit->second, hit->second, true);
    }
    // The release that follows must not clear the word just selected.
    dragging_ = true;
}

void folio::ui::PageView::contextMenuEvent(QContextMenuEvent* event)
{
    QMenu menu(this);
    QAction* copy = menu.addAction(QStringLiteral("Copy"), this, &PageView::copySelection);
    copy->setShortcut(QKeySequence::Copy);
    copy->setEnabled(book_.hasSelection());
    menu.exec(event->globalPos());
}

void folio::ui::PageView::copySelection()
{
    if (book_.hasSelection()) {
        QGuiApplication::clipboard()->setText(book_.selectedText());
    }
}

void folio::ui::PageView::goToPage(int page)
{
    if (layout_.isEmpty()) {
        return;
    }
    scrollTo(layout_.offsetFor(std::clamp(page, 0, layout_.pageCount() - 1), 0, viewport()->height()));
}

void folio::ui::PageView::nextPage()
{
    if (layout_.isEmpty()) {
        return;
    }
    const int next = layout_.rowEnd(currentPage()) + 1;
    if (next < layout_.pageCount()) {
        goToPage(next);
    } else {
        goToEnd();
    }
}

void folio::ui::PageView::previousPage()
{
    if (layout_.isEmpty()) {
        return;
    }
    const int current = currentPage();
    if (current > 0) {
        goToPage(layout_.rowStart(current - 1));
    } else {
        goToStart();
    }
}

void folio::ui::PageView::nextChapter()
{
    const auto* info = book_.info();
    if (!info || layout_.isEmpty()) {
        return;
    }
    const int end = layout_.rowEnd(currentPage());
    std::optional<int> next;
    for (const auto& entry : info->toc) {
        if (entry.targetIndex && static_cast<int>(*entry.targetIndex) > end) {
            next = std::min(next.value_or(INT_MAX), static_cast<int>(*entry.targetIndex));
        }
    }
    if (next) {
        goToPage(*next);
    }
}

void folio::ui::PageView::previousChapter()
{
    const auto* info = book_.info();
    if (!info || layout_.isEmpty()) {
        return;
    }
    const int start = layout_.rowStart(currentPage());
    std::optional<int> previous;
    for (const auto& entry : info->toc) {
        if (entry.targetIndex && static_cast<int>(*entry.targetIndex) < start) {
            previous = std::max(previous.value_or(-1), static_cast<int>(*entry.targetIndex));
        }
    }
    goToPage(previous.value_or(0));
}

void folio::ui::PageView::goToStart()
{
    scrollTo(0);
}

void folio::ui::PageView::goToEnd()
{
    scrollTo(verticalScrollBar()->maximum());
}

void folio::ui::PageView::stepZoom(int direction)
{
    if (layout_.isEmpty()) {
        return;
    }
    book_.setZoom(PageLayout::steppedZoom(layout_.scale(currentPage()), direction));
}

void folio::ui::PageView::zoomIn()
{
    stepZoom(1);
}

void folio::ui::PageView::zoomOut()
{
    stepZoom(-1);
}

void folio::ui::PageView::showCurrentHit()
{
    viewport()->update();
    const int index = book_.currentHit();
    const auto& hits = book_.searchResults()->hits();
    if (layout_.isEmpty() || index < 0 || index >= static_cast<int>(hits.size())) {
        return;
    }
    const auto& hit = hits[static_cast<std::size_t>(index)];
    if (layout_.snapped()) {
        goToPage(hit.page);
        return;
    }
    double top = 0;
    double left = 0;
    if (!hit.rects.empty()) {
        top = std::ranges::min(hit.rects, {}, &core::Rect::top).top;
        left = std::ranges::min(hit.rects, {}, &core::Rect::left).left;
    }
    const QRectF page = layout_.pageRect(hit.page);
    scrollTo(page.top() + top * page.height() - viewport()->height() / 3.0);
    if (layout_.extent().width() > viewport()->width()) {
        horizontalScrollBar()->setValue(
            static_cast<int>(std::lround(page.left() + left * page.width() - viewport()->width() / 3.0)));
    }
}
