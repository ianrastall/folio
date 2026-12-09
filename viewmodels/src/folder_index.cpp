#include <folio/folder_index.hpp>

#include <folio/core.hpp>

#include <QDir>
#include <QFileInfo>
#include <QHash>
#include <QRegularExpression>

#include <algorithm>
#include <map>

#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include <shlwapi.h>

namespace {

QString extensionOf(const QString& name)
{
    const qsizetype dot = name.lastIndexOf(QLatin1Char('.'));
    return dot < 0 ? QString() : name.mid(dot).toLower();
}

QString fileName(const QString& path)
{
    const qsizetype slash = std::max(path.lastIndexOf(QLatin1Char('\\')), path.lastIndexOf(QLatin1Char('/')));
    return path.mid(slash + 1);
}

// Keeps years, volume numbers and edition labels: only explicit copy or scan labels go.
const QRegularExpression& copySuffix()
{
    static const QRegularExpression pattern(
        QStringLiteral(R"((?:\s*[-_]\s*copy(?:\s*\(\d+\))?|\s*[\[(]\s*(?:copy(?:\s+\d+)?|ocr|scan(?:ned)?|retail|digital|\d+\s*dpi)\s*[\])])$)"),
        QRegularExpression::CaseInsensitiveOption | QRegularExpression::UseUnicodePropertiesOption);
    return pattern;
}

const QRegularExpression& wordSeparators()
{
    static const QRegularExpression pattern(
        QStringLiteral(R"([^\p{L}\p{N}]+)"), QRegularExpression::UseUnicodePropertiesOption);
    return pattern;
}

// The path the catalog is asked about: the name without copy labels, in the same folder.
QString catalogPath(const QString& path)
{
    const QString name = fileName(path);
    const qsizetype dot = name.lastIndexOf(QLatin1Char('.'));
    const QString stem = folio::FolderIndex::copyStem(path);
    if (stem == (dot < 0 ? name : name.left(dot))) {
        return path;
    }
    return path.left(path.size() - name.size()) + stem + (dot < 0 ? QString() : name.mid(dot));
}

QStringList sortedExtensions(const QSet<QString>& found)
{
    QStringList list(found.begin(), found.end());
    std::ranges::sort(list, [](const QString& a, const QString& b) { return a.compare(b, Qt::CaseInsensitive) < 0; });
    return list;
}

}

folio::FolderIndex::FolderIndex(QStringList paths, int unreadable) : paths_(std::move(paths)), unreadable_(unreadable)
{
    QSet<QString> found;
    for (const QString& path : paths_) {
        found.insert(extensionOf(fileName(path)));
    }
    extensions_ = sortedExtensions(found);
}

std::expected<folio::FolderIndex, QString> folio::FolderIndex::scan(
    const QString& folder, bool recursive, const QSet<QString>& readable, std::stop_token stop)
{
    QStringList paths;
    int unreadable = 0;
    std::vector<QString> pending{QDir::toNativeSeparators(QDir::cleanPath(folder))};
    bool root = true;
    while (!pending.empty() && !stop.stop_requested()) {
        QString directory = pending.back();
        pending.pop_back();
        if (!directory.endsWith(QLatin1Char('\\'))) {
            directory += QLatin1Char('\\');
        }
        const std::wstring pattern = (directory + QLatin1Char('*')).toStdWString();
        WIN32_FIND_DATAW entry{};
        HANDLE find = FindFirstFileExW(
            pattern.c_str(), FindExInfoBasic, &entry, FindExSearchNameMatch, nullptr, FIND_FIRST_EX_LARGE_FETCH);
        if (find == INVALID_HANDLE_VALUE) {
            const DWORD error = GetLastError();
            if (root) {
                return std::unexpected(error == ERROR_PATH_NOT_FOUND || error == ERROR_FILE_NOT_FOUND
                        ? QStringLiteral("%1 was not found.").arg(QDir::toNativeSeparators(folder))
                        : QStringLiteral("%1 could not be read.").arg(QDir::toNativeSeparators(folder)));
            }
            ++unreadable;
            continue;
        }
        root = false;
        do {
            const QString name = QString::fromWCharArray(entry.cFileName);
            if (entry.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) {
                // Junctions can loop back into the search or lead outside the folder.
                if (recursive && name != QLatin1String(".") && name != QLatin1String("..")
                    && !(entry.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT)) {
                    pending.push_back(directory + name);
                }
            } else if (readable.contains(extensionOf(name))) {
                paths << directory + name;
            }
        } while (!stop.stop_requested() && FindNextFileW(find, &entry));
        FindClose(find);
    }
    return FolderIndex(std::move(paths), unreadable);
}

