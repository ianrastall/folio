#pragma once

#include "reader_pane.hpp"

#include <folio/page_layout.hpp>

#include <QAbstractScrollArea>
#include <QElapsedTimer>
#include <QImage>
#include <QPointer>

#include <map>
#include <optional>

namespace folio {
class BookViewModel;
}

namespace folio::ui {

// The pages of a paged book (PDF, DjVu, XPS, comics, pictures) in one scrolling column, drawn by
// the core on a worker as they come into view. Fit width, fit page and set zooms scroll freely;
// Actual size shows one row per screen and moves a row at a time.
class PageView final : public QAbstractScrollArea, public ReaderPane {
    Q_OBJECT

public:
    explicit PageView(BookViewModel& book, QWidget* parent = nullptr);

    [[nodiscard]] BookViewModel& book() const noexcept { return book_; }
    // Pages drawn and held in memory.
    [[nodiscard]] int drawnPages() const noexcept { return static_cast<int>(images_.size()); }

    void nextPage() override;
    void previousPage() override;
    void nextChapter() override;
    void previousChapter() override;
    void goToStart() override;
    void goToEnd() override;
    void goToPage(int page);
    void zoomIn() override;
    void zoomOut() override;
    // Scrolls the current search match into view.
    void showCurrentHit();
    void copySelection() override;
    void goToEntry(int target, const QString&) override { goToPage(target); }

signals:
    // A page could not be drawn; said once per book.
    void renderProblem(const QString& message);

protected:
    void paintEvent(QPaintEvent* event) override;
    void resizeEvent(QResizeEvent* event) override;
    void scrollContentsBy(int dx, int dy) override;
    void wheelEvent(QWheelEvent* event) override;
    void keyPressEvent(QKeyEvent* event) override;
    void mousePressEvent(QMouseEvent* event) override;
    void mouseMoveEvent(QMouseEvent* event) override;
    void mouseReleaseEvent(QMouseEvent* event) override;
    void mouseDoubleClickEvent(QMouseEvent* event) override;
    void contextMenuEvent(QContextMenuEvent* event) override;
    void changeEvent(QEvent* event) override;

private:
    void relayout();
    void updateScrollBars();
    void scrollTo(double y);
    void stepRow(int direction);
    void scrollBy(double dy);
    void snapToNearestRow();
    void reportPlace();
    void requestPages();
    void stepZoom(int direction);
    [[nodiscard]] double offset() const;
    [[nodiscard]] QPointF origin() const;
    [[nodiscard]] int currentPage() const;
    [[nodiscard]] QRectF viewRect(int page) const;
    // The page under a widget point and the point as fractions of it; `onlyPage` clamps to one page.
    [[nodiscard]] std::optional<std::pair<int, QPointF>> pagePoint(QPointF point, int onlyPage = -1) const;

    BookViewModel& book_;
    PageLayout layout_;
    bool laidOut_ = false;
    bool restored_ = false;
    bool reportedProblem_ = false;
    std::map<int, QImage> images_;
    std::map<int, QString> failures_;

    int wheelAccumulator_ = 0;
    QElapsedTimer lastWheelStep_;

    int pressPage_ = -1;
    QPointF pressFraction_;
    QPoint pressPoint_;
    bool dragging_ = false;
};

}
