#pragma once

#include <folio/book_view_model.hpp>
#include <folio/core_host.hpp>
#include <folio/item_models.hpp>
#include <folio/reading_settings.hpp>

#include <QObject>
#include <QString>
#include <QStringList>
#include <QTimer>

#include <memory>
#include <set>
#include <vector>

namespace folio {

class DetachedQueue;
class TaskQueue;

// The reader window's state: the open books (tabs), the recent list and the session. Links Qt
// Core and Gui only; widgets bind to it.
class MainViewModel final : public QObject {
    Q_OBJECT
    Q_PROPERTY(QString version READ version CONSTANT)
    Q_PROPERTY(QString status READ status NOTIFY statusChanged)

public:
    explicit MainViewModel(CoreHost::Paths paths = CoreHost::defaultPaths(), QObject* parent = nullptr);
    ~MainViewModel() override;

    // The release version, available before any QApplication exists.
    [[nodiscard]] static QString applicationVersion();
    // "Books (*.pdf *.epub …);;PDF (*.pdf);;…" for the Open dialog.
    [[nodiscard]] static QString openFilter();
    // Whether a dropped or passed file has an extension Folio reads.
    [[nodiscard]] static bool isReadable(const QString& path);

    // Starts the core and, when reopening is on, reopens last session's books.
    void start();
    // Saves every open book's place and stops; call before the window closes.
    void shutdown();

    [[nodiscard]] QString version() const;
    [[nodiscard]] QString status() const;
    [[nodiscard]] bool isReady() const noexcept { return host_.isReady(); }

    // Opens each book in a tab of its own, or selects its tab when it is already open.
    void open(const QStringList& paths);
    void close(int index);
    void closeOthers(int index);
    void closeAll();
    void moveTab(int from, int to);
    void select(int index);

    [[nodiscard]] int count() const noexcept { return static_cast<int>(tabs_.size()); }
    [[nodiscard]] BookViewModel* book(int index) const;
    [[nodiscard]] int currentIndex() const noexcept { return current_; }
    [[nodiscard]] BookViewModel* currentBook() const { return book(current_); }

    [[nodiscard]] RecentBooksModel* recentBooks() noexcept { return &recent_; }
    [[nodiscard]] ReadingSettings* readingSettings() noexcept { return &reading_; }
    [[nodiscard]] const QString& recentProblem() const noexcept { return recentProblem_; }
    void clearRecent();

    [[nodiscard]] bool reopenBooks() const;
    void setReopenBooks(bool on);
    // Reopens the books that were open when Folio last stopped while reopening them.
    void reopenSkippedBooks();

    // Export: "Markdown (*.md);;Plain text (*.txt);;Word document (*.docx)", the type used last
    // first, and the name offered for a book (its title, in its folder).
    [[nodiscard]] QString exportFilter() const;
    [[nodiscard]] QString exportPath(const BookViewModel& book) const;
    // Writes the book's text to `path` in the type its extension names; without one, the type
    // used last, whose extension is added. Answers with exported or exportFailed.
    void exportBook(BookViewModel& book, QString path);
    [[nodiscard]] bool isExporting(const BookViewModel& book) const;

    // The core, once started, for Browse.
    [[nodiscard]] std::shared_ptr<const core::Core> core() const noexcept { return host_.core(); }
    [[nodiscard]] bool isOpen(const QString& path) const { return indexOf(path) >= 0; }
    // Browse moved a book's file (to `destination`) or sent it to the Recycle Bin (destination
    // empty): its tab closes, and reopens from the new place.
    void bookFileChanged(const QString& source, const QString& destination);
    // Lists, off the GUI thread, the books in the folder of `book` of its format (any of the
    // format's extensions) or with its file name (any readable format). Answers with browseBooks.
    void findBooksLike(const BookViewModel& book, bool sameName);

signals:
    void statusChanged();
    void tabInserted(int index);
    void tabRemoved(int index);
    void tabMoved(int from, int to);
    void tabChanged(int index);
    void currentChanged(int index);
    // A book could not be opened; its tab is gone.
    void openFailed(const QString& path, const BookViewModel::Problem& problem);
    // Folio stopped while reopening last session's books, so they were not reopened.
    void reopenSkipped(int count);
    void problem(const QString& title, const QString& message);
    void recentChanged();
    void exportStarted(const QString& path);
    void exported(const QString& title, const QString& path);
    void exportFailed(const QString& path, const QString& message);
    // Books for Browse from findBooksLike, possibly none.
    void browseBooks(const QStringList& paths, const QString& description);

private:
    void ready();
    void refreshRecent();
    void saveSession();
    void finishReopening();
    void setStatus(const QString& status);
    [[nodiscard]] int indexOf(const QString& path) const;
    [[nodiscard]] QString markerPath() const;

    CoreHost host_;
    std::vector<BookViewModel*> tabs_;
    int current_ = -1;
    QStringList pending_; // asked for before the core was ready
    QString pendingActive_;
    RecentBooksModel recent_;
    ReadingSettings reading_;
    QString recentProblem_;
    QString status_;
    QStringList skipped_;
    int reopening_ = 0; // books of the last session still opening
    QTimer reopenTimer_;
    bool restoring_ = false;
    std::set<std::uint64_t> exporting_;
    std::unique_ptr<TaskQueue> worker_;
    // Last, so it is destroyed first: an export in progress finishes on its own.
    std::unique_ptr<DetachedQueue> exports_;
};

}
