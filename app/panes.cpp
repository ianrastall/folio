#include "panes.hpp"

#include <folio/book_view_model.hpp>

#include <titania/icons.hpp>

#include <QCheckBox>
#include <QHBoxLayout>
#include <QHeaderView>
#include <QLabel>
#include <QLineEdit>
#include <QListView>
#include <QStackedWidget>
#include <QToolButton>
#include <QTreeView>
#include <QVBoxLayout>

folio::ui::ContentsPane::ContentsPane(QWidget* parent)
    : QWidget(parent)
{
    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(0, 0, 0, 0);
    stack_ = new QStackedWidget(this);
    layout->addWidget(stack_);

    tree_ = new QTreeView(stack_);
    tree_->setHeaderHidden(true);
    tree_->setUniformRowHeights(true);
    tree_->setFrameShape(QFrame::NoFrame);
    tree_->setAccessibleName(QStringLiteral("Contents"));
    stack_->addWidget(tree_);

    empty_ = new QLabel(stack_);
    empty_->setWordWrap(true);
    empty_->setAlignment(Qt::AlignTop | Qt::AlignLeft);
    empty_->setContentsMargins(12, 12, 12, 12);
    empty_->setForegroundRole(QPalette::PlaceholderText);
    stack_->addWidget(empty_);

    connect(tree_, &QTreeView::activated, this, [this](const QModelIndex& index) {
        const int target = index.data(TocModel::TargetRole).toInt();
        if (target >= 0) {
            emit entryActivated(target, index.data(TocModel::AnchorRole).toString());
        }
    });
    connect(tree_, &QTreeView::clicked, tree_, &QTreeView::activated);
    refresh();
}

void folio::ui::ContentsPane::setBook(BookViewModel* book)
{
    if (book_) {
        disconnect(book_, nullptr, this, nullptr);
    }
    book_ = book;
    tree_->setModel(book ? book->contents() : nullptr);
    if (book) {
        connect(book, &BookViewModel::stateChanged, this, &ContentsPane::refresh);
        connect(book, &BookViewModel::placeChanged, this, &ContentsPane::followPlace);
    }
    refresh();
}

void folio::ui::ContentsPane::refresh()
{
    if (!book_) {
        empty_->setText(QStringLiteral("No book open."));
        stack_->setCurrentWidget(empty_);
        return;
    }
    if (book_->state() == BookViewModel::State::Opening) {
        empty_->setText(QStringLiteral("Opening the book."));
        stack_->setCurrentWidget(empty_);
        return;
    }
    if (book_->contents()->rowCount() == 0) {
        empty_->setText(QStringLiteral("This book has no table of contents."));
        stack_->setCurrentWidget(empty_);
        return;
    }
    // Short tables open fully; long ones show their first level.
    if (book_->info() && book_->info()->toc.size() <= 60) {
        tree_->expandAll();
    }
    stack_->setCurrentWidget(tree_);
    followPlace();
}

void folio::ui::ContentsPane::followPlace()
{
    if (!book_ || !book_->isPaged()) {
        return;
    }
    const QModelIndex entry = book_->contents()->entryFor(book_->currentPage());
    if (entry.isValid() && entry != tree_->currentIndex()) {
        tree_->setCurrentIndex(entry);
        tree_->scrollTo(entry);
    }
}

