#pragma once

// Browse: one sample page (or a sample of the text) from each of several candidate copies of a
// book, side by side, to choose between them. Books come from a list, a folder or the watched
// folders. Previews open books without touching the library and close them again.

#include <folio/core.hpp>
#include <folio/folder_index.hpp>
#include <folio/folder_watcher.hpp>

#include <QImage>
#include <QObject>
#include <QPointF>
#include <QSet>
#include <QStringList>
#include <QTimer>

#include <cstdint>
#include <memory>
#include <optional>
#include <stop_token>
#include <vector>

namespace folio {

class DetachedQueue;

struct BrowseFact {
    QString label;
    QString value;
};

// One book in the comparison.
struct BrowseCard {
    // The sampled page of a paged book.
    struct Page {
        std::uint32_t index = 0;
        int count = 0;
        // In points.
        double width = 0;
        double height = 0;
        // Source pixels of the whole page for a scan, or 0.
        double nativeWidth = 0;
        double nativeHeight = 0;
        // Where the page's text is centred, if it has any.
        std::optional<QPointF> center;
        [[nodiscard]] bool hasNativePixels() const noexcept { return nativeWidth > 0 && nativeHeight > 0; }
    };

    std::uint64_t id = 0;
    QString path;
    QString name;
    // "Title · Edition · Type" for a book of the D&D catalog.
    QString catalogLabel;
    // "Page 10 of 179 · 150%", or "Section 2 of 9".
    QString shown;
    // A sample of the text of a reflowable book.
    QString excerpt;
    QString problem;
    std::vector<BrowseFact> facts;
    // The part of the page shown, at the screen's pixel density, and where it sits in the
    // snapshot, in device-independent pixels.
    QImage picture;
    QPointF pictureOffset;
    bool loading = true;
    bool best = false;
    // False while the file is being moved or sent to the Recycle Bin.
    bool canChangeFile = true;
    bool previewFailed = false;
    bool detailsAvailable = false;

    std::optional<Page> page;
    bool inspected = false;
    QPointF center{0.5, 0.5};
    // This card's own zoom when snapshots do not move together; empty for the common zoom.
    QString zoom;
    long long frame = 0;
    long long drawnFrame = 0;
    long long lastDraw = 0;
};

class BrowseViewModel : public QObject {
    Q_OBJECT

public:
    static constexpr int maxBooks = 300;
    // The side of a snapshot, in device-independent pixels.
    static constexpr int snapshotSize = 600;

    enum class NoticeKind { info, success, warning, error };

    explicit BrowseViewModel(std::shared_ptr<const core::Core> core, QObject* parent = nullptr);
    ~BrowseViewModel() override;

    // Readable extensions, lower case with their dot.
    [[nodiscard]] static QSet<QString> readableExtensions();

    // What to compare: a list of books, a folder to search, or the watched folders.
    void showBooks(const QStringList& paths, const QString& description);
    void showFolder(const QString& folder);
    void showWatchedFolders(const QStringList& folders);
    // The watched folders changed in Settings: rescans if they are shown.
    void updateWatchedFolders(const QStringList& folders);
    // Adds chosen books, including any removed from the comparison before.
    void addBooks(const QStringList& paths);

    [[nodiscard]] int count() const noexcept { return static_cast<int>(cards_.size()); }
    [[nodiscard]] const BrowseCard& card(int index) const { return *cards_[static_cast<std::size_t>(index)]; }
    [[nodiscard]] int indexOf(std::uint64_t id) const;
    [[nodiscard]] const QString& status() const noexcept { return status_; }

    // Sampling: "3", "10" or "random".
    [[nodiscard]] const QString& sample() const noexcept { return sample_; }
    void setSample(const QString& sample);
    // Other random pages.
    void reroll();

    // Zoom: "1", "1.5", "2", "3", "4" or "native". The zoom shown is the active card's when
    // snapshots do not move together.
    [[nodiscard]] QString shownZoom() const;
    void setZoom(const QString& zoom);
    [[nodiscard]] bool linked() const noexcept { return linked_; }
    void setLinked(bool on);
    // Ctrl+wheel over a snapshot: one zoom step in or out.
    void stepZoom(std::uint64_t id, int steps);
    // Drags a snapshot by a distance in device-independent pixels.
    void pan(std::uint64_t id, QPointF distance);
    void activate(std::uint64_t id);

    // The cards on screen, drawn first, and the screen's pixel density.
    void setVisibleCards(const QSet<std::uint64_t>& ids);
    void setScale(double scale);

    void toggleBest(std::uint64_t id);
    // Removes a card from this comparison. The file is not touched.
    void hide(std::uint64_t id);
    void retry(std::uint64_t id);
    // Facts that need the whole book (PDF and reflowable books).
    void showDetails(std::uint64_t id);
    void moveFile(std::uint64_t id, const QString& folder);
    void recycleFile(std::uint64_t id);
    [[nodiscard]] bool changingFile() const noexcept { return !fileActionPath_.isEmpty(); }

