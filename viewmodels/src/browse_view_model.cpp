#include <folio/browse_view_model.hpp>

#include <folio/file_operations.hpp>
#include <folio/item_models.hpp>
#include <folio/jupiter_import.hpp>
#include <folio/workers.hpp>

#include <QDateTime>
#include <QDir>
#include <QFileInfo>
#include <QLocale>
#include <QRandomGenerator>
#include <QSettings>

#include <algorithm>
#include <cmath>

namespace {

constexpr double pointsToDips = 96.0 / 72.0;
const QString allFileTypes = QStringLiteral("All file types");
const QString allBooks = QStringLiteral("All books");
const QString allDndBooks = QStringLiteral("All D&D books");
const QStringList zoomSteps{QStringLiteral("1"), QStringLiteral("1.5"), QStringLiteral("2"), QStringLiteral("3"),
    QStringLiteral("4")};

bool samePath(const QString& a, const QString& b)
{
    return !a.isEmpty() && !b.isEmpty() && folio::FolderIndex::pathKey(a) == folio::FolderIndex::pathKey(b);
}

double zoomFactor(const QString& zoom)
{
    return zoomSteps.contains(zoom) ? zoom.toDouble() : 1.0;
}

QString validZoom(const QString& zoom)
{
    return zoomSteps.contains(zoom) || zoom == QLatin1String("native") ? zoom : QStringLiteral("1");
}

QString validSample(const QString& sample)
{
    return sample == QLatin1String("3") || sample == QLatin1String("random") ? sample : QStringLiteral("10");
}

struct Axis {
    float start = 0;
    float end = 0;
    std::uint32_t length = 0;
    int offset = 0;
};

Axis cropAxis(double center, int extent, int viewport)
{
    const int start = static_cast<int>(std::lround(center * extent - viewport / 2.0));
    const int from = std::max(0, start);
    const int to = std::max(from + 1, std::min(extent, start + viewport));
    return {static_cast<float>(from) / static_cast<float>(extent),
        std::min(1.0f, static_cast<float>(to) / static_cast<float>(extent)), static_cast<std::uint32_t>(to - from),
        from - start};
}

QSizeF pixelExtent(const folio::BrowseCard::Page& page, const QString& zoom, double scale)
{
    if (zoom == QLatin1String("native") && page.hasNativePixels()) {
        return {page.nativeWidth, page.nativeHeight};
    }
    const double factor = zoomFactor(zoom);
    return {page.width * pointsToDips * factor * scale, page.height * pointsToDips * factor * scale};
}

QString fileSize(qint64 bytes)
{
    const double size = static_cast<double>(bytes);
    return size >= 1024.0 * 1024.0 ? QStringLiteral("%1 MB").arg(size / (1024.0 * 1024.0), 0, 'f', 1)
                                    : QStringLiteral("%1 KB").arg(size / 1024.0, 0, 'f', 1);
}

}

// What inspecting a book for its card found.
struct folio::BrowseViewModel::Inspected {
    std::vector<BrowseFact> facts;
    QString shown;
    QString text;
    QString problem;
    std::optional<BrowseCard::Page> page;
    std::optional<Picture> picture;
    bool hasDetails = false;
};

folio::BrowseViewModel::BrowseViewModel(std::shared_ptr<const core::Core> core, QObject* parent)
    : QObject(parent)
    , core_(std::move(core))
    , previews_(std::make_unique<DetachedQueue>(this))
    , folders_(std::make_unique<DetachedQueue>(this))
{
    const QSettings settings;
    sample_ = validSample(settings.value(keys::browseSample).toString());
    zoom_ = validZoom(settings.value(keys::browseZoom).toString());
    fileTypes_ = {allFileTypes};
    catalogOptions_ = {allBooks, allDndBooks};
    watchTimer_.setInterval(900);
    connect(&watchTimer_, &QTimer::timeout, this, [this] {
        if (!scanning() && fileActionPath_.isEmpty() && watcher_.changed()) {
            scanFolder();
        }
    });
}

folio::BrowseViewModel::~BrowseViewModel()
{
    scanStop_.request_stop();
    searchStop_.request_stop();
    watcher_.stop();
    previews_.reset();
    folders_.reset();
}

QSet<QString> folio::BrowseViewModel::readableExtensions()
{
    static const QSet<QString> extensions = [] {
        QSet<QString> result;
        if (const auto formats = core::formats()) {
            for (const auto& format : *formats) {
                for (const auto& extension : format.extensions) {
                    result.insert(QLatin1Char('.') + qt(extension).toLower());
                }
            }
        }
        return result;
    }();
    return extensions;
}

// ---- What is compared -----------------------------------------------------------------------

void folio::BrowseViewModel::showBooks(const QStringList& paths, const QString& description)
{
    watcher_.stop();
    watchTimer_.stop();
    cancelFolderWork();
    folder_.clear();
    watched_.reset();
    resetCopyNavigation();
    resetCardActions();
    replaceBooks(paths, description);
    emit controlsChanged();
}

void folio::BrowseViewModel::showFolder(const QString& folder)
{
    watcher_.stop();
    watchTimer_.stop();
    folder_ = QDir::toNativeSeparators(folder);
    watched_.reset();
    beginFolderView(false);
}

void folio::BrowseViewModel::showWatchedFolders(const QStringList& folders)
{
    folder_.clear();
    watched_ = folders;
    beginFolderView(true);
    watchFolders();
}

