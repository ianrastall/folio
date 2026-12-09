#include "browse_window.hpp"

#include "message_strip.hpp"

#include <folio/jupiter_import.hpp>
#include <folio/main_view_model.hpp>

#include <titania/icons.hpp>

#include <QApplication>
#include <QCheckBox>
#include <QCloseEvent>
#include <QComboBox>
#include <QDir>
#include <QFileDialog>
#include <QFileInfo>
#include <QGridLayout>
#include <QHBoxLayout>
#include <QLabel>
#include <QLineEdit>
#include <QMessageBox>
#include <QMouseEvent>
#include <QPainter>
#include <QPushButton>
#include <QScreen>
#include <QScrollArea>
#include <QScrollBar>
#include <QSettings>
#include <QStatusBar>
#include <QTimer>
#include <QToolButton>
#include <QVBoxLayout>
#include <QWheelEvent>

#include <functional>

namespace folio::ui {

namespace {

constexpr auto geometryKey = "browse/geometry";
constexpr int cardWidth = BrowseViewModel::snapshotSize;
constexpr int gap = 12;
constexpr char16_t starGlyph = 0xE734;
constexpr char16_t starFilledGlyph = 0xE735;
constexpr char16_t moveGlyph = 0xE8DE;

QLabel* caption(QWidget* parent)
{
    auto* label = new QLabel(parent);
    label->setForegroundRole(QPalette::PlaceholderText);
    label->setWordWrap(true);
    return label;
}

QToolButton* iconButton(char16_t glyph, const QString& tip, QWidget* parent)
{
    auto* button = new QToolButton(parent);
    button->setIcon(titania::fluentIcon(glyph));
    button->setAutoRaise(true);
    button->setToolTip(tip);
    button->setAccessibleName(tip);
    return button;
}

}

// What a card does when its controls are used.
struct CardActions {
    std::function<void(std::uint64_t)> open;
    std::function<void(std::uint64_t)> move;
    std::function<void(std::uint64_t)> recycle;
};

// The sampled page of one book, or a sample of its text. Drag to move around the page,
// Ctrl+wheel to zoom; the wheel alone scrolls the comparison.
class SnapshotView final : public QWidget {
public:
    SnapshotView(BrowseViewModel& browse, std::uint64_t id, CardActions& actions, QWidget* parent)
        : QWidget(parent), browse_(browse), id_(id), actions_(actions)
    {
        setFixedSize(BrowseViewModel::snapshotSize, BrowseViewModel::snapshotSize);
        setAttribute(Qt::WA_OpaquePaintEvent);
        retry_ = new QPushButton(QStringLiteral("Retry preview"), this);
        retry_->hide();
        connect(retry_, &QPushButton::clicked, this, [this] { browse_.retry(id_); });
    }

    void setCard(const BrowseCard* card)
    {
        card_ = card;
        setCursor(card_ && card_->page ? Qt::OpenHandCursor : Qt::PointingHandCursor);
        setAccessibleName(card_ ? card_->shown : QString());
        retry_->setVisible(card_ && card_->previewFailed);
        retry_->adjustSize();
        retry_->move((width() - retry_->width()) / 2, height() - retry_->height() - 16);
        update();
    }

    [[nodiscard]] bool drawn() const { return card_ && (!card_->picture.isNull() || !card_->excerpt.isEmpty()); }

protected:
    void paintEvent(QPaintEvent*) override
    {
        QPainter painter(this);
        painter.fillRect(rect(), palette().color(QPalette::Base));
        if (card_) {
            const QRect text = rect().adjusted(16, 16, -16, -16);
            if (!card_->picture.isNull()) {
                painter.drawImage(card_->pictureOffset, card_->picture);
            } else if (!card_->excerpt.isEmpty()) {
                painter.setPen(palette().color(QPalette::Text));
                painter.drawText(text, Qt::TextWordWrap | Qt::AlignTop | Qt::AlignLeft, card_->excerpt);
            }
            QString note = card_->problem;
            if (note.isEmpty() && card_->loading && card_->picture.isNull() && card_->excerpt.isEmpty()) {
                note = QStringLiteral("Loading preview…");
            }
            if (!note.isEmpty()) {
                painter.setPen(palette().color(QPalette::PlaceholderText));
                painter.drawText(text, Qt::TextWordWrap | Qt::AlignCenter, note);
            }
        }
        painter.setPen(palette().color(QPalette::Mid));
        painter.drawRect(rect().adjusted(0, 0, -1, -1));
    }

