#include "reflowable_view.hpp"

#include <folio/book_view_model.hpp>
#include <folio/reading_settings.hpp>
#include <folio/reflowable_reader.hpp>

#include <titania/theme.hpp>

#include <QClipboard>
#include <QContextMenuEvent>
#include <QDesktopServices>
#include <QGuiApplication>
#include <QMenu>
#include <QPainter>
#include <QUrl>
#include <QWheelEvent>

#include <algorithm>

namespace {

constexpr int dragThreshold = 3;

}

folio::ui::ReflowableView::ReflowableView(BookViewModel& book, QWidget* parent)
    : QWidget(parent)
    , book_(book)
    , reader_(*book.reflowable())
{
    setFocusPolicy(Qt::StrongFocus);
    setBackgroundRole(QPalette::Window);
    setAutoFillBackground(true);
    setMouseTracking(true);
    setAccessibleName(book.title());
    wheelTime_.start();

    connect(&reader_, &ReflowableReader::shown, this, [this] {
        clearSelection();
        update();
    });
    connect(&reader_, &ReflowableReader::problem, this, &ReflowableView::problem);
    connect(&reader_, &ReflowableReader::externalLink, this,
        [](const QString& url) { QDesktopServices::openUrl(QUrl(url)); });
    connect(&book_, &BookViewModel::currentHitChanged, this, &ReflowableView::showCurrentHit);
    updateColors();
}

bool folio::ui::ReflowableView::isShown() const
{
    return reader_.isShown();
}

void folio::ui::ReflowableView::updateColors()
{
    book_.setReadingColors(palette().color(QPalette::WindowText), titania::linkColor(titania::effectiveAccent()));
}

void folio::ui::ReflowableView::updateView()
{
    if (isVisible()) {
        reader_.setView(size(), devicePixelRatioF());
    }
}

void folio::ui::ReflowableView::resizeEvent(QResizeEvent* event)
{
    QWidget::resizeEvent(event);
    updateView();
}

void folio::ui::ReflowableView::showEvent(QShowEvent* event)
{
    QWidget::showEvent(event);
    updateView();
}

void folio::ui::ReflowableView::changeEvent(QEvent* event)
{
    QWidget::changeEvent(event);
    if (event->type() == QEvent::PaletteChange || event->type() == QEvent::StyleChange) {
        updateColors();
    } else if (event->type() == QEvent::DevicePixelRatioChange) {
        updateView();
    }
}

void folio::ui::ReflowableView::paintEvent(QPaintEvent*)
{
    QPainter painter(this);
    if (!reader_.isShown()) {
        painter.setPen(palette().color(QPalette::PlaceholderText));
        painter.drawText(rect(), Qt::AlignCenter, QStringLiteral("Laying out the book"));
        return;
    }
    const QImage& image = reader_.image();
    if (!image.isNull()) {
        painter.drawImage(QPointF(0, 0), image);
    }
    const QColor accent = titania::effectiveAccent();
    const auto fill = [&](const QRectF& area, double opacity) {
        QColor color = accent;
        color.setAlphaF(static_cast<float>(opacity));
        painter.fillRect(area, color);
    };
    const int current = reader_.currentMatchOrdinal();
    for (const auto& match : reader_.matches()) {
        const bool isCurrent = match.ordinal == current;
        for (const QRectF& area : match.rects) {
            fill(area, isCurrent ? 0.45 : 0.25);
            if (isCurrent) {
                painter.setPen(QPen(accent, 2));
                painter.setBrush(Qt::NoBrush);
                painter.drawRect(area);
            }
        }
    }
    if (selectionFrom_ >= 0) {
        const auto& runs = reader_.runs();
        for (int i = std::min(selectionFrom_, selectionTo_); i <= std::max(selectionFrom_, selectionTo_); ++i) {
            fill(runs[static_cast<std::size_t>(i)].rect, 0.35);
        }
    }
}

void folio::ui::ReflowableView::wheelEvent(QWheelEvent* event)
{
    const QPoint delta = event->angleDelta();
    const int amount = std::abs(delta.y()) >= std::abs(delta.x()) ? delta.y() : delta.x();
    if (event->modifiers().testFlag(Qt::ControlModifier)) {
        if (amount != 0) {
            amount > 0 ? zoomIn() : zoomOut();
        }
        event->accept();
        return;
    }
    // A page per notch, at most one every 250 ms, as in Jupiter Folio.
    if (wheelTime_.elapsed() > 400) {
        wheelTotal_ = 0;
    }
    wheelTotal_ += amount;
    if (std::abs(wheelTotal_) >= 60 && wheelTime_.elapsed() > 250) {
        wheelTime_.restart();
        wheelTotal_ < 0 ? nextPage() : previousPage();
        wheelTotal_ = 0;
    }
    event->accept();
}

void folio::ui::ReflowableView::keyPressEvent(QKeyEvent* event)
{
    switch (event->key()) {
    case Qt::Key_Down:
    case Qt::Key_PageDown:
        nextPage();
        return;
    case Qt::Key_Up:
    case Qt::Key_PageUp:
        previousPage();
        return;
    case Qt::Key_Space:
        event->modifiers().testFlag(Qt::ShiftModifier) ? previousPage() : nextPage();
        return;
    default:
        QWidget::keyPressEvent(event);
    }
}

