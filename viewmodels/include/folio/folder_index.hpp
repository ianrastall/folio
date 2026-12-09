#pragma once

// The readable files under a folder or the watched folders, for Browse: scanned by name only,
// without opening a book. Filters, copy groups and the D&D catalog work on this snapshot.

#include <QHash>
#include <QSet>
#include <QString>
#include <QStringList>

#include <expected>
#include <optional>
#include <stop_token>
#include <vector>

namespace folio {

struct FolderFilter {
    // ".pdf" and so on, or empty for every type.
    QString extension;
    // Names containing any of these words (separated by spaces), or every name when empty.
    QString anyWords;
    // Names containing this text, or matching it as a whole when it has * or ?.
    QString specific;
    // Books of this D&D catalog edition; an empty string means any catalog book.
    std::optional<QString> edition;
};

struct CatalogEntry {
    QString title;
    QString edition;
    QString bookType;
};

// Files whose names say they are copies of one book.
struct CopyGroup {
    QString key;
    QString title;
    QStringList paths;
};

class FolderIndex {
public:
    struct Matches {
        // The first matches in natural order, at most the limit.
        QStringList paths;
        // Every match.
        int count = 0;
    };

    FolderIndex() = default;

    // The readable files in `folder` (and its subfolders when `recursive`), skipping junctions
    // and symbolic links to folders. `readable` holds lower-case extensions with their dot.
    // Fails when the folder itself cannot be read; a subfolder that cannot be read is counted.
    static std::expected<FolderIndex, QString> scan(
        const QString& folder, bool recursive, const QSet<QString>& readable, std::stop_token stop = {});
    // Several folders together. A folder that cannot be read is counted with the unreadable.
    static FolderIndex scanAll(
        const QStringList& folders, bool recursive, const QSet<QString>& readable, std::stop_token stop = {});

    // The same files after `source` moved to `destination` (empty: it is gone).
    [[nodiscard]] FolderIndex withFileChange(const QString& source, const QString& destination) const;
    // Looks every file up in the bundled D&D catalog.
    void matchCatalog(std::stop_token stop = {});

    [[nodiscard]] int count() const noexcept { return static_cast<int>(paths_.size()); }
    [[nodiscard]] const QStringList& paths() const noexcept { return paths_; }
    // Lower-case extensions found, with their dot, in order.
    [[nodiscard]] const QStringList& extensions() const noexcept { return extensions_; }
    [[nodiscard]] int unreadableFolders() const noexcept { return unreadable_; }
    [[nodiscard]] const CatalogEntry* catalogMatch(const QString& path) const;
    // The catalog editions found, in order.
    [[nodiscard]] QStringList catalogEditions() const;

    // `hidden` holds keys (pathKey) of files to leave out.
    [[nodiscard]] Matches find(
        const FolderFilter& filter, int limit, const QSet<QString>& hidden = {}, std::stop_token stop = {}) const;
    // Groups of two or more matching files that are copies of one book, by catalog entry or by name.
    [[nodiscard]] std::vector<CopyGroup> findCopyGroups(
        const FolderFilter& filter, const QSet<QString>& hidden = {}, std::stop_token stop = {}) const;

    // Whether `path` is inside `folder` (directly, unless `recursive`).
    [[nodiscard]] static bool inScope(const QString& folder, const QString& path, bool recursive);
    // Explorer's order: numbers by value, case ignored.
    [[nodiscard]] static int comparePaths(const QString& a, const QString& b);
    // The name without copy or scan labels such as " - Copy" or "(OCR)".
    [[nodiscard]] static QString copyStem(const QString& path);
    // Compares paths as Windows does.
    [[nodiscard]] static QString pathKey(const QString& path);
    // A file name against a pattern with * and ?, case ignored.
    [[nodiscard]] static bool matchesWildcard(const QString& pattern, const QString& name);

private:
    FolderIndex(QStringList paths, int unreadable);
    [[nodiscard]] std::vector<QString> matching(
        const FolderFilter& filter, const QSet<QString>& hidden, std::stop_token stop) const;

    QStringList paths_;
    QStringList extensions_;
    int unreadable_ = 0;
    QHash<QString, CatalogEntry> catalog_;
};

}