    void mousePressEvent(QMouseEvent* event) override
    {
        if (event->button() != Qt::LeftButton || !card_) {
            return QWidget::mousePressEvent(event);
        }
        moved_ = false;
        last_ = event->position();
        if (card_->page) {
            browse_.activate(id_);
            dragging_ = true;
            setCursor(Qt::ClosedHandCursor);
        }
        event->accept();
    }

    void mouseMoveEvent(QMouseEvent* event) override
    {
        if (!dragging_) {
            return QWidget::mouseMoveEvent(event);
        }
        const QPointF distance = event->position() - last_;
        last_ = event->position();
        if (!distance.isNull()) {
            moved_ = true;
            browse_.pan(id_, distance);
        }
        event->accept();
    }

    void mouseReleaseEvent(QMouseEvent* event) override
    {
        if (event->button() != Qt::LeftButton) {
            return QWidget::mouseReleaseEvent(event);
        }
        const bool wasDragging = std::exchange(dragging_, false);
        setCursor(card_ && card_->page ? Qt::OpenHandCursor : Qt::PointingHandCursor);
        // A click on a sample of text opens the book; pages are dragged, and opened by double-click.
        if (!wasDragging && !moved_ && card_ && rect().contains(event->position().toPoint())) {
            actions_.open(id_);
        }
        event->accept();
    }

    void mouseDoubleClickEvent(QMouseEvent* event) override
    {
        if (event->button() == Qt::LeftButton && card_ && card_->page) {
            actions_.open(id_);
            event->accept();
        }
    }

    void wheelEvent(QWheelEvent* event) override
    {
        if (!(event->modifiers() & Qt::ControlModifier) || !card_ || !card_->page || event->angleDelta().y() == 0) {
            event->ignore();
            return;
        }
        browse_.stepZoom(id_, event->angleDelta().y() > 0 ? 1 : -1);
        event->accept();
    }

private:
    BrowseViewModel& browse_;
    std::uint64_t id_;
    CardActions& actions_;
    const BrowseCard* card_ = nullptr;
    QPushButton* retry_ = nullptr;
    QPointF last_;
    bool dragging_ = false;
    bool moved_ = false;
};

// One book: its snapshot, name, commands and facts.
class CardWidget final : public QWidget {
public:
    CardWidget(BrowseViewModel& browse, std::uint64_t id, CardActions& actions, QWidget* parent)
        : QWidget(parent), browse_(browse), id_(id)
    {
        setFixedWidth(cardWidth);
        auto* layout = new QVBoxLayout(this);
        layout->setContentsMargins(0, 0, 0, 0);
        layout->setSpacing(8);
        snapshot_ = new SnapshotView(browse, id, actions, this);
        layout->addWidget(snapshot_);

        auto* header = new QHBoxLayout;
        header->setSpacing(8);
        auto* names = new QVBoxLayout;
        names->setSpacing(4);
        name_ = new QLabel(this);
        QFont bold = name_->font();
        bold.setWeight(QFont::DemiBold);
        name_->setFont(bold);
        name_->setWordWrap(true);
        name_->setTextInteractionFlags(Qt::TextSelectableByMouse);
        names->addWidget(name_);
        catalog_ = caption(this);
        names->addWidget(catalog_);
        auto* shownRow = new QHBoxLayout;
        shownRow->setSpacing(8);
        best_ = new QLabel(QStringLiteral("Best copy"), this);
        best_->setFont(bold);
        shownRow->addWidget(best_);
        shown_ = caption(this);
        shownRow->addWidget(shown_, 1);
        names->addLayout(shownRow);
        header->addLayout(names, 1);

        open_ = new QPushButton(QStringLiteral("Open"), this);
        connect(open_, &QPushButton::clicked, this, [this, &actions] { actions.open(id_); });
        header->addWidget(open_, 0, Qt::AlignVCenter);
        bestButton_ = iconButton(starGlyph, QStringLiteral("Mark as best copy"), this);
        connect(bestButton_, &QToolButton::clicked, this, [this] { browse_.toggleBest(id_); });
        header->addWidget(bestButton_, 0, Qt::AlignVCenter);
        move_ = iconButton(moveGlyph, QStringLiteral("Move file to another folder…"), this);
        connect(move_, &QToolButton::clicked, this, [this, &actions] { actions.move(id_); });
        header->addWidget(move_, 0, Qt::AlignVCenter);
        recycle_ = iconButton(titania::glyph::del, QStringLiteral("Send file to Recycle Bin…"), this);
        connect(recycle_, &QToolButton::clicked, this, [this, &actions] { actions.recycle(id_); });
        header->addWidget(recycle_, 0, Qt::AlignVCenter);
        remove_ = iconButton(titania::glyph::cancel, QStringLiteral("Remove from this comparison (the file stays)"), this);
        connect(remove_, &QToolButton::clicked, this, [this] { browse_.hide(id_); });
        header->addWidget(remove_, 0, Qt::AlignVCenter);
        layout->addLayout(header);

        facts_ = new QGridLayout;
        facts_->setHorizontalSpacing(12);
        facts_->setVerticalSpacing(4);
        facts_->setColumnMinimumWidth(0, 160);
        facts_->setColumnStretch(1, 1);
        layout->addLayout(facts_);
        details_ = new QPushButton(QStringLiteral("Book details"), this);
        connect(details_, &QPushButton::clicked, this, [this] { browse_.showDetails(id_); });
        layout->addWidget(details_, 0, Qt::AlignLeft);
        layout->addStretch(1);
    }

