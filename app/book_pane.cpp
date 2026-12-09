#include "book_pane.hpp"
#include "page_view.hpp"
#include "reflowable_view.hpp"

#include <folio/book_view_model.hpp>

#include <QLabel>

folio::ui::BookPane::BookPane(BookViewModel& book, QWidget* parent)
    : QStackedWidget(parent)
    , book_(book)
{
    note_ = new QLabel(this);
    note_->setAlignment(Qt::AlignCenter);
    note_->setWordWrap(true);
    note_->setForegroundRole(QPalette::PlaceholderText);
    addWidget(note_);
    connect(&book_, &BookViewModel::stateChanged, this, &BookPane::refresh);
    refresh();
}

void folio::ui::BookPane::refresh()
{
    switch (book_.state()) {
    case BookViewModel::State::Opening:
        note_->setText(QStringLiteral("Opening %1").arg(book_.title()));
        setCurrentWidget(note_);
        break;
    case BookViewModel::State::Open:
        if (book_.reflowable()) {
            if (!reflowable_) {
                reflowable_ = new ReflowableView(book_, this);
                connect(reflowable_, &ReflowableView::problem, this, &BookPane::renderProblem);
                addWidget(reflowable_);
            }
            setCurrentWidget(reflowable_);
            break;
        }
        if (!book_.isPaged()) {
            note_->setText(QStringLiteral("Folio cannot show this book."));
            setCurrentWidget(note_);
            break;
        }
        if (!pages_) {
            pages_ = new PageView(book_, this);
            connect(pages_, &PageView::renderProblem, this, &BookPane::renderProblem);
            addWidget(pages_);
        }
        setCurrentWidget(pages_);
        break;
    case BookViewModel::State::Failed:
    case BookViewModel::State::Closed:
        note_->clear();
        setCurrentWidget(note_);
        break;
    }
}

folio::ui::ReaderPane* folio::ui::BookPane::reader() const noexcept
{
    if (pages_) {
        return pages_;
    }
    return reflowable_;
}

QWidget* folio::ui::BookPane::readerWidget() const noexcept
{
    if (pages_) {
        return pages_;
    }
    return reflowable_;
}