folio::FolderIndex folio::FolderIndex::scanAll(
    const QStringList& folders, bool recursive, const QSet<QString>& readable, std::stop_token stop)
{
    QStringList paths;
    QSet<QString> seen;
    int unreadable = 0;
    for (const QString& folder : folders) {
        if (stop.stop_requested()) {
            break;
        }
        auto index = scan(folder, recursive, readable, stop);
        if (!index) {
            ++unreadable;
            continue;
        }
        unreadable += index->unreadable_;
        for (const QString& path : index->paths_) {
            if (!seen.contains(pathKey(path))) {
                seen.insert(pathKey(path));
                paths << path;
            }
        }
    }
    return FolderIndex(std::move(paths), unreadable);
}

folio::FolderIndex folio::FolderIndex::withFileChange(const QString& source, const QString& destination) const
{
    const QString from = pathKey(source);
    const QString to = destination.isEmpty() ? QString() : pathKey(destination);
    QStringList paths;
    paths.reserve(paths_.size() + 1);
    for (const QString& path : paths_) {
        const QString key = pathKey(path);
        if (key != from && key != to) {
            paths << path;
        }
    }
    if (!destination.isEmpty()) {
        paths << QDir::toNativeSeparators(destination);
    }
    FolderIndex index(std::move(paths), unreadable_);
    for (auto it = catalog_.begin(); it != catalog_.end(); ++it) {
        if (it.key() != from) {
            index.catalog_.insert(it.key(), it.value());
        }
    }
    if (!destination.isEmpty()) {
        index.catalog_.remove(to);
        if (const auto book = core::matchCatalog(catalogPath(destination).toStdString())) {
            index.catalog_.insert(to, {QString::fromUtf8(book->title), QString::fromUtf8(book->edition),
                                          QString::fromUtf8(book->bookType)});
        }
    }
    return index;
}

void folio::FolderIndex::matchCatalog(std::stop_token stop)
{
    for (const QString& path : paths_) {
        if (stop.stop_requested()) {
            return;
        }
        if (const auto book = core::matchCatalog(catalogPath(path).toStdString())) {
            catalog_.insert(pathKey(path), {QString::fromUtf8(book->title), QString::fromUtf8(book->edition),
                                               QString::fromUtf8(book->bookType)});
        }
    }
}

const folio::CatalogEntry* folio::FolderIndex::catalogMatch(const QString& path) const
{
    const auto it = catalog_.constFind(pathKey(path));
    return it == catalog_.constEnd() ? nullptr : &it.value();
}

QStringList folio::FolderIndex::catalogEditions() const
{
    QSet<QString> editions;
    for (const auto& book : catalog_) {
        editions.insert(book.edition);
    }
    return sortedExtensions(editions);
}

std::vector<QString> folio::FolderIndex::matching(
    const FolderFilter& filter, const QSet<QString>& hidden, std::stop_token stop) const
{
    const QStringList words = filter.anyWords.split(QRegularExpression(QStringLiteral(R"(\s+)")), Qt::SkipEmptyParts);
    const QString specific = filter.specific.trimmed();
    const bool wildcard = specific.contains(QLatin1Char('*')) || specific.contains(QLatin1Char('?'));
    std::vector<QString> result;
    for (const QString& path : paths_) {
        if (stop.stop_requested()) {
            return {};
        }
        if (!hidden.isEmpty() && hidden.contains(pathKey(path))) {
            continue;
        }
        const QString name = fileName(path);
        if (!filter.extension.isEmpty() && extensionOf(name) != filter.extension.toLower()) {
            continue;
        }
        if (filter.edition) {
            const CatalogEntry* book = catalogMatch(path);
            if (!book || (!filter.edition->isEmpty() && book->edition != *filter.edition)) {
                continue;
            }
        }
        if (wildcard ? !matchesWildcard(specific, name) : !name.contains(specific, Qt::CaseInsensitive)) {
            continue;
        }
        if (!words.isEmpty()
            && std::ranges::none_of(words, [&](const QString& word) { return name.contains(word, Qt::CaseInsensitive); })) {
            continue;
        }
        result.push_back(path);
    }
    return result;
}

folio::FolderIndex::Matches folio::FolderIndex::find(
    const FolderFilter& filter, int limit, const QSet<QString>& hidden, std::stop_token stop) const
{
    std::vector<QString> all = matching(filter, hidden, stop);
    const auto less = [](const QString& a, const QString& b) { return comparePaths(a, b) < 0; };
    const auto shown = std::min<std::size_t>(all.size(), static_cast<std::size_t>(std::max(0, limit)));
    std::partial_sort(all.begin(), all.begin() + static_cast<std::ptrdiff_t>(shown), all.end(), less);
    Matches matches;
    matches.count = static_cast<int>(all.size());
    matches.paths = QStringList(all.begin(), all.begin() + static_cast<std::ptrdiff_t>(shown));
    return matches;
}

