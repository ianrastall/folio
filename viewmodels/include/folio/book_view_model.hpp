#pragma once

#include <folio/core.hpp>
#include <folio/item_models.hpp>

#include <QImage>
#include <QObject>
#include <QSizeF>
#include <QString>
#include <QTimer>

#include <memory>
#include <optional>
#include <vector>

namespace folio {

class LatestJob;
class OcrReader;
class ReadingSettings;
class ReflowableReader;
class TaskQueue;

// One open book: a tab. Opens the book on a worker, then serves the page view (drawing pages,
// search, selection) and remembers the reader's place in the library.
class BookViewModel final : public QObject {
    Q_OBJECT

public:
    enum class State { Opening, Open, Failed, Closed };

    struct RenderRequest {
        int page = 0;
        int width = 0; // pixels
        int height = 0;
    };

    struct Problem {
        QString title;
        QString message;
        core::ErrorKind kind = core::ErrorKind::Internal;
        core::Drm drm = core::Drm::None;
    };

    BookViewModel(std::shared_ptr<const core::Core> core, QString path, ReadingSettings* reading = nullptr,
        QObject* parent = nullptr);
    ~BookViewModel() override;

    void open();
    // Saves the place and closes the book in the core. The object stays usable until destroyed.
    void close();

    [[nodiscard]] State state() const noexcept { return state_; }
    [[nodiscard]] const QString& path() const noexcept { return path_; }
    // The book's title, or the file's name until it opens.
    [[nodiscard]] QString title() const;
    [[nodiscard]] QString formatName() const;
    [[nodiscard]] bool isPaged() const noexcept { return info_ && info_->layout == core::Layout::Paged; }
    [[nodiscard]] const core::BookInfo* info() const noexcept { return info_ ? &*info_ : nullptr; }
    [[nodiscard]] const Problem& problem() const noexcept { return problem_; }
    [[nodiscard]] int pageCount() const noexcept { return static_cast<int>(pageSizes_.size()); }
    [[nodiscard]] const std::vector<QSizeF>& pageSizes() const noexcept { return pageSizes_; }
    [[nodiscard]] TocModel* contents() noexcept { return &contents_; }
    // Reflowable books, once open: the reader that lays them out.
    [[nodiscard]] ReflowableReader* reflowable() const noexcept { return reflowable_; }
    // Paged books that OCR can read, once open: the reader of their scanned pages.
    [[nodiscard]] OcrReader* ocr() const noexcept { return ocr_; }
    [[nodiscard]] std::uint64_t id() const noexcept { return info_ ? info_->id : 0; }
    [[nodiscard]] ReadingSettings* readingSettings() const noexcept { return reading_; }
    // The theme's colors for reflowable text.
    void setReadingColors(const QColor& text, const QColor& link);
    // The name of a section of a reflowable book, from its table of contents.
    [[nodiscard]] QString sectionLabel(int index) const;
    [[nodiscard]] SearchResultsModel* searchResults() noexcept { return &searchResults_; }

    // The place to restore when the view first lays out, if any.
    [[nodiscard]] std::optional<core::Position> initialPosition() const;

    // Page layout: zoom (PageLayout::fitWidth and so on), two pages, right to left.
    [[nodiscard]] double zoom() const noexcept { return zoom_; }
    [[nodiscard]] bool twoPages() const noexcept { return twoPages_; }
    [[nodiscard]] bool rightToLeft() const noexcept { return rightToLeft_; }
    void setZoom(double zoom);
    void setTwoPages(bool on);
    void setRightToLeft(bool on);

    // Where the reader is, reported by the view as it moves; saved 1.5 s after it stops. The top
    // page and the fraction of its row above the view restore the place; the current page (the
    // row 40% down the view) and the last page of its row are what the reader is reading.
    void setPlace(int topPage, double fraction, int currentPage, int lastVisiblePage, double effectiveScale);
    [[nodiscard]] int topPage() const noexcept { return topPage_; }
    [[nodiscard]] double fraction() const noexcept { return fraction_; }
    // The page (or reflowable section) being read.
    [[nodiscard]] int currentPage() const noexcept { return currentPage_; }
    [[nodiscard]] double progress() const noexcept { return progress_; }
    [[nodiscard]] int lastVisiblePage() const noexcept { return lastVisiblePage_; }
    [[nodiscard]] double effectiveScale() const noexcept { return effectiveScale_; }
    // "Page 3 of 240" or "Pages 4–5 of 240".
    [[nodiscard]] QString location() const;

    // Pages the view wants drawn, most wanted first. Replaces the previous list.
    void setWantedPages(std::vector<RenderRequest> wanted);

    // Search, page by page on a worker; results stream into searchResults().
    void startSearch(const QString& query, bool matchCase, bool wholeWord);
    void cancelSearch();
    [[nodiscard]] bool isSearching() const noexcept { return searching_; }
    [[nodiscard]] const QString& searchQuery() const noexcept { return searchQuery_; }
    [[nodiscard]] QString searchStatus() const;
    [[nodiscard]] int currentHit() const noexcept { return currentHit_; }
    void setCurrentHit(int index);
    // Moves to the next (+1) or previous (-1) match, wrapping around.
    void stepHit(int direction);

    // Selection: the text between two points of a page, as fractions of the page.
    void select(int page, QPointF from, QPointF to, bool byWord);
    void clearSelection();
    [[nodiscard]] bool hasSelection() const noexcept { return !selection_.text.empty(); }
    [[nodiscard]] int selectionPage() const noexcept { return selectionPage_; }
    [[nodiscard]] const core::Selection& selection() const noexcept { return selection_; }
    [[nodiscard]] QString selectedText() const { return qt(selection_.text); }

signals:
    void stateChanged();
    void layoutChanged();
    void placeChanged();
    void pageRendered(int page, const QImage& image);
    void pageFailed(int page, const QString& message);
    void searchChanged();
    void currentHitChanged();
    void selectionChanged();

private:
    void opened(core::BookInfo info);
    void applyReadingStyle();
    void reflowableShown();
    [[nodiscard]] core::Position position() const;
    void pump();
    void savePosition();
    [[nodiscard]] TaskQueue& misc();

    std::shared_ptr<const core::Core> core_;
    QString path_;
    State state_ = State::Opening;
    std::optional<core::BookInfo> info_;
    Problem problem_;
    std::vector<QSizeF> pageSizes_;
    TocModel contents_;
    SearchResultsModel searchResults_;

    double zoom_ = 0;
    bool twoPages_ = false;
    bool rightToLeft_ = false;
    int topPage_ = 0;
    int currentPage_ = 0;
    int lastVisiblePage_ = 0;
    double fraction_ = 0;
    double progress_ = 0;
    double effectiveScale_ = 1;
    bool placeKnown_ = false;
    QTimer saveTimer_;

    std::vector<RenderRequest> wanted_;
    bool rendering_ = false;
    RenderRequest inFlight_;
    bool failureReported_ = false;

    QString searchQuery_;
    bool searching_ = false;
    int searchedPages_ = 0;
    int currentHit_ = -1;
    std::uint64_t searchGeneration_ = 0;

    int selectionPage_ = -1;
    core::Selection selection_;

    ReadingSettings* reading_ = nullptr;
    ReflowableReader* reflowable_ = nullptr;
    OcrReader* ocr_ = nullptr;
    std::vector<QString> sectionLabels_;
    QColor readingText_;
    QColor readingLink_;

    std::unique_ptr<TaskQueue> misc_;
    std::unique_ptr<TaskQueue> render_;
    std::unique_ptr<LatestJob> search_;
    std::unique_ptr<LatestJob> select_;
};

}