void folio::BrowseViewModel::updateWatchedFolders(const QStringList& folders)
{
    if (watched_) {
        watched_ = folders;
        watchFolders();
        emit controlsChanged();
        scanFolder();
    }
}

QString folio::BrowseViewModel::folderLabel() const
{
    if (!watched_) {
        return folder_;
    }
    if (watched_->size() == 1) {
        return QDir::toNativeSeparators(watched_->front());
    }
    if (watched_->size() > 1) {
        return QStringLiteral("%1 watched folders").arg(QLocale().toString(watched_->size()));
    }
    return QStringLiteral("Add a folder in Settings to watch it here.");
}

void folio::BrowseViewModel::beginFolderView(bool showResults)
{
    cancelFolderWork();
    searched_ = showResults || multipleCopies_;
    resetCardActions();
    resetCopyNavigation();
    fileTypes_ = {allFileTypes};
    fileType_ = 0;
    updateCatalogOptions({});
    replaceBooks({}, {});
    emit controlsChanged();
    scanFolder();
}

void folio::BrowseViewModel::watchFolders()
{
    watcher_.stop();
    watchTimer_.stop();
    if (watched_ && !watched_->isEmpty()) {
        watcher_.watch(*watched_, recursive_);
        watchTimer_.start();
    }
}

void folio::BrowseViewModel::addBooks(const QStringList& paths)
{
    if (canAddBooks() && !paths.isEmpty()) {
        appendBooks(paths, true);
    }
}

bool folio::BrowseViewModel::replaceBooks(
    const QStringList& paths, const QString& description, std::optional<int> matchCount, bool keepExisting)
{
    description_ = description;
    matchCount_ = matchCount;
    if (keepExisting) {
        const qsizetype shown = std::min<qsizetype>(paths.size(), maxBooks);
        bool same = static_cast<qsizetype>(cards_.size()) == shown;
        for (qsizetype i = 0; same && i < shown; ++i) {
            same = samePath(cards_[static_cast<std::size_t>(i)]->path, paths[i]);
        }
        if (same) {
            for (const auto& card : cards_) {
                card->catalogLabel = catalogLabel(card->path);
                changed(*card);
            }
            showStatus();
            pump();
            return false;
        }
    }
    ++generation_;
    cards_.clear();
    linkedCenter_.reset();
    active_ = 0;
    emit cardsReset();
    emit controlsChanged();
    appendBooks(paths, false);
    return true;
}

void folio::BrowseViewModel::appendBooks(const QStringList& paths, bool restoreHidden)
{
    QSet<QString> known;
    for (const auto& card : cards_) {
        known.insert(FolderIndex::pathKey(card->path));
    }
    QStringList added;
    for (const QString& path : paths) {
        const QString key = FolderIndex::pathKey(path);
        if ((restoreHidden || !hidden_.contains(key)) && !known.contains(key)) {
            known.insert(key);
            added << QDir::toNativeSeparators(path);
        }
    }
    std::ranges::sort(added, [](const QString& a, const QString& b) { return FolderIndex::comparePaths(a, b) < 0; });
    const int first = count();
    const int room = std::max(0, maxBooks - first);
    for (const QString& path : added.mid(0, room)) {
        hidden_.remove(FolderIndex::pathKey(path));
        auto card = std::make_unique<BrowseCard>();
        card->id = nextId_++;
        card->path = path;
        card->name = QFileInfo(path).fileName();
        card->canChangeFile = !samePath(path, fileActionPath_);
        card->catalogLabel = catalogLabel(path);
        card->best = samePath(path, bestPath_);
        cards_.push_back(std::move(card));
    }
    if (count() > first) {
        emit cardsAdded(first, count() - first);
    }
    showStatus();
    pump();
}

QString folio::BrowseViewModel::catalogLabel(const QString& path) const
{
    const CatalogEntry* book = index_ ? index_->catalogMatch(path) : nullptr;
    return book ? QStringLiteral("%1 · %2 · %3").arg(book->title, book->edition, book->bookType) : QString();
}

void folio::BrowseViewModel::resetCardActions()
{
    hidden_.clear();
    bestPath_.clear();
    emit noticeHidden();
}

void folio::BrowseViewModel::showStatus()
{
    if (cards_.empty()) {
        setStatus(description_);
        return;
    }
    const QLocale locale;
    QString count;
    if (matchCount_ && *matchCount_ > maxBooks) {
        count = QStringLiteral("%1 of %2 matching books").arg(locale.toString(this->count()), locale.toString(*matchCount_));
    } else {
        count = this->count() == 1 ? QStringLiteral("1 book") : QStringLiteral("%1 books").arg(this->count());
    }
    const QString limit = !matchCount_ && this->count() >= maxBooks
        ? QStringLiteral(" (up to %1 shown)").arg(maxBooks)
        : QString();
    setStatus(description_.isEmpty() ? count + limit : QStringLiteral("%1%2 · %3").arg(count, limit, description_));
}

void folio::BrowseViewModel::setStatus(const QString& status)
{
    if (status_ != status) {
        status_ = status;
        emit statusChanged();
    }
}

int folio::BrowseViewModel::indexOf(std::uint64_t id) const
{
    for (std::size_t i = 0; i < cards_.size(); ++i) {
        if (cards_[i]->id == id) {
            return static_cast<int>(i);
        }
    }
    return -1;
}

folio::BrowseCard* folio::BrowseViewModel::find(std::uint64_t id) const
{
    const int index = indexOf(id);
    return index < 0 ? nullptr : cards_[static_cast<std::size_t>(index)].get();
}

