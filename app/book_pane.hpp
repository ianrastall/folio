#pragma once

#include <QStackedWidget>

class QLabel;

namespace folio {
class BookViewModel;
}

namespace folio::ui {

class PageView;

// The content of one tab: a note while the book opens, then its pages.
class BookPane final : public QStackedWidget {
    Q_OBJECT

public:
    explicit BookPane(BookViewModel& book, QWidget* parent = nullptr);

    [[nodiscard]] BookViewModel& book() const noexcept { return book_; }
    // The page view, once a paged book is open.
    [[nodiscard]] PageView* pageView() const noexcept { return pages_; }

signals:
    void renderProblem(const QString& message);

private:
    void refresh();

    BookViewModel& book_;
    QLabel* note_;
    PageView* pages_ = nullptr;
};

}