std::vector<folio::CopyGroup> folio::FolderIndex::findCopyGroups(
    const FolderFilter& filter, const QSet<QString>& hidden, std::stop_token stop) const
{
    struct Group {
        QString key;
        QString title;
        QStringList paths;
    };
    QHash<QString, Group> groups;
    for (const QString& path : matching(filter, hidden, stop)) {
        QString title = copyStem(path);
        QString name = title;
        name.remove(QLatin1Char('\'')).remove(QChar(0x2019));
        name = name.replace(wordSeparators(), QStringLiteral(" ")).trimmed();
        const QString lower = name.toLower();
        if (lower.isEmpty() || lower == QLatin1String("cover") || lower == QLatin1String("folder")
            || lower == QLatin1String("readme") || lower == QLatin1String("index")) {
            continue;
        }
        QString key = QStringLiteral("file:") + name;
        if (const CatalogEntry* book = catalogMatch(path)) {
            title = QStringLiteral("%1 · %2").arg(book->title, book->edition);
            key = QStringLiteral("catalog:%1\t%2\t%3").arg(book->title, book->edition, book->bookType);
        }
        Group& group = groups[key.toCaseFolded()];
        if (group.paths.isEmpty()) {
            group.key = key;
            group.title = title;
        }
        group.paths << path;
    }
    std::vector<CopyGroup> result;
    for (auto& group : groups) {
        if (stop.stop_requested()) {
            return {};
        }
        if (group.paths.size() > 1) {
            std::ranges::sort(group.paths, [](const QString& a, const QString& b) { return comparePaths(a, b) < 0; });
            const QString title = catalogMatch(group.paths.front()) ? group.title : copyStem(group.paths.front());
            result.push_back({group.key, title, group.paths});
        }
    }
    std::ranges::sort(result, [](const CopyGroup& a, const CopyGroup& b) {
        const int order = comparePaths(a.title, b.title);
        return order != 0 ? order < 0 : a.key.compare(b.key, Qt::CaseInsensitive) < 0;
    });
    return result;
}

bool folio::FolderIndex::inScope(const QString& folder, const QString& path, bool recursive)
{
    QString base = pathKey(folder);
    if (!base.endsWith(QLatin1Char('/'))) {
        base += QLatin1Char('/');
    }
    const QString file = pathKey(path);
    if (!file.startsWith(base) || file.size() == base.size()) {
        return false;
    }
    return recursive || !file.mid(base.size()).contains(QLatin1Char('/'));
}

int folio::FolderIndex::comparePaths(const QString& a, const QString& b)
{
    const int order = StrCmpLogicalW(reinterpret_cast<const wchar_t*>(a.utf16()), reinterpret_cast<const wchar_t*>(b.utf16()));
    return order != 0 ? order : a.compare(b);
}

QString folio::FolderIndex::copyStem(const QString& path)
{
    const QString name = fileName(path);
    const qsizetype dot = name.lastIndexOf(QLatin1Char('.'));
    QString stem = dot < 0 ? name : name.left(dot);
    for (;;) {
        const QRegularExpressionMatch suffix = copySuffix().match(stem);
        if (!suffix.hasMatch() || suffix.capturedStart() <= 0) {
            return stem;
        }
        stem.truncate(suffix.capturedStart());
        while (!stem.isEmpty()
            && (stem.back() == QLatin1Char(' ') || stem.back() == QLatin1Char('_') || stem.back() == QLatin1Char('.')
                || stem.back() == QLatin1Char('-'))) {
            stem.chop(1);
        }
    }
}

QString folio::FolderIndex::pathKey(const QString& path)
{
    return QDir::cleanPath(QDir::fromNativeSeparators(path)).toCaseFolded();
}

bool folio::FolderIndex::matchesWildcard(const QString& pattern, const QString& name)
{
    const QString p = pattern.toCaseFolded();
    const QString n = name.toCaseFolded();
    qsizetype pi = 0;
    qsizetype ni = 0;
    qsizetype star = -1;
    qsizetype resume = 0;
    while (ni < n.size()) {
        if (pi < p.size() && (p[pi] == QLatin1Char('?') || p[pi] == n[ni])) {
            ++pi;
            ++ni;
        } else if (pi < p.size() && p[pi] == QLatin1Char('*')) {
            star = pi++;
            resume = ni;
        } else if (star >= 0) {
            pi = star + 1;
            ni = ++resume;
        } else {
            return false;
        }
    }
    while (pi < p.size() && p[pi] == QLatin1Char('*')) {
        ++pi;
    }
    return pi == p.size();
}