folio::BrowseCard* folio::BrowseViewModel::findPath(const QString& path) const
{
    for (const auto& card : cards_) {
        if (samePath(card->path, path)) {
            return card.get();
        }
    }
    return nullptr;
}

void folio::BrowseViewModel::changed(const BrowseCard& card)
{
    if (const int index = indexOf(card.id); index >= 0) {
        emit cardChanged(index);
    }
}

// ---- Previews -------------------------------------------------------------------------------

void folio::BrowseViewModel::setVisibleCards(const QSet<std::uint64_t>& ids)
{
    QSet<std::uint64_t> added = ids;
    const bool more = !added.subtract(visible_).isEmpty();
    visible_ = ids;
    if (more) {
        pump();
    }
}

void folio::BrowseViewModel::setScale(double scale)
{
    if (scale > 0 && scale != scale_) {
        scale_ = scale;
        redrawAll();
    }
}

// Draws the cards on screen, new ones first, then updates snapshots that moved. One card at a
// time: each preview opens its book, and a file being moved must not be open.
void folio::BrowseViewModel::pump()
{
    if (working_ || !previews_) {
        return;
    }
    BrowseCard* next = nullptr;
    for (const auto& card : cards_) {
        if (visible_.contains(card->id) && card->canChangeFile
            && (!card->inspected || (card->page && card->picture.isNull() && card->drawnFrame != card->frame))) {
            next = card.get();
            break;
        }
    }
    if (!next) {
        for (const auto& card : cards_) {
            if (visible_.contains(card->id) && card->canChangeFile && card->page && card->drawnFrame != card->frame
                && (!next || card->lastDraw < next->lastDraw)) {
                next = card.get();
            }
        }
    }
    // A small comparison finishes even before the view reports what is on screen.
    if (!next && cards_.size() <= 6) {
        for (const auto& card : cards_) {
            if (card->canChangeFile && !card->inspected) {
                next = card.get();
                break;
            }
        }
    }
    if (!next) {
        return;
    }
    working_ = true;
    const std::uint64_t id = next->id;
    const int generation = generation_;
    const QString path = next->path;
    const long long frame = next->frame;
    Pose pose{linked_ ? commonZoom() : zoomFor(*next), scale_,
        linked_ ? linkedCenter_ : (next->inspected ? std::optional<QPointF>(next->center) : std::nullopt)};
    auto core = core_;

    if (!next->inspected) {
        previews_->submit([this, core, id, generation, path, frame, pose, sample = sample_](
                              const DetachedQueue::Deliver& deliver) {
            Inspected result;
            QString failure;
            const QFileInfo file(path);
            result.facts.push_back({QStringLiteral("Folder"), QDir::toNativeSeparators(file.absolutePath())});
            if (file.exists()) {
                result.facts.push_back({QStringLiteral("File size"), fileSize(file.size())});
                result.facts.push_back({QStringLiteral("Last modified"),
                    QLocale().toString(file.lastModified(), QLocale::ShortFormat)});
            }
            if (auto book = core->openBook(utf8(path), true); !book) {
                failure = qt(book.error().message);
            } else {
                result.facts.push_back({QStringLiteral("Format"), qt(book->formatName)});
                const bool paged = book->layout == core::Layout::Paged;
                const int count = static_cast<int>(paged ? book->pages.size() : book->spine.size());
                const int last = std::max(0, count - 1);
                const int index = sample == QLatin1String("3") ? std::min(2, last)
                    : sample == QLatin1String("random")       ? static_cast<int>(QRandomGenerator::global()->bounded(std::max(1, count)))
                                                              : std::min(9, last);
                if (auto inspection = core->inspectBook(book->id, static_cast<std::uint32_t>(index), true); !inspection) {
                    failure = qt(inspection.error().message);
                } else {
                    for (const auto& fact : inspection->facts) {
                        result.facts.push_back({qt(fact.label), qt(fact.value)});
                    }
                    if (paged && count > 0) {
                        BrowseCard::Page page;
                        page.index = static_cast<std::uint32_t>(index);
                        page.count = count;
                        page.width = book->pages[static_cast<std::size_t>(index)].width;
                        page.height = book->pages[static_cast<std::size_t>(index)].height;
                        page.nativeWidth = inspection->nativeWidth;
                        page.nativeHeight = inspection->nativeHeight;
                        if (inspection->center) {
                            page.center = QPointF(inspection->center->first, inspection->center->second);
                        }
                        result.hasDetails = book->formatKey == "pdf";
                        Pose first = pose;
                        if (!first.center) {
                            first.center = page.center.value_or(QPointF(0.5, 0.5));
                        }
                        Picture picture = draw(*core, book->id, page, first);
                        if (picture.image.isNull()) {
                            failure = QStringLiteral("The preview could not be displayed.");
                        } else {
                            result.page = page;
                            result.picture = std::move(picture);
                        }
                    } else if (paged) {
                        failure = QStringLiteral("This book has no pages.");
                    } else if (auto excerpt = core->sampleText(book->id, static_cast<std::uint32_t>(index)); !excerpt) {
                        failure = qt(excerpt.error().message);
                    } else {
                        result.shown = QStringLiteral("Section %1 of %2").arg(excerpt->index + 1).arg(count);
                        result.text = qt(excerpt->text);
                        if (result.text.trimmed().isEmpty()) {
                            result.problem = QStringLiteral("This book has no text to show.");
                        }
                        result.hasDetails = true;
                    }
                }
                (void)core->closeBook(book->id);
            }
            deliver([this, id, generation, path, frame, pose, failure, result = std::move(result)]() mutable {
                working_ = false;
                BrowseCard* card = find(id);
                if (current(card, path, generation)) {
                    card->facts = std::move(result.facts);
                    card->inspected = true;
                    if (!failure.isEmpty()) {
                        card->problem = failure;
                        card->previewFailed = true;
                    } else {
                        card->shown = result.shown;
                        card->excerpt = result.text;
                        card->problem = result.problem;
                        card->detailsAvailable = result.hasDetails;
                        card->page = result.page;
                        card->previewFailed = false;
                        if (result.page) {
                            card->center = result.page->center.value_or(QPointF(0.5, 0.5));
                            if (result.page->center && !linkedCenter_) {
                                linkedCenter_ = card->center;
                                if (linked_) {
                                    for (const auto& other : cards_) {
                                        if (other->id != id) {
                                            ++other->frame;
                                        }
                                    }
                                }
                            }
                            applyPicture(*card, *result.page, std::move(*result.picture), pose);
                        }
                    }
                    card->loading = false;
                    card->lastDraw = ++drawOrder_;
                    card->drawnFrame = frame;
                    changed(*card);
                    trimOffscreenPictures();
                }
                pump();
            });
        });
        return;
    }

    const BrowseCard::Page page = *next->page;
    if (!pose.center) {
        pose.center = next->center;
    }
    previews_->submit([this, core, id, generation, path, frame, pose, page](const DetachedQueue::Deliver& deliver) {
        Picture picture;
        QString failure;
        if (auto book = core->openBook(utf8(path), true); !book) {
            failure = qt(book.error().message);
        } else {
            picture = draw(*core, book->id, page, pose);
            if (picture.image.isNull()) {
                failure = QStringLiteral("The preview could not be displayed.");
            }
            (void)core->closeBook(book->id);
        }
        deliver([this, id, generation, path, frame, pose, page, failure, picture = std::move(picture)]() mutable {
            working_ = false;
            BrowseCard* card = find(id);
            if (current(card, path, generation)) {
                if (failure.isEmpty()) {
                    applyPicture(*card, page, std::move(picture), pose);
                    card->previewFailed = false;
                } else {
                    card->problem = failure;
                    card->previewFailed = true;
                    card->picture = QImage();
                }
                card->loading = false;
                card->lastDraw = ++drawOrder_;
                card->drawnFrame = frame;
                changed(*card);
                trimOffscreenPictures();
            }
            pump();
        });
    });
}