    // Folder search.
    [[nodiscard]] bool hasFolderScope() const noexcept { return !folder_.isEmpty() || watched_.has_value(); }
    [[nodiscard]] bool watchingFolders() const noexcept { return watched_.has_value(); }
    [[nodiscard]] const QString& folder() const noexcept { return folder_; }
    [[nodiscard]] QString folderLabel() const;
    [[nodiscard]] bool recursive() const noexcept { return recursive_; }
    void setRecursive(bool on);
    void refresh();
    // "All file types" and the types found.
    [[nodiscard]] const QStringList& fileTypes() const noexcept { return fileTypes_; }
    [[nodiscard]] int fileType() const noexcept { return fileType_; }
    [[nodiscard]] bool fileTypesEnabled() const noexcept { return fileTypes_.size() > 1 && !scanning(); }
    void setFileType(int index);
    void setWords(const QString& words) { words_ = words; }
    void setSpecific(const QString& specific) { specific_ = specific; }
    // "All books", "All D&D books" and the catalog editions found; shown when any are.
    [[nodiscard]] const QStringList& catalogOptions() const noexcept { return catalogOptions_; }
    [[nodiscard]] int catalogOption() const noexcept { return catalogOption_; }
    void setCatalogOption(int index);
    void search();
    [[nodiscard]] bool multipleCopies() const noexcept { return multipleCopies_; }
    void setMultipleCopies(bool on);
    [[nodiscard]] QStringList copyGroupLabels() const;
    [[nodiscard]] int copyGroup() const noexcept { return copyGroup_; }
    void selectCopyGroup(int index);
    void stepCopyGroup(int step);
    [[nodiscard]] bool canAddBooks() const noexcept { return !hasFolderScope() || !multipleCopies_; }

signals:
    void cardsReset();
    void cardsAdded(int first, int count);
    void cardRemoved(int index);
    void cardChanged(int index);
    void statusChanged();
    // The folder search controls, the zoom shown or the copy groups changed.
    void controlsChanged();
    // A new copy group is shown: scroll to its first card.
    void scrollToStart();
    void notice(NoticeKind kind, const QString& title, const QString& message);
    void noticeHidden();
    // A file was moved (destination given) or sent to the Recycle Bin.
    void fileChanged(const QString& source, const QString& destination);

private:
    struct Pose {
        QString zoom;
        double scale = 1;
        std::optional<QPointF> center;
    };
    struct Picture {
        QImage image;
        QPointF offset;
    };
    struct Inspected;

    BrowseCard* find(std::uint64_t id) const;
    BrowseCard* findPath(const QString& path) const;
    void changed(const BrowseCard& card);
    void beginFolderView(bool showResults);
    void watchFolders();
    bool replaceBooks(const QStringList& paths, const QString& description, std::optional<int> matchCount = {},
        bool keepExisting = false);
    void appendBooks(const QStringList& paths, bool restoreHidden);
    void replaceCard(BrowseCard& card, const QString& destination);
    void resetCardActions();
    void showStatus();
    void setStatus(const QString& status);
    void pump();
    [[nodiscard]] bool current(const BrowseCard* card, const QString& path, int generation) const;
    void trimOffscreenPictures();
    void resample();
    static void resetPreview(BrowseCard& card);
    void applyPicture(BrowseCard& card, const BrowseCard::Page& page, Picture picture, const Pose& pose);
    [[nodiscard]] static Picture draw(
        const core::Core& core, std::uint64_t book, const BrowseCard::Page& page, const Pose& pose);
    [[nodiscard]] QString commonZoom() const { return zoom_; }
    [[nodiscard]] QString zoomFor(const BrowseCard& card) const;
    void setCommonZoom(const QString& zoom);
    void redraw(BrowseCard& card);
    void redrawAll();
    void updateBest();
    void changeFile(std::uint64_t id, const QString& destination, bool recycle);
    void finishFileChange(const QString& source, const QString& destination, bool recycle, const QString& error);
    [[nodiscard]] QString catalogLabel(const QString& path) const;
    [[nodiscard]] QString unreadableNote() const;
    [[nodiscard]] QString scopeLabel() const;
    [[nodiscard]] bool scanning() const noexcept { return scanId_ != 0; }
    void cancelFolderWork();
    void scanFolder(const QString& changedSource = {}, const QString& destination = {});
    void applyScan(std::shared_ptr<FolderIndex> index, const QString& changedSource, const QString& previousType);
    [[nodiscard]] FolderFilter filter() const;
    void resetCopyNavigation();
    void applyCopyGroups(std::vector<CopyGroup> groups);
    void showCopyGroup(int index);
    void updateCatalogOptions(const QStringList& editions);

    std::shared_ptr<const core::Core> core_;
    std::vector<std::unique_ptr<BrowseCard>> cards_;
    std::uint64_t nextId_ = 1;
    QSet<std::uint64_t> visible_;
    QSet<QString> hidden_;
    QString bestPath_;
    QString fileActionPath_;
    QString description_;
    QString status_;
    std::optional<int> matchCount_;
    int generation_ = 0;
    long long drawOrder_ = 0;
    bool working_ = false;
    std::optional<QPointF> linkedCenter_;
    std::uint64_t active_ = 0;
    double scale_ = 1;
    QString sample_;
    QString zoom_;
    bool linked_ = true;

    QString folder_;
    std::optional<QStringList> watched_;
    bool recursive_ = true;
    QStringList fileTypes_;
    int fileType_ = 0;
    QString words_;
    QString specific_;
    QStringList catalogOptions_;
    int catalogOption_ = 0;
    bool multipleCopies_ = false;
    std::vector<CopyGroup> copyGroups_;
    int copyGroup_ = -1;
    std::shared_ptr<const FolderIndex> index_;
    std::uint64_t scanId_ = 0;
    std::uint64_t searchId_ = 0;
    std::uint64_t nextJob_ = 1;
    std::stop_source scanStop_;
    std::stop_source searchStop_;
    bool searchDuringScan_ = false;
    bool searched_ = false;
    services::FolderWatcher watcher_;
    QTimer watchTimer_;

    // Last, so they are destroyed first: work in progress finishes on its own.
    std::unique_ptr<DetachedQueue> previews_;
    std::unique_ptr<DetachedQueue> folders_;
};

}
