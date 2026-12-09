#pragma once

#include "reader_pane.hpp"

#include <QElapsedTimer>
#include <QWidget>

namespace folio {
class BookViewModel;
class ReflowableReader;
}

namespace folio::ui {

// A reflowable book (EPUB and the formats the core converts to the same shape), one screen of
// columns at a time, laid out by ReflowableReader. The wheel and the arrow keys turn pages.
class ReflowableView final : public QWidget, public ReaderPane {
    Q_OBJECT

public:
    explicit ReflowableView(BookViewModel& book, QWidget* parent = nullptr);

    [[nodiscard]] bool isShown() const;

    void nextPage() override;
    void previousPage() override;
    void nextChapter() override;
    void previousChapter() override;
    void goToStart() override;
    void goToEnd() override;
    void zoomIn() override;
    void zoomOut() override;
    void copySelection() override;
    void goToEntry(int target, const QString& anchor) override;

signals:
    void problem(const QString& message);

protected:
    void paintEvent(QPaintEvent* event) override;
    void resizeEvent(QResizeEvent* event) override;
    void showEvent(QShowEvent* event) override;
    void changeEvent(QEvent* event) override;
    void wheelEvent(QWheelEvent* event) override;
    void keyPressEvent(QKeyEvent* event) override;
    void mousePressEvent(QMouseEvent* event) override;
    void mouseMoveEvent(QMouseEvent* event) override;
    void mouseReleaseEvent(QMouseEvent* event) override;
    void mouseDoubleClickEvent(QMouseEvent* event) override;
    void contextMenuEvent(QContextMenuEvent* event) override;

private:
    void updateColors();
    void updateView();
    void showCurrentHit();
    // The word under a point, or the nearest one before it in reading order; -1 if none.
    [[nodiscard]] int runAt(QPointF point, bool nearest) const;
    void setSelection(int from, int to);
    void clearSelection();

    BookViewModel& book_;
    ReflowableReader& reader_;
    int wheelTotal_ = 0;
    QElapsedTimer wheelTime_;
    int pressRun_ = -1;
    QPoint pressPoint_;
    bool dragging_ = false;
    int selectionFrom_ = -1; // run indices on the screen shown
    int selectionTo_ = -1;
};

}