folio::ui::SearchPane::SearchPane(QWidget* parent)
    : QWidget(parent)
{
    auto* layout = new QVBoxLayout(this);
    layout->setContentsMargins(12, 12, 12, 12);
    layout->setSpacing(8);

    auto* row = new QHBoxLayout;
    row->setSpacing(4);
    query_ = new QLineEdit(this);
    query_->setPlaceholderText(QStringLiteral("Words or a phrase"));
    query_->setAccessibleName(QStringLiteral("Find"));
    query_->setClearButtonEnabled(true);
    query_->addAction(titania::fluentIcon(titania::glyph::search), QLineEdit::LeadingPosition);
    row->addWidget(query_, 1);
    stop_ = new QToolButton(this);
    stop_->setIcon(titania::fluentIcon(titania::glyph::stop));
    stop_->setToolTip(QStringLiteral("Stop searching"));
    stop_->setAccessibleName(QStringLiteral("Stop searching"));
    stop_->setAutoRaise(true);
    stop_->hide();
    row->addWidget(stop_);
    layout->addLayout(row);

    auto* options = new QHBoxLayout;
    options->setSpacing(16);
    matchCase_ = new QCheckBox(QStringLiteral("Match case"), this);
    wholeWord_ = new QCheckBox(QStringLiteral("Whole words"), this);
    options->addWidget(matchCase_);
    options->addWidget(wholeWord_);
    options->addStretch();
    layout->addLayout(options);

    status_ = new QLabel(this);
    status_->setWordWrap(true);
    layout->addWidget(status_);

    results_ = new QListView(this);
    results_->setWordWrap(true);
    results_->setUniformItemSizes(false);
    results_->setEditTriggers(QAbstractItemView::NoEditTriggers);
    results_->setAccessibleName(QStringLiteral("Matches"));
    layout->addWidget(results_, 1);

    // Searching page by page is cheap to stop, so Enter may start it (it never blocks the window).
    connect(query_, &QLineEdit::returnPressed, this, &SearchPane::search);
    connect(stop_, &QToolButton::clicked, this, [this] {
        if (book_) {
            book_->cancelSearch();
        }
    });
    connect(results_, &QListView::activated, this, [this](const QModelIndex& index) {
        if (book_) {
            book_->setCurrentHit(index.row());
        }
    });
    connect(results_, &QListView::clicked, results_, &QListView::activated);
    refresh();
}

void folio::ui::SearchPane::setBook(BookViewModel* book)
{
    for (const auto& connection : connections_) {
        disconnect(connection);
    }
    connections_.clear();
    book_ = book;
    results_->setModel(book ? book->searchResults() : nullptr);
    if (book) {
        query_->setText(book->searchQuery());
        connections_ << connect(book, &BookViewModel::searchChanged, this, &SearchPane::refresh)
                     << connect(book, &BookViewModel::stateChanged, this, &SearchPane::refresh)
                     << connect(book, &BookViewModel::currentHitChanged, this, &SearchPane::followHit);
    }
    refresh();
    followHit();
}

void folio::ui::SearchPane::focusQuery()
{
    query_->setFocus(Qt::ShortcutFocusReason);
    query_->selectAll();
}

void folio::ui::SearchPane::search()
{
    if (!book_) {
        return;
    }
    const QString query = query_->text().trimmed();
    // Enter again on the same search moves to the next match.
    if (query == book_->searchQuery() && !book_->searchResults()->hits().empty()) {
        book_->stepHit(1);
        return;
    }
    book_->startSearch(query, matchCase_->isChecked(), wholeWord_->isChecked());
}

void folio::ui::SearchPane::refresh()
{
    const bool usable = book_ && book_->state() == BookViewModel::State::Open && book_->isPaged();
    query_->setEnabled(usable);
    matchCase_->setEnabled(usable);
    wholeWord_->setEnabled(usable);
    stop_->setVisible(book_ && book_->isSearching());
    if (!book_) {
        status_->setText(QStringLiteral("No book open."));
    } else if (book_->state() == BookViewModel::State::Open && !book_->isPaged()) {
        status_->setText(QStringLiteral("Search in this kind of book comes in a later version."));
    } else {
        status_->setText(book_->searchStatus());
    }
    status_->setVisible(!status_->text().isEmpty());
}

void folio::ui::SearchPane::followHit()
{
    if (!book_ || !results_->model()) {
        return;
    }
    const QModelIndex index = results_->model()->index(book_->currentHit(), 0);
    if (index.isValid() && index != results_->currentIndex()) {
        results_->setCurrentIndex(index);
        results_->scrollTo(index);
    }
}