    [[nodiscard]] std::uint64_t id() const noexcept { return id_; }
    [[nodiscard]] bool drawn() const { return snapshot_->drawn(); }

    void setCard(const BrowseCard& card)
    {
        name_->setText(card.name);
        setAccessibleName(card.name);
        catalog_->setText(card.catalogLabel);
        catalog_->setVisible(!card.catalogLabel.isEmpty());
        best_->setVisible(card.best);
        shown_->setText(card.shown);
        open_->setEnabled(card.canChangeFile);
        bestButton_->setEnabled(card.canChangeFile);
        bestButton_->setIcon(titania::fluentIcon(card.best ? starFilledGlyph : starGlyph));
        const QString bestTip = card.best ? QStringLiteral("Unmark best copy") : QStringLiteral("Mark as best copy");
        bestButton_->setToolTip(bestTip);
        bestButton_->setAccessibleName(bestTip);
        move_->setEnabled(card.canChangeFile);
        recycle_->setEnabled(card.canChangeFile);
        remove_->setEnabled(card.canChangeFile);
        details_->setVisible(card.detailsAvailable);
        details_->setEnabled(card.canChangeFile);
        setFacts(card.facts);
        snapshot_->setCard(&card);
    }

private:
    void setFacts(const std::vector<BrowseFact>& facts)
    {
        const bool same = std::ranges::equal(facts, shownFacts_, [](const BrowseFact& a, const BrowseFact& b) {
            return a.label == b.label && a.value == b.value;
        });
        if (same) {
            return;
        }
        shownFacts_ = facts;
        while (QLayoutItem* item = facts_->takeAt(0)) {
            delete item->widget();
            delete item;
        }
        int row = 0;
        for (const auto& fact : facts) {
            QLabel* label = caption(this);
            label->setText(fact.label);
            QLabel* value = caption(this);
            value->setText(fact.value);
            value->setTextInteractionFlags(Qt::TextSelectableByMouse);
            facts_->addWidget(label, row, 0, Qt::AlignTop);
            facts_->addWidget(value, row, 1, Qt::AlignTop);
            ++row;
        }
    }

    BrowseViewModel& browse_;
    std::uint64_t id_;
    SnapshotView* snapshot_ = nullptr;
    QLabel* name_ = nullptr;
    QLabel* catalog_ = nullptr;
    QLabel* best_ = nullptr;
    QLabel* shown_ = nullptr;
    QPushButton* open_ = nullptr;
    QToolButton* bestButton_ = nullptr;
    QToolButton* move_ = nullptr;
    QToolButton* recycle_ = nullptr;
    QToolButton* remove_ = nullptr;
    QGridLayout* facts_ = nullptr;
    QPushButton* details_ = nullptr;
    std::vector<BrowseFact> shownFacts_;
};

// The cards, in rows that wrap to the window's width.
class CardGrid final : public QWidget {
public:
    CardGrid(BrowseViewModel& browse, CardActions& actions, QWidget* parent)
        : QWidget(parent), browse_(browse), actions_(actions)
    {
        layoutTimer_.setSingleShot(true);
        layoutTimer_.setInterval(0);
        connect(&layoutTimer_, &QTimer::timeout, this, [this] { relayout(); });
    }

    std::function<void()> laidOut;

    void reset()
    {
        for (CardWidget* card : cards_) {
            delete card;
        }
        cards_.clear();
        insert(0, browse_.count());
    }

