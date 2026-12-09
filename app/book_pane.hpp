#pragma once

#include "reader_pane.hpp"

#include <QStackedWidget>

class QLabel;

namespace folio {
class BookViewModel;
}

namespace folio::ui {

class PageView;
class ReflowableView;

// The content of one tab: a note while the book opens, then its pages or its reflowed text.
class BookPane final : public QStackedWidget {
    Q_OBJECT

public:
    explicit BookPane(BookViewModel& book, QWidget* parent = nullptr);

    [[nodiscard]] BookViewModel& book() const noexcept { return book_; }
    // The page view, once a paged book is open.
    [[nodiscard]] PageView* pageView() const noexcept { return pages_; }
    // The view of an open book, of either kind.
    [[nodiscard]] ReaderPane* reader() const noexcept;
    [[nodiscard]] QWidget* readerWidget() const noexcept;

signals:
    void renderProblem(const QString& message);

private:
    void refresh();

    BookViewModel& book_;
    QLabel* note_;
    PageView* pages_ = nullptr;
    ReflowableView* reflowable_ = nullptr;
};

}