bool folio::BrowseViewModel::current(const BrowseCard* card, const QString& path, int generation) const
{
    return card && generation == generation_ && card->canChangeFile && samePath(card->path, path);
}

folio::BrowseViewModel::Picture folio::BrowseViewModel::draw(
    const core::Core& core, std::uint64_t book, const BrowseCard::Page& page, const Pose& pose)
{
    const QSizeF extent = pixelExtent(page, pose.zoom, pose.scale);
    const int side = static_cast<int>(std::lround(snapshotSize * pose.scale));
    const int width = static_cast<int>(std::clamp(std::round(extent.width()), 1.0, 500'000.0));
    const int height = static_cast<int>(std::clamp(std::round(extent.height()), 1.0, 500'000.0));
    const QPointF center = pose.center.value_or(QPointF(0.5, 0.5));
    const Axis x = cropAxis(center.x(), width, side);
    const Axis y = cropAxis(center.y(), height, side);
    QImage image(static_cast<int>(x.length), static_cast<int>(y.length), QImage::Format_ARGB32_Premultiplied);
    if (image.isNull()
        || !core.renderRegion(book, page.index, x.start, y.start, x.end, y.end, x.length, y.length, image.bits(),
            static_cast<std::size_t>(image.bytesPerLine()))) {
        return {};
    }
    image.setDevicePixelRatio(pose.scale);
    return {std::move(image), QPointF(x.offset / pose.scale, y.offset / pose.scale)};
}

void folio::BrowseViewModel::applyPicture(
    BrowseCard& card, const BrowseCard::Page& page, Picture picture, const Pose& pose)
{
    card.picture = std::move(picture.image);
    card.pictureOffset = picture.offset;
    card.problem.clear();
    const QString zoom = pose.zoom == QLatin1String("native")
        ? (page.hasNativePixels() ? QStringLiteral("Native pixels") : QStringLiteral("100% (no native pixels)"))
        : QStringLiteral("%1%").arg(std::lround(zoomFactor(pose.zoom) * 100));
    card.shown = QStringLiteral("Page %1 of %2 · %3").arg(page.index + 1).arg(page.count).arg(zoom);
}

// Keeps recent snapshots for scrolling back, within a pixel budget.
void folio::BrowseViewModel::trimOffscreenPictures()
{
    constexpr qint64 budget = 24LL * 1024 * 1024;
    std::vector<BrowseCard*> offscreen;
    for (const auto& card : cards_) {
        if (!card->picture.isNull() && !visible_.contains(card->id)) {
            offscreen.push_back(card.get());
        }
    }
    std::ranges::sort(offscreen, [](const BrowseCard* a, const BrowseCard* b) { return a->lastDraw > b->lastDraw; });
    qint64 bytes = 0;
    for (BrowseCard* card : offscreen) {
        const qint64 size = card->picture.sizeInBytes();
        if (bytes + size <= budget) {
            bytes += size;
            continue;
        }
        card->picture = QImage();
        if (!card->previewFailed) {
            card->drawnFrame = -1;
            card->loading = true;
        }
        changed(*card);
    }
}

void folio::BrowseViewModel::setSample(const QString& sample)
{
    const QString value = validSample(sample);
    if (value != sample_) {
        sample_ = value;
        QSettings().setValue(keys::browseSample, sample_);
        emit controlsChanged();
        resample();
    }
}

void folio::BrowseViewModel::reroll()
{
    resample();
}

void folio::BrowseViewModel::resample()
{
    ++generation_;
    linkedCenter_.reset();
    for (const auto& card : cards_) {
        resetPreview(*card);
        changed(*card);
    }
    pump();
}

void folio::BrowseViewModel::resetPreview(BrowseCard& card)
{
    card.inspected = false;
    card.loading = true;
    card.previewFailed = false;
    card.detailsAvailable = false;
    card.page.reset();
    card.picture = QImage();
    card.excerpt.clear();
    card.problem.clear();
    card.shown.clear();
}

void folio::BrowseViewModel::retry(std::uint64_t id)
{
    if (BrowseCard* card = find(id); card && card->previewFailed) {
        resetPreview(*card);
        changed(*card);
        pump();
    }
}

void folio::BrowseViewModel::showDetails(std::uint64_t id)
{
    BrowseCard* card = find(id);
    if (!card || !card->detailsAvailable || !card->canChangeFile) {
        return;
    }
    const int generation = generation_;
    const QString path = card->path;
    const std::uint32_t page = card->page ? card->page->index : 0;
    card->detailsAvailable = false;
    changed(*card);
    previews_->submit([this, core = core_, id, generation, path, page](const DetachedQueue::Deliver& deliver) {
        std::vector<BrowseFact> facts;
        QString failure;
        if (auto book = core->openBook(utf8(path), true); !book) {
            failure = qt(book.error().message);
        } else {
            if (auto inspection = core->inspectBook(book->id, page, false); !inspection) {
                failure = qt(inspection.error().message);
            } else {
                for (const auto& fact : inspection->facts) {
                    facts.push_back({qt(fact.label), qt(fact.value)});
                }
            }
            (void)core->closeBook(book->id);
        }
        deliver([this, id, generation, path, failure, facts = std::move(facts)]() mutable {
            BrowseCard* card = find(id);
            if (!current(card, path, generation)) {
                return;
            }
            if (!failure.isEmpty()) {
                card->detailsAvailable = true;
                changed(*card);
                emit notice(NoticeKind::warning, QStringLiteral("Book details unavailable"), failure);
                return;
            }
            // The file's facts and its format stay; the book's facts are replaced.
            std::vector<BrowseFact> merged;
            for (const auto& fact : card->facts) {
                merged.push_back(fact);
                if (fact.label == QLatin1String("Format")) {
                    break;
                }
            }
            merged.insert(merged.end(), facts.begin(), facts.end());
            card->facts = std::move(merged);
            changed(*card);
        });
    });
}

// ---- Zoom and panning -----------------------------------------------------------------------

QString folio::BrowseViewModel::zoomFor(const BrowseCard& card) const
{
    return card.zoom.isEmpty() ? commonZoom() : card.zoom;
}

QString folio::BrowseViewModel::shownZoom() const
{
    if (!linked_) {
        if (const BrowseCard* card = find(active_)) {
            return zoomFor(*card);
        }
    }
    return commonZoom();
}

void folio::BrowseViewModel::setZoom(const QString& zoom)
{
    const QString value = validZoom(zoom);
    if (!linked_) {
        BrowseCard* active = find(active_);
        if (!active || !active->page) {
            active = nullptr;
            for (const auto& card : cards_) {
                if (card->page && visible_.contains(card->id)) {
                    active = card.get();
                    break;
                }
            }
        }
        if (active) {
            active_ = active->id;
            active->zoom = value;
            redraw(*active);
            emit controlsChanged();
            return;
        }
    }
    setCommonZoom(value);
}

void folio::BrowseViewModel::setCommonZoom(const QString& zoom)
{
    zoom_ = zoom;
    QSettings().setValue(keys::browseZoom, zoom_);
    emit controlsChanged();
    redrawAll();
}

void folio::BrowseViewModel::setLinked(bool on)
{
    if (on == linked_) {
        return;
    }
    linked_ = on;
    if (linked_) {
        const BrowseCard* active = find(active_);
        if (active) {
            linkedCenter_ = active->center;
        }
        setCommonZoom(active ? zoomFor(*active) : commonZoom());
    } else {
        for (const auto& card : cards_) {
            card->center = linkedCenter_.value_or(card->center);
            card->zoom.clear();
        }
        emit controlsChanged();
    }
}

void folio::BrowseViewModel::activate(std::uint64_t id)
{
    if (const BrowseCard* card = find(id); card && card->page && active_ != id) {
        active_ = id;
        if (!linked_) {
            emit controlsChanged();
        }
    }
}

void folio::BrowseViewModel::stepZoom(std::uint64_t id, int steps)
{
    const BrowseCard* card = find(id);
    if (!card || !card->page || steps == 0) {
        return;
    }
    activate(id);
    const int step = std::max(0, static_cast<int>(zoomSteps.indexOf(linked_ ? commonZoom() : zoomFor(*card))));
    setZoom(zoomSteps[std::clamp(step + (steps > 0 ? 1 : -1), 0, static_cast<int>(zoomSteps.size()) - 1)]);
}

void folio::BrowseViewModel::pan(std::uint64_t id, QPointF distance)
{
    BrowseCard* card = find(id);
    if (!card || !card->page) {
        return;
    }
    const QPointF center = linked_ ? linkedCenter_.value_or(QPointF(0.5, 0.5)) : card->center;
    const QSizeF extent = pixelExtent(*card->page, linked_ ? commonZoom() : zoomFor(*card), scale_);
    const QPointF moved(std::clamp(center.x() - distance.x() * scale_ / extent.width(), 0.0, 1.0),
        std::clamp(center.y() - distance.y() * scale_ / extent.height(), 0.0, 1.0));
    if (moved == center) {
        return;
    }
    if (linked_) {
        linkedCenter_ = moved;
        redrawAll();
    } else {
        card->center = moved;
        redraw(*card);
    }
}

void folio::BrowseViewModel::redraw(BrowseCard& card)
{
    ++card.frame;
    pump();
}

void folio::BrowseViewModel::redrawAll()
{
    for (const auto& card : cards_) {
        ++card->frame;
    }
    pump();
}

// ---- Card actions ---------------------------------------------------------------------------

void folio::BrowseViewModel::toggleBest(std::uint64_t id)
{
    if (const BrowseCard* card = find(id)) {
        bestPath_ = samePath(card->path, bestPath_) ? QString() : card->path;
        updateBest();
    }
}

void folio::BrowseViewModel::updateBest()
{
    for (const auto& card : cards_) {
        const bool best = samePath(card->path, bestPath_);
        if (card->best != best) {
            card->best = best;
            changed(*card);
        }
    }
}

void folio::BrowseViewModel::hide(std::uint64_t id)
{
    BrowseCard* card = find(id);
    if (!card) {
        return;
    }
    hidden_.insert(FolderIndex::pathKey(card->path));
    if (samePath(bestPath_, card->path)) {
        bestPath_.clear();
    }
    replaceCard(*card, {});
    if (hasFolderScope() && multipleCopies_) {
        search();
    }
}

void folio::BrowseViewModel::replaceCard(BrowseCard& card, const QString& destination)
{
    if (!destination.isEmpty() && !findPath(destination)) {
        // The file's bytes and name are the same: the preview and its place stay.
        card.path = QDir::toNativeSeparators(destination);
        for (auto& fact : card.facts) {
            if (fact.label == QLatin1String("Folder")) {
                fact.value = QDir::toNativeSeparators(QFileInfo(destination).absolutePath());
            }
        }
        changed(card);
        return;
    }
    if (active_ == card.id) {
        active_ = 0;
        emit controlsChanged();
    }
    const int index = indexOf(card.id);
    visible_.remove(card.id);
    cards_.erase(cards_.begin() + index);
    emit cardRemoved(index);
    matchCount_.reset();
    showStatus();
    if (cards_.empty()) {
        setStatus(QStringLiteral("No books to compare"));
    }
    pump();
}

void folio::BrowseViewModel::moveFile(std::uint64_t id, const QString& folder)
{
    const BrowseCard* card = find(id);
    if (!card || changingFile() || folder.isEmpty()) {
        return;
    }
    const QString destination = QDir::toNativeSeparators(QDir(folder).filePath(card->name));
    if (samePath(card->path, destination)) {
        emit notice(NoticeKind::info, QStringLiteral("Already in this folder"), card->path);
        return;
    }
    changeFile(id, destination, false);
}

void folio::BrowseViewModel::recycleFile(std::uint64_t id)
{
    if (find(id) && !changingFile()) {
        changeFile(id, {}, true);
    }
}

void folio::BrowseViewModel::changeFile(std::uint64_t id, const QString& destination, bool recycle)
{
    BrowseCard* card = find(id);
    const QString source = card->path;
    fileActionPath_ = source;
    card->canChangeFile = false;
    changed(*card);
    emit noticeHidden();
    // On the preview queue, so no preview has the book open while it moves.
    previews_->submit([this, source, destination, recycle](const DetachedQueue::Deliver& deliver) {
        const auto result = recycle ? services::recycleFile(source) : services::moveFile(source, destination);
        const QString error = result ? QString() : result.error();
        deliver([this, source, destination, recycle, error] { finishFileChange(source, destination, recycle, error); });
    });
}

void folio::BrowseViewModel::finishFileChange(
    const QString& source, const QString& destination, bool recycle, const QString& error)
{
    fileActionPath_.clear();
    if (error.isEmpty()) {
        emit fileChanged(source, destination);
        if (samePath(bestPath_, source)) {
            bestPath_ = destination;
        }
        if (!destination.isEmpty()) {
            hidden_.remove(FolderIndex::pathKey(destination));
        }
        if (BrowseCard* card = findPath(source)) {
            card->canChangeFile = true;
            bool inScope = !destination.isEmpty();
            if (inScope && hasFolderScope()) {
                const QStringList scope = watched_ ? *watched_ : QStringList{folder_};
                inScope = std::ranges::any_of(
                    scope, [&](const QString& folder) { return FolderIndex::inScope(folder, destination, recursive_); });
            }
            replaceCard(*card, inScope ? destination : QString());
        }
        updateBest();
        emit notice(NoticeKind::success, recycle ? QStringLiteral("Sent to Recycle Bin") : QStringLiteral("File moved"),
            destination.isEmpty() ? source : destination);
        if (hasFolderScope()) {
            scanFolder(source, destination);
        }
    } else {
        emit notice(NoticeKind::error,
            recycle ? QStringLiteral("File could not be sent to the Recycle Bin") : QStringLiteral("File could not be moved"),
            error);
    }
    for (const auto& card : cards_) {
        if (samePath(card->path, source) && !card->canChangeFile) {
            card->canChangeFile = true;
            changed(*card);
        }
    }
    pump();
}

// ---- Folder search --------------------------------------------------------------------------

void folio::BrowseViewModel::setRecursive(bool on)
{
    if (on == recursive_) {
        return;
    }
    recursive_ = on;
    emit controlsChanged();
    if (hasFolderScope()) {
        replaceBooks({}, {});
        if (watched_) {
            watchFolders();
        }
        scanFolder();
    }
}

void folio::BrowseViewModel::refresh()
{
    resample();
    if (watched_) {
        watchFolders();
    }
    scanFolder();
}

void folio::BrowseViewModel::setFileType(int index)
{
    if (index >= 0 && index < fileTypes_.size()) {
        fileType_ = index;
    }
}

void folio::BrowseViewModel::setCatalogOption(int index)
{
    if (index >= 0 && index < catalogOptions_.size() && index != catalogOption_) {
        catalogOption_ = index;
        if (index_) {
            search();
        }
    }
}

void folio::BrowseViewModel::updateCatalogOptions(const QStringList& editions)
{
    const QString previous = catalogOptions_.value(catalogOption_);
    catalogOptions_ = QStringList{allBooks, allDndBooks} + editions;
    catalogOption_ = editions.isEmpty() ? 0 : std::max(0, static_cast<int>(catalogOptions_.indexOf(previous)));
}

folio::FolderFilter folio::BrowseViewModel::filter() const
{
    FolderFilter result;
    result.extension = fileType_ > 0 ? fileTypes_.value(fileType_) : QString();
    result.anyWords = words_;
    result.specific = specific_;
    if (catalogOption_ == 1) {
        result.edition = QString();
    } else if (catalogOption_ > 1) {
        result.edition = catalogOptions_.value(catalogOption_);
    }
    return result;
}

QString folio::BrowseViewModel::scopeLabel() const
{
    return recursive_ ? QStringLiteral("Folder and subfolders") : QStringLiteral("Selected folder only");
}

QString folio::BrowseViewModel::unreadableNote() const
{
    const int unreadable = index_ ? index_->unreadableFolders() : 0;
    if (unreadable == 0) {
        return {};
    }
    return unreadable == 1 ? QStringLiteral(" · 1 folder could not be read")
                           : QStringLiteral(" · %1 folders could not be read").arg(QLocale().toString(unreadable));
}

void folio::BrowseViewModel::cancelFolderWork()
{
    scanStop_.request_stop();
    searchStop_.request_stop();
    scanId_ = 0;
    searchId_ = 0;
    index_.reset();
    if (folders_) {
        folders_->cancel();
    }
}

void folio::BrowseViewModel::scanFolder(const QString& changedSource, const QString& destination)
{
    if (!hasFolderScope()) {
        return;
    }
    const auto previous = index_;
    const QString previousType = fileType_ > 0 ? fileTypes_.value(fileType_) : QString();
    cancelFolderWork();
    searchDuringScan_ = false;
    scanStop_ = std::stop_source();
    const std::uint64_t job = nextJob_++;
    scanId_ = job;
    const bool changed = !changedSource.isEmpty() && previous;
    if (!changed) {
        setStatus(recursive_ ? QStringLiteral("Scanning folder and subfolders…") : QStringLiteral("Scanning folder…"));
    }
    emit controlsChanged();
    folders_->submit([this, job, stop = scanStop_.get_token(), folder = folder_, watched = watched_,
                         recursive = recursive_, previous, changedSource, destination, changed,
                         previousType](const DetachedQueue::Deliver& deliver) {
        const QSet<QString> readable = readableExtensions();
        std::shared_ptr<FolderIndex> index;
        QString failure;
        if (watched) {
            index = std::make_shared<FolderIndex>(FolderIndex::scanAll(*watched, recursive, readable, stop));
        } else if (changed) {
            const QString suffix = QLatin1Char('.') + QFileInfo(destination).suffix().toLower();
            const bool keep = !destination.isEmpty() && readable.contains(suffix)
                && FolderIndex::inScope(folder, destination, recursive);
            index = std::make_shared<FolderIndex>(previous->withFileChange(changedSource, keep ? destination : QString()));
        } else if (auto scanned = FolderIndex::scan(folder, recursive, readable, stop)) {
            index = std::make_shared<FolderIndex>(std::move(*scanned));
        } else {
            failure = scanned.error();
        }
        if (index && !changed) {
            index->matchCatalog(stop);
        }
        if (stop.stop_requested()) {
            return;
        }
        deliver([this, job, index, failure, changedSource, previousType] {
            if (scanId_ != job) {
                return;
            }
            scanId_ = 0;
            if (!index) {
                resetCopyNavigation();
                replaceBooks({}, QStringLiteral("The folder could not be searched."));
                emit controlsChanged();
                return;
            }
            applyScan(index, changedSource, previousType);
        });
    });
}

void folio::BrowseViewModel::applyScan(
    std::shared_ptr<FolderIndex> index, const QString& changedSource, const QString& previousType)
{
    index_ = std::move(index);
    updateCatalogOptions(index_->catalogEditions());
    fileTypes_ = QStringList{allFileTypes} + index_->extensions();
    const int selected = previousType.isEmpty() ? 0 : static_cast<int>(fileTypes_.indexOf(previousType));
    fileType_ = std::max(0, selected);
    emit controlsChanged();
    if (selected < 0 && (changedSource.isEmpty() || multipleCopies_)) {
        resetCopyNavigation();
        replaceBooks({}, QStringLiteral("No %1 files found. Choose another file type%2").arg(previousType, unreadableNote()));
    } else if (searchDuringScan_ || multipleCopies_ || ((changedSource.isEmpty() || watched_) && searched_)) {
        if (selected >= 0) {
            search();
        } else {
            showStatus();
        }
    } else if (!changedSource.isEmpty()) {
        for (const auto& card : cards_) {
            card->catalogLabel = catalogLabel(card->path);
            changed(*card);
        }
        if (!cards_.empty()) {
            showStatus();
        }
    } else {
        const QLocale locale;
        const QString count = index_->count() == 1 ? QStringLiteral("1 readable book")
                                                   : QStringLiteral("%1 readable books").arg(locale.toString(index_->count()));
        setStatus(QStringLiteral("%1 · %2%3").arg(count, scopeLabel(), unreadableNote()));
    }
}

void folio::BrowseViewModel::search()
{
    if (!hasFolderScope()) {
        return;
    }
    searched_ = true;
    if (!index_) {
        if (!scanning()) {
            scanFolder();
        } else {
            searchDuringScan_ = true;
            setStatus(QStringLiteral("Scanning folders… Search will run when ready."));
        }
        return;
    }
    searchStop_.request_stop();
    searchStop_ = std::stop_source();
    const std::uint64_t job = nextJob_++;
    searchId_ = job;
    setStatus(multipleCopies_ ? QStringLiteral("Finding likely copies…") : QStringLiteral("Searching filenames…"));
    folders_->submit([this, job, stop = searchStop_.get_token(), index = index_, filter = filter(), hidden = hidden_,
                         copies = multipleCopies_](const DetachedQueue::Deliver& deliver) {
        if (copies) {
            auto groups = index->findCopyGroups(filter, hidden, stop);
            if (!stop.stop_requested()) {
                deliver([this, job, groups = std::move(groups)]() mutable {
                    if (searchId_ == job) {
                        searchId_ = 0;
                        applyCopyGroups(std::move(groups));
                    }
                });
            }
            return;
        }
        auto matches = index->find(filter, maxBooks, hidden, stop);
        if (!stop.stop_requested()) {
            deliver([this, job, matches = std::move(matches)] {
                if (searchId_ == job) {
                    searchId_ = 0;
                    const QString description =
                        matches.count == 0 ? QStringLiteral("No matching books") : scopeLabel();
                    replaceBooks(matches.paths, description + unreadableNote(), matches.count, true);
                }
            });
        }
    });
}

void folio::BrowseViewModel::setMultipleCopies(bool on)
{
    if (on == multipleCopies_) {
        return;
    }
    multipleCopies_ = on;
    resetCopyNavigation();
    emit controlsChanged();
    if (hasFolderScope()) {
        search();
    }
}

void folio::BrowseViewModel::resetCopyNavigation()
{
    copyGroups_.clear();
    copyGroup_ = -1;
}

QStringList folio::BrowseViewModel::copyGroupLabels() const
{
    QStringList labels;
    for (std::size_t i = 0; i < copyGroups_.size(); ++i) {
        labels << QStringLiteral("%1. %2 (%3)").arg(i + 1).arg(copyGroups_[i].title).arg(copyGroups_[i].paths.size());
    }
    return labels;
}

void folio::BrowseViewModel::applyCopyGroups(std::vector<CopyGroup> groups)
{
    const QString oldKey = copyGroup_ >= 0 && copyGroup_ < static_cast<int>(copyGroups_.size())
        ? copyGroups_[static_cast<std::size_t>(copyGroup_)].key
        : QString();
    const int oldIndex = copyGroup_;
    if (groups.empty()) {
        resetCopyNavigation();
        emit controlsChanged();
        replaceBooks({}, QStringLiteral("No likely copies match the current filters.") + unreadableNote());
        return;
    }
    copyGroups_ = std::move(groups);
    int match = -1;
    for (std::size_t i = 0; i < copyGroups_.size(); ++i) {
        if (copyGroups_[i].key.compare(oldKey, Qt::CaseInsensitive) == 0) {
            match = static_cast<int>(i);
        }
    }
    copyGroup_ = match >= 0 ? match : std::clamp(oldIndex, 0, static_cast<int>(copyGroups_.size()) - 1);
    emit controlsChanged();
    showCopyGroup(copyGroup_);
}

void folio::BrowseViewModel::selectCopyGroup(int index)
{
    if (index >= 0 && index < static_cast<int>(copyGroups_.size()) && index != copyGroup_) {
        copyGroup_ = index;
        emit controlsChanged();
        showCopyGroup(index);
    }
}

void folio::BrowseViewModel::stepCopyGroup(int step)
{
    selectCopyGroup(copyGroup_ + step);
}

void folio::BrowseViewModel::showCopyGroup(int index)
{
    const CopyGroup& group = copyGroups_[static_cast<std::size_t>(index)];
    const QLocale locale;
    const bool replaced = replaceBooks(group.paths,
        QStringLiteral("Group %1 of %2").arg(locale.toString(index + 1), locale.toString(static_cast<int>(copyGroups_.size()))),
        static_cast<int>(group.paths.size()), true);
    if (replaced && !cards_.empty()) {
        emit scrollToStart();
    }
}