    void insert(int first, int count)
    {
        for (int i = first; i < first + count; ++i) {
            auto* card = new CardWidget(browse_, browse_.card(i).id, actions_, this);
            card->setCard(browse_.card(i));
            card->show();
            cards_.insert(cards_.begin() + i, card);
        }
        scheduleLayout();
    }

    void remove(int index)
    {
        delete cards_[static_cast<std::size_t>(index)];
        cards_.erase(cards_.begin() + index);
        scheduleLayout();
    }

    void update(int index)
    {
        CardWidget* card = cards_[static_cast<std::size_t>(index)];
        const int before = card->heightForWidth(cardWidth);
        card->setCard(browse_.card(index));
        if (card->heightForWidth(cardWidth) != before) {
            scheduleLayout();
        }
    }

    [[nodiscard]] QSet<std::uint64_t> visibleIds(const QRect& area) const
    {
        QSet<std::uint64_t> ids;
        for (const CardWidget* card : cards_) {
            if (card->geometry().intersects(area)) {
                ids.insert(card->id());
            }
        }
        return ids;
    }

    [[nodiscard]] int drawn() const
    {
        return static_cast<int>(std::ranges::count_if(cards_, [](const CardWidget* card) { return card->drawn(); }));
    }

protected:
    void resizeEvent(QResizeEvent*) override { scheduleLayout(); }

private:
    void scheduleLayout() { layoutTimer_.start(); }

    void relayout()
    {
        const int columns = std::max(1, (width() - gap) / (cardWidth + gap));
        int y = gap;
        for (std::size_t row = 0; row < cards_.size(); row += static_cast<std::size_t>(columns)) {
            int height = 0;
            const std::size_t end = std::min(cards_.size(), row + static_cast<std::size_t>(columns));
            for (std::size_t i = row; i < end; ++i) {
                height = std::max(height, cards_[i]->heightForWidth(cardWidth));
            }
            for (std::size_t i = row; i < end; ++i) {
                const int column = static_cast<int>(i - row);
                cards_[i]->setGeometry(gap + column * (cardWidth + gap), y, cardWidth, height);
            }
            y += height + gap;
        }
        setMinimumSize(cardWidth + 2 * gap, y);
        if (laidOut) {
            laidOut();
        }
    }

