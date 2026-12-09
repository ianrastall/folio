#pragma once

#include <QString>

namespace folio::ui {

// What the Book, View and Edit menus ask of the view showing a book, paged or reflowable.
class ReaderPane {
public:
    virtual ~ReaderPane() = default;

    virtual void nextPage() = 0;
    virtual void previousPage() = 0;
    virtual void nextChapter() = 0;
    virtual void previousChapter() = 0;
    virtual void goToStart() = 0;
    virtual void goToEnd() = 0;
    virtual void zoomIn() = 0;
    virtual void zoomOut() = 0;
    virtual void copySelection() = 0;
    // An entry of the contents: a page, or a section and an id in it.
    virtual void goToEntry(int target, const QString& anchor) = 0;
};

}