int folio::ui::ReflowableView::runAt(QPointF point, bool nearest) const
{
    const auto& runs = reader_.runs();
    int best = -1;
    for (int i = 0; i < static_cast<int>(runs.size()); ++i) {
        const QRectF& area = runs[static_cast<std::size_t>(i)].rect;
        if (area.contains(point)) {
            return i;
        }
        // In reading order, the last word that starts above the point's line or before it on the line.
        if (nearest && area.top() <= point.y()
            && (area.bottom() <= point.y() || area.left() <= point.x())) {
            const QRectF& first = runs.front().rect;
            // Words of a later column are left of the point only when the point is in that column too.
            if (area.left() <= point.x() + area.width() || area.left() <= first.left() + 1) {
                best = i;
            }
        }
    }
    return best;
}

void folio::ui::ReflowableView::setSelection(int from, int to)
{
    selectionFrom_ = from;
    selectionTo_ = to;
    update();
}

void folio::ui::ReflowableView::clearSelection()
{
    selectionFrom_ = -1;
    selectionTo_ = -1;
    update();
}

void folio::ui::ReflowableView::mousePressEvent(QMouseEvent* event)
{
    if (event->button() != Qt::LeftButton) {
        QWidget::mousePressEvent(event);
        return;
    }
    pressPoint_ = event->position().toPoint();
    pressRun_ = runAt(event->position(), true);
    dragging_ = false;
}

void folio::ui::ReflowableView::mouseMoveEvent(QMouseEvent* event)
{
    if (!event->buttons().testFlag(Qt::LeftButton)) {
        // A pointing hand over links.
        const int run = runAt(event->position(), false);
        const bool link = run >= 0 && reader_.runs()[static_cast<std::size_t>(run)].link >= 0;
        setCursor(link ? Qt::PointingHandCursor : Qt::ArrowCursor);
        return;
    }
    if (!dragging_ && (event->position().toPoint() - pressPoint_).manhattanLength() < dragThreshold) {
        return;
    }
    dragging_ = true;
    const int run = runAt(event->position(), true);
    if (pressRun_ >= 0 && run >= 0) {
        setSelection(pressRun_, run);
    }
}

void folio::ui::ReflowableView::mouseReleaseEvent(QMouseEvent* event)
{
    if (event->button() != Qt::LeftButton) {
        return;
    }
    if (!dragging_) {
        clearSelection();
        const int run = runAt(event->position(), false);
        if (run >= 0) {
            reader_.followLink(reader_.runs()[static_cast<std::size_t>(run)].link);
        }
    }
    dragging_ = false;
}

void folio::ui::ReflowableView::mouseDoubleClickEvent(QMouseEvent* event)
{
    if (event->button() != Qt::LeftButton) {
        return;
    }
    const int run = runAt(event->position(), false);
    if (run >= 0 && !reader_.runs()[static_cast<std::size_t>(run)].space) {
        setSelection(run, run);
    }
    dragging_ = true;
}

void folio::ui::ReflowableView::contextMenuEvent(QContextMenuEvent* event)
{
    QMenu menu(this);
    QAction* copy = menu.addAction(QStringLiteral("Copy"), this, &ReflowableView::copySelection);
    copy->setShortcut(QKeySequence::Copy);
    copy->setEnabled(selectionFrom_ >= 0);
    menu.exec(event->globalPos());
}

void folio::ui::ReflowableView::copySelection()
{
    if (selectionFrom_ < 0) {
        return;
    }
    QString text;
    const auto& runs = reader_.runs();
    for (int i = std::min(selectionFrom_, selectionTo_); i <= std::max(selectionFrom_, selectionTo_); ++i) {
        text += runs[static_cast<std::size_t>(i)].text;
    }
    QGuiApplication::clipboard()->setText(text.simplified());
}

void folio::ui::ReflowableView::showCurrentHit()
{
    const int index = book_.currentHit();
    const auto& hits = book_.searchResults()->hits();
    if (index < 0 || index >= static_cast<int>(hits.size())) {
        update();
        return;
    }
    const auto& hit = hits[static_cast<std::size_t>(index)];
    reader_.setCurrentMatch(hit.page, hit.ordinal);
}

void folio::ui::ReflowableView::nextPage()
{
    reader_.nextScreen();
}

void folio::ui::ReflowableView::previousPage()
{
    reader_.previousScreen();
}

void folio::ui::ReflowableView::nextChapter()
{
    reader_.nextSection();
}

void folio::ui::ReflowableView::previousChapter()
{
    reader_.previousSection();
}

void folio::ui::ReflowableView::goToStart()
{
    reader_.goToStart();
}

void folio::ui::ReflowableView::goToEnd()
{
    reader_.goToEnd();
}

void folio::ui::ReflowableView::zoomIn()
{
    if (ReadingSettings* settings = book_.readingSettings()) {
        settings->stepTextSize(1);
    }
}

void folio::ui::ReflowableView::zoomOut()
{
    if (ReadingSettings* settings = book_.readingSettings()) {
        settings->stepTextSize(-1);
    }
}

void folio::ui::ReflowableView::goToEntry(int target, const QString& anchor)
{
    reader_.goTo(target, anchor.isEmpty() ? ReflowableReader::Target::atFraction(0)
                                          : ReflowableReader::Target::atAnchor(anchor.toStdString()));
}