    BrowseViewModel& browse_;
    CardActions& actions_;
    std::vector<CardWidget*> cards_;
    QTimer layoutTimer_;
};

BrowseWindow::BrowseWindow(MainViewModel& main, QWidget* parent)
    : QWidget(parent, Qt::Window)
    , main_(main)
    , browse_(std::make_unique<BrowseViewModel>(main.core()))
    , actions_(std::make_unique<CardActions>(CardActions{[this](std::uint64_t id) { openCard(id); },
          [this](std::uint64_t id) { moveCard(id); }, [this](std::uint64_t id) { recycleCard(id); }}))
{
    setWindowTitle(QStringLiteral("Browse - Folio"));
    setAttribute(Qt::WA_DeleteOnClose);
    setMinimumSize(800, 500);

    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(0);

    // Commands for every comparison.
    auto* commands = new QHBoxLayout;
    commands->setContentsMargins(12, 12, 12, 12);
    commands->setSpacing(8);
    sample_ = new QComboBox(this);
    sample_->setAccessibleName(QStringLiteral("Page shown from each book"));
    sample_->addItem(QStringLiteral("Page 3 of each"), QStringLiteral("3"));
    sample_->addItem(QStringLiteral("Page 10 of each"), QStringLiteral("10"));
    sample_->addItem(QStringLiteral("A random page of each"), QStringLiteral("random"));
    commands->addWidget(sample_);
    zoom_ = new QComboBox(this);
    zoom_->setAccessibleName(QStringLiteral("Snapshot zoom"));
    zoom_->setToolTip(QStringLiteral("Ctrl+wheel over a snapshot also zooms"));
    for (const auto& [label, value] : {std::pair{"100%", "1"}, std::pair{"150%", "1.5"}, std::pair{"200%", "2"},
             std::pair{"300%", "3"}, std::pair{"400%", "4"}, std::pair{"Native pixels", "native"}}) {
        zoom_->addItem(QString::fromUtf8(label), QString::fromUtf8(value));
    }
    commands->addWidget(zoom_);
    linked_ = new QCheckBox(QStringLiteral("Move together"), this);
    linked_->setChecked(true);
    commands->addWidget(linked_);
    reroll_ = new QPushButton(QStringLiteral("Other random pages"), this);
    commands->addWidget(reroll_);
    add_ = new QPushButton(QStringLiteral("Add books…"), this);
    commands->addWidget(add_);
    commands->addStretch(1);
    layout->addLayout(commands);

    // Searching a folder or the watched folders.
    folderPanel_ = new QWidget(this);
    auto* folder = new QGridLayout(folderPanel_);
    folder->setContentsMargins(12, 0, 12, 12);
    folder->setHorizontalSpacing(8);
    folder->setVerticalSpacing(4);
    auto* scope = new QHBoxLayout;
    scope->setSpacing(8);
    folderLabel_ = caption(folderPanel_);
    folderLabel_->setTextInteractionFlags(Qt::TextSelectableByMouse);
    scope->addWidget(folderLabel_, 1);
    subfolders_ = new QCheckBox(QStringLiteral("Include subfolders"), folderPanel_);
    scope->addWidget(subfolders_);
    auto* refresh = new QPushButton(QStringLiteral("Refresh"), folderPanel_);
    refresh->setToolTip(QStringLiteral("Look again for files added or removed"));
    scope->addWidget(refresh);
    changeFolder_ = new QPushButton(QStringLiteral("Change folder…"), folderPanel_);
    scope->addWidget(changeFolder_);
    folder->addLayout(scope, 0, 0, 1, 4);
    const auto header = [&](const QString& text, QWidget* buddy, int column) {
        auto* label = new QLabel(text, folderPanel_);
        label->setBuddy(buddy);
        folder->addWidget(label, 1, column);
        folder->addWidget(buddy, 2, column);
    };
    fileType_ = new QComboBox(folderPanel_);
    fileType_->setMinimumWidth(150);
    header(QStringLiteral("File &type"), fileType_, 0);
    words_ = new QLineEdit(folderPanel_);
    words_->setPlaceholderText(QStringLiteral("Separate words with spaces"));
    words_->setClearButtonEnabled(true);
    header(QStringLiteral("Any of these &words"), words_, 1);
    specific_ = new QLineEdit(folderPanel_);
    specific_->setPlaceholderText(QStringLiteral("Exact phrase or pattern with * or ?"));
    specific_->setClearButtonEnabled(true);
    header(QStringLiteral("&Specific string"), specific_, 2);
    auto* search = new QPushButton(QStringLiteral("Search"), folderPanel_);
    folder->addWidget(search, 2, 3);
    folder->setColumnStretch(1, 1);
    folder->setColumnStretch(2, 1);
    auto* copiesRow = new QHBoxLayout;
    copiesRow->setContentsMargins(0, 8, 0, 0);
    copiesRow->setSpacing(8);
    catalogLabel_ = new QLabel(QStringLiteral("D&&D catalog"), folderPanel_);
    copiesRow->addWidget(catalogLabel_);
    catalog_ = new QComboBox(folderPanel_);
    catalog_->setAccessibleName(QStringLiteral("D&D catalog"));
    catalog_->setMinimumWidth(180);
    copiesRow->addWidget(catalog_);
    copies_ = new QCheckBox(QStringLiteral("Multiple copies only"), folderPanel_);
    copies_->setToolTip(QStringLiteral("Show groups of likely copies, found by file name and the D&D catalog"));
    copiesRow->addWidget(copies_);
    copyNavigation_ = new QWidget(folderPanel_);
    auto* navigation = new QHBoxLayout(copyNavigation_);
    navigation->setContentsMargins(0, 0, 0, 0);
    navigation->setSpacing(8);
    previousGroup_ = new QPushButton(QStringLiteral("Previous"), copyNavigation_);
    previousGroup_->setAccessibleName(QStringLiteral("Previous copy group"));
    navigation->addWidget(previousGroup_);
    copyGroup_ = new QComboBox(copyNavigation_);
    copyGroup_->setAccessibleName(QStringLiteral("Copy group"));
    copyGroup_->setSizeAdjustPolicy(QComboBox::AdjustToMinimumContentsLengthWithIcon);
    navigation->addWidget(copyGroup_, 1);
    nextGroup_ = new QPushButton(QStringLiteral("Next"), copyNavigation_);
    nextGroup_->setAccessibleName(QStringLiteral("Next copy group"));
    navigation->addWidget(nextGroup_);
    copiesRow->addWidget(copyNavigation_, 1);
    copiesRow->addStretch(0);
    folder->addLayout(copiesRow, 3, 0, 1, 4);
    layout->addWidget(folderPanel_);

    error_ = new MessageStrip(MessageStrip::Kind::error, this);
    warning_ = new MessageStrip(MessageStrip::Kind::warning, this);
    info_ = new MessageStrip(MessageStrip::Kind::info, this);
    for (MessageStrip* strip : {error_, warning_, info_}) {
        layout->addWidget(strip);
    }

    scroll_ = new QScrollArea(this);
    scroll_->setFrameShape(QFrame::NoFrame);
    scroll_->setWidgetResizable(true);
    scroll_->setAccessibleName(QStringLiteral("Books"));
    grid_ = new CardGrid(*browse_, *actions_, scroll_);
    scroll_->setWidget(grid_);
    layout->addWidget(scroll_, 1);

    statusBar_ = new QStatusBar(this);
    statusBar_->setSizeGripEnabled(false);
    status_ = new QLabel(statusBar_);
    status_->setContentsMargins(8, 0, 8, 0);
    statusBar_->addWidget(status_, 1);
    layout->addWidget(statusBar_);

    // The cards on screen are drawn first.
    const auto reportVisible = [this] {
        const QRect area(-grid_->pos(), scroll_->viewport()->size());
        browse_->setVisibleCards(grid_->visibleIds(area));
    };
    grid_->laidOut = reportVisible;
    connect(scroll_->verticalScrollBar(), &QScrollBar::valueChanged, this, reportVisible);
    connect(scroll_->horizontalScrollBar(), &QScrollBar::valueChanged, this, reportVisible);

    connect(browse_.get(), &BrowseViewModel::cardsReset, this, [this] {
        grid_->reset();
        scroll_->verticalScrollBar()->setValue(0);
    });
    connect(browse_.get(), &BrowseViewModel::cardsAdded, this, [this](int first, int count) { grid_->insert(first, count); });
    connect(browse_.get(), &BrowseViewModel::cardRemoved, this, [this](int index) { grid_->remove(index); });
    connect(browse_.get(), &BrowseViewModel::cardChanged, this, [this](int index) { grid_->update(index); });
    connect(browse_.get(), &BrowseViewModel::statusChanged, this, [this] { status_->setText(browse_->status()); });
    connect(browse_.get(), &BrowseViewModel::controlsChanged, this, &BrowseWindow::updateControls);
    connect(browse_.get(), &BrowseViewModel::scrollToStart, this, [this] {
        scroll_->verticalScrollBar()->setValue(0);
        scroll_->horizontalScrollBar()->setValue(0);
    });
    connect(browse_.get(), &BrowseViewModel::notice, this, &BrowseWindow::showNotice);
    connect(browse_.get(), &BrowseViewModel::noticeHidden, this, [this] {
        for (MessageStrip* strip : {error_, warning_, info_}) {
            strip->hide();
        }
    });
    connect(browse_.get(), &BrowseViewModel::fileChanged, this,
        [this](const QString& source, const QString& destination) { main_.bookFileChanged(source, destination); });

    connect(sample_, &QComboBox::currentIndexChanged, this, [this] {
        if (!updating_) {
            browse_->setSample(sample_->currentData().toString());
        }
    });
    connect(zoom_, &QComboBox::currentIndexChanged, this, [this] {
        if (!updating_) {
            browse_->setZoom(zoom_->currentData().toString());
        }
    });
    connect(linked_, &QCheckBox::toggled, this, [this](bool on) {
        if (!updating_) {
            browse_->setLinked(on);
        }
    });
    connect(reroll_, &QPushButton::clicked, this, [this] { browse_->reroll(); });
    connect(add_, &QPushButton::clicked, this, &BrowseWindow::addBooks);
    connect(subfolders_, &QCheckBox::toggled, this, [this](bool on) {
        if (!updating_) {
            browse_->setRecursive(on);
        }
    });
    connect(refresh, &QPushButton::clicked, this, [this] { browse_->refresh(); });
    connect(changeFolder_, &QPushButton::clicked, this, &BrowseWindow::changeFolder);
    connect(fileType_, &QComboBox::currentIndexChanged, this, [this](int index) {
        if (!updating_) {
            browse_->setFileType(index);
        }
    });
    connect(words_, &QLineEdit::textChanged, this, [this](const QString& text) { browse_->setWords(text); });
    connect(specific_, &QLineEdit::textChanged, this, [this](const QString& text) { browse_->setSpecific(text); });
    // Searching file names in the index is quick, so Enter searches.
    connect(words_, &QLineEdit::returnPressed, this, [this] { browse_->search(); });
    connect(specific_, &QLineEdit::returnPressed, this, [this] { browse_->search(); });
    connect(search, &QPushButton::clicked, this, [this] { browse_->search(); });
    connect(catalog_, &QComboBox::currentIndexChanged, this, [this](int index) {
        if (!updating_) {
            browse_->setCatalogOption(index);
        }
    });
    connect(copies_, &QCheckBox::toggled, this, [this](bool on) {
        if (!updating_) {
            browse_->setMultipleCopies(on);
        }
    });
    connect(copyGroup_, &QComboBox::currentIndexChanged, this, [this](int index) {
        if (!updating_) {
            browse_->selectCopyGroup(index);
        }
    });
    connect(previousGroup_, &QPushButton::clicked, this, [this] { browse_->stepCopyGroup(-1); });
    connect(nextGroup_, &QPushButton::clicked, this, [this] { browse_->stepCopyGroup(1); });
    copyNavigation_->installEventFilter(this);

    // 1600 × 1000 at first, within the screen and centred; then as it was left.
    if (!restoreGeometry(QSettings().value(geometryKey).toByteArray())) {
        const QRect area = (parent ? parent->screen() : QApplication::primaryScreen())->availableGeometry();
        const QSize size(std::min(1600, area.width()), std::min(1000, area.height()));
        setGeometry(QRect(area.center() - QPoint(size.width() / 2, size.height() / 2), size));
    }
    browse_->setScale(devicePixelRatioF());
    updateControls();
    status_->setText(browse_->status());
}

BrowseWindow::~BrowseWindow()
{
    // Cards refer to the view model: they go first.
    delete scroll_;
    scroll_ = nullptr;
    grid_ = nullptr;
}

void BrowseWindow::showBooks(const QStringList& paths, const QString& description)
{
    browse_->showBooks(paths, description);
}

void BrowseWindow::showFolder(const QString& folder)
{
    browse_->showFolder(folder);
    specific_->setFocus();
    specific_->selectAll();
}

void BrowseWindow::showWatchedFolders(const QStringList& folders)
{
    browse_->showWatchedFolders(folders);
    specific_->setFocus();
}

void BrowseWindow::present()
{
    show();
    if (isMinimized()) {
        showNormal();
    }
    raise();
    activateWindow();
}

int BrowseWindow::drawnCards() const
{
    return grid_ ? grid_->drawn() : 0;
}

void BrowseWindow::closeEvent(QCloseEvent* event)
{
    QSettings().setValue(geometryKey, saveGeometry());
    QWidget::closeEvent(event);
}

bool BrowseWindow::event(QEvent* event)
{
    if (event->type() == QEvent::DevicePixelRatioChange || event->type() == QEvent::ScreenChangeInternal) {
        browse_->setScale(devicePixelRatioF());
    }
    if (event->type() == QEvent::Show) {
        browse_->setScale(devicePixelRatioF());
    }
    return QWidget::event(event);
}

bool BrowseWindow::eventFilter(QObject* watched, QEvent* event)
{
    // The wheel over the copy groups steps through them.
    if (watched == copyNavigation_ && event->type() == QEvent::Wheel) {
        const int delta = static_cast<QWheelEvent*>(event)->angleDelta().y();
        if (delta != 0) {
            browse_->stepCopyGroup(delta > 0 ? -1 : 1);
            return true;
        }
    }
    return QWidget::eventFilter(watched, event);
}

void BrowseWindow::updateControls()
{
    updating_ = true;
    sample_->setCurrentIndex(std::max(0, sample_->findData(browse_->sample())));
    zoom_->setCurrentIndex(std::max(0, zoom_->findData(browse_->shownZoom())));
    linked_->setChecked(browse_->linked());
    reroll_->setVisible(browse_->sample() == QLatin1String("random"));
    add_->setEnabled(browse_->canAddBooks());

    folderPanel_->setVisible(browse_->hasFolderScope());
    folderLabel_->setText(browse_->folderLabel());
    changeFolder_->setVisible(!browse_->watchingFolders());
    subfolders_->setChecked(browse_->recursive());
    QStringList types;
    for (int i = 0; i < fileType_->count(); ++i) {
        types << fileType_->itemText(i);
    }
    if (types != browse_->fileTypes()) {
        fileType_->clear();
        fileType_->addItems(browse_->fileTypes());
    }
    fileType_->setCurrentIndex(browse_->fileType());
    fileType_->setEnabled(browse_->fileTypesEnabled());
    QStringList options;
    for (int i = 0; i < catalog_->count(); ++i) {
        options << catalog_->itemText(i);
    }
    if (options != browse_->catalogOptions()) {
        catalog_->clear();
        catalog_->addItems(browse_->catalogOptions());
    }
    catalog_->setCurrentIndex(browse_->catalogOption());
    const bool catalogShown = browse_->catalogOptions().size() > 2;
    catalogLabel_->setVisible(catalogShown);
    catalog_->setVisible(catalogShown);
    copies_->setChecked(browse_->multipleCopies());
    const QStringList groups = browse_->copyGroupLabels();
    copyNavigation_->setVisible(!groups.isEmpty());
    QStringList shownGroups;
    for (int i = 0; i < copyGroup_->count(); ++i) {
        shownGroups << copyGroup_->itemText(i);
    }
    if (shownGroups != groups) {
        copyGroup_->clear();
        copyGroup_->addItems(groups);
    }
    copyGroup_->setCurrentIndex(browse_->copyGroup());
    previousGroup_->setEnabled(browse_->copyGroup() > 0);
    nextGroup_->setEnabled(browse_->copyGroup() + 1 < groups.size());
    updating_ = false;
}

void BrowseWindow::showNotice(BrowseViewModel::NoticeKind kind, const QString& title, const QString& message)
{
    // Success and plain information go to the status bar; problems get a strip.
    for (MessageStrip* strip : {error_, warning_, info_}) {
        strip->hide();
    }
    switch (kind) {
    case BrowseViewModel::NoticeKind::error:
        error_->show(title, message);
        break;
    case BrowseViewModel::NoticeKind::warning:
        warning_->show(title, message);
        break;
    case BrowseViewModel::NoticeKind::info:
    case BrowseViewModel::NoticeKind::success:
        statusBar_->showMessage(QStringLiteral("%1: %2").arg(title, message), 10'000);
        break;
    }
}

void BrowseWindow::addBooks()
{
    QString start;
    for (const QString& folder : QSettings().value(keys::watchFolders).toStringList()) {
        if (QFileInfo(folder).isDir()) {
            start = folder;
            break;
        }
    }
    if (browse_->count() > 0) {
        start = QFileInfo(browse_->card(0).path).absolutePath();
    }
    const QStringList paths =
        QFileDialog::getOpenFileNames(this, QStringLiteral("Add books"), start, MainViewModel::openFilter());
    browse_->addBooks(paths);
}

void BrowseWindow::changeFolder()
{
    const QString folder =
        QFileDialog::getExistingDirectory(this, QStringLiteral("Find books in a folder"), browse_->folder());
    if (!folder.isEmpty()) {
        showFolder(folder);
    }
}

void BrowseWindow::moveCard(std::uint64_t id)
{
    const int index = browse_->indexOf(id);
    if (index < 0 || browse_->changingFile()) {
        return;
    }
    const QString source = browse_->card(index).path;
    const QString folder = QFileDialog::getExistingDirectory(
        this, QStringLiteral("Move %1 to a folder").arg(QFileInfo(source).fileName()), QFileInfo(source).absolutePath());
    if (!folder.isEmpty() && browse_->indexOf(id) >= 0) {
        browse_->moveFile(id, folder);
    }
}

void BrowseWindow::recycleCard(std::uint64_t id)
{
    const int index = browse_->indexOf(id);
    if (index < 0 || browse_->changingFile()) {
        return;
    }
    const QString path = browse_->card(index).path;
    QMessageBox box(QMessageBox::Question, QStringLiteral("Send this file to the Recycle Bin?"),
        QStringLiteral("Send this file to the Recycle Bin?"), QMessageBox::NoButton, this);
    box.setInformativeText(main_.isOpen(path) ? QStringLiteral("%1\n\nIts reader tab will close.").arg(path) : path);
    QPushButton* recycle = box.addButton(QStringLiteral("Send to Recycle Bin"), QMessageBox::AcceptRole);
    QPushButton* cancel = box.addButton(QStringLiteral("Cancel"), QMessageBox::RejectRole);
    box.setDefaultButton(cancel);
    box.exec();
    if (box.clickedButton() == recycle && browse_->indexOf(id) >= 0) {
        browse_->recycleFile(id);
    }
}

void BrowseWindow::openCard(std::uint64_t id)
{
    if (const int index = browse_->indexOf(id); index >= 0 && browse_->card(index).canChangeFile) {
        emit openRequested(browse_->card(index).path);
    }
}

}
