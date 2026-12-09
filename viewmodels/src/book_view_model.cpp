#include <folio/book_view_model.hpp>
#include <folio/ocr_reader.hpp>
#include <folio/page_layout.hpp>
#include <folio/reading_settings.hpp>
#include <folio/reflowable_reader.hpp>
#include <folio/workers.hpp>

#include <QFileInfo>

#include <chrono>

namespace {

QString titleFor(folio::core::ErrorKind kind)
{
    using folio::core::ErrorKind;
    switch (kind) {
    case ErrorKind::NotFound:
        return QStringLiteral("Book not found");
    case ErrorKind::Unsupported:
        return QStringLiteral("Format not supported");
    case ErrorKind::Damaged:
        return QStringLiteral("Book is damaged");
    case ErrorKind::Password:
        return QStringLiteral("Book is password-protected");
    case ErrorKind::Drm:
        return QStringLiteral("Book is protected by DRM");
    case ErrorKind::Engine:
        return QStringLiteral("Book could not be read");
    default:
        return QStringLiteral("Book could not be opened");
    }
}

}

folio::BookViewModel::BookViewModel(
    std::shared_ptr<const core::Core> core, QString path, ReadingSettings* reading, QObject* parent)
    : QObject(parent)
    , core_(std::move(core))
    , path_(std::move(path))
    , reading_(reading)
{
    saveTimer_.setSingleShot(true);
    saveTimer_.setInterval(1500);
    connect(&saveTimer_, &QTimer::timeout, this, &BookViewModel::savePosition);
}

folio::BookViewModel::~BookViewModel()
{
    close();
    // Workers join here, before the members they use are destroyed.
    select_.reset();
    search_.reset();
    render_.reset();
    misc_.reset();
}

folio::TaskQueue& folio::BookViewModel::misc()
{
    if (!misc_) {
        // Saving the place and closing the book finish even when the tab is destroyed.
        misc_ = std::make_unique<TaskQueue>(true);
    }
    return *misc_;
}

void folio::BookViewModel::open()
{
    misc().submit([this, core = core_, path = utf8(path_)](std::stop_token) {
        auto result = core->openBook(path);
        post(this, [this, result = std::move(result)]() mutable {
            if (state_ == State::Closed) {
                if (result) {
                    misc().submit([core = core_, id = result->id](std::stop_token) { (void)core->closeBook(id); });
                }
                return;
            }
            if (!result) {
                problem_ = {titleFor(result.error().kind), qt(result.error().message), result.error().kind,
                    result.error().drm};
                state_ = State::Failed;
                emit stateChanged();
                return;
            }
            opened(std::move(*result));
        });
    });
}

void folio::BookViewModel::opened(core::BookInfo info)
{
    pageSizes_.clear();
    for (const auto& page : info.pages) {
        pageSizes_.emplace_back(page.width, page.height);
    }
    contents_.setEntries(info.toc);
    zoom_ = info.position ? PageLayout::sanitizedZoom(info.position->zoom) : PageLayout::fitWidth;
    twoPages_ = info.twoPages;
    rightToLeft_ = info.rightToLeft;
    if (info.position) {
        topPage_ = static_cast<int>(info.position->index);
        currentPage_ = topPage_;
        lastVisiblePage_ = topPage_;
        fraction_ = info.position->fraction;
    }
    path_ = qt(info.path);
    if (info.layout == core::Layout::Reflowable) {
        zoom_ = 0;
        // Each section is named after the last entry of the contents at or before it.
        sectionLabels_.assign(info.spine.size(), QString());
        for (const auto& entry : info.toc) {
            if (entry.targetIndex && *entry.targetIndex < sectionLabels_.size()
                && sectionLabels_[*entry.targetIndex].isEmpty()) {
                sectionLabels_[*entry.targetIndex] = qt(entry.title).simplified();
            }
        }
        QString last;
        for (std::size_t i = 0; i < sectionLabels_.size(); ++i) {
            if (sectionLabels_[i].isEmpty()) {
                sectionLabels_[i] = last.isEmpty() ? QStringLiteral("Section %1").arg(i + 1) : last;
            } else {
                last = sectionLabels_[i];
            }
        }
        reflowable_ = new ReflowableReader(core_, info.id, info.spine, this);
        if (info.position) {
            reflowable_->setStart(static_cast<int>(info.position->index), info.position->fraction);
            progress_ = info.position->progress;
        }
        connect(reflowable_, &ReflowableReader::shown, this, &BookViewModel::reflowableShown);
        if (reading_) {
            connect(reading_, &ReadingSettings::changed, this, &BookViewModel::applyReadingStyle);
        }
        applyReadingStyle();
    }
    if (info.layout == core::Layout::Paged && info.ocrAvailable && !pageSizes_.empty()) {
        ocr_ = new OcrReader(core_, info.id, static_cast<int>(pageSizes_.size()), this);
        ocr_->setAutomatic(!reading_ || reading_->readScannedText());
        if (reading_) {
            connect(reading_, &ReadingSettings::changed, ocr_, [this] {
                if (reading_->readScannedText() != ocr_->automatic()) {
                    ocr_->setAutomatic(reading_->readScannedText());
                }
            });
        }
        ocr_->near(currentPage_);
    }
    info_ = std::move(info);
    state_ = State::Open;
    emit stateChanged();
}

void folio::BookViewModel::applyReadingStyle()
{
    if (!reflowable_) {
        return;
    }
    ReadingStyle style;
    if (reading_) {
        style.textSize = reading_->textSize();
        style.font = reading_->font();
        style.twoPages = reading_->twoPages();
    }
    style.text = readingText_;
    style.link = readingLink_;
    reflowable_->setReadingStyle(style);
}

void folio::BookViewModel::setReadingColors(const QColor& text, const QColor& link)
{
    readingText_ = text;
    readingLink_ = link;
    applyReadingStyle();
}

QString folio::BookViewModel::sectionLabel(int index) const
{
    return index >= 0 && index < static_cast<int>(sectionLabels_.size()) ? sectionLabels_[static_cast<std::size_t>(index)]
                                                                         : QString();
}

void folio::BookViewModel::reflowableShown()
{
    const bool changed = reflowable_->index() != currentPage_ || !placeKnown_;
    topPage_ = reflowable_->index();
    currentPage_ = topPage_;
    lastVisiblePage_ = topPage_;
    fraction_ = reflowable_->fraction();
    progress_ = reflowable_->progress();
    placeKnown_ = true;
    saveTimer_.start();
    (void)changed;
    emit placeChanged();
}

folio::core::Position folio::BookViewModel::position() const
{
    return {static_cast<std::uint32_t>(topPage_), fraction_, progress_, zoom_};
}

void folio::BookViewModel::close()
{
    if (state_ == State::Closed) {
        return;
    }
    const bool wasOpen = state_ == State::Open;
    state_ = State::Closed;
    saveTimer_.stop();
    if (ocr_) {
        ocr_->close();
    }
    if (search_) {
        search_->cancel();
    }
    if (select_) {
        select_->cancel();
    }
    if (render_) {
        render_->cancel();
    }
    wanted_.clear();
    if (wasOpen && info_) {
        std::optional<core::Position> position;
        if (placeKnown_) {
            position = this->position();
        }
        misc().submit([core = core_, id = info_->id, position](std::stop_token) {
            if (position) {
                (void)core->savePosition(id, *position);
            }
            (void)core->closeBook(id);
        });
    }
}

QString folio::BookViewModel::title() const
{
    if (info_ && !info_->title.empty()) {
        return qt(info_->title);
    }
    return QFileInfo(path_).completeBaseName();
}

QString folio::BookViewModel::formatName() const
{
    return info_ ? qt(info_->formatName) : QString();
}

std::optional<folio::core::Position> folio::BookViewModel::initialPosition() const
{
    return info_ ? info_->position : std::nullopt;
}

void folio::BookViewModel::setZoom(double zoom)
{
    if (zoom != zoom_) {
        zoom_ = zoom;
        emit layoutChanged();
        if (placeKnown_) {
            saveTimer_.start();
        }
    }
}

void folio::BookViewModel::setTwoPages(bool on)
{
    if (on == twoPages_ || state_ != State::Open) {
        return;
    }
    twoPages_ = on;
    emit layoutChanged();
    misc().submit([core = core_, id = info_->id, two = twoPages_, rtl = rightToLeft_](std::stop_token) {
        (void)core->savePageLayout(id, two, rtl);
    });
}

void folio::BookViewModel::setRightToLeft(bool on)
{
    if (on == rightToLeft_ || state_ != State::Open) {
        return;
    }
    rightToLeft_ = on;
    emit layoutChanged();
    misc().submit([core = core_, id = info_->id, two = twoPages_, rtl = rightToLeft_](std::stop_token) {
        (void)core->savePageLayout(id, two, rtl);
    });
}

void folio::BookViewModel::setPlace(int topPage, double fraction, int currentPage, int lastVisiblePage,
    double effectiveScale)
{
    const bool changed =
        currentPage != currentPage_ || lastVisiblePage != lastVisiblePage_ || effectiveScale != effectiveScale_;
    topPage_ = topPage;
    currentPage_ = currentPage;
    lastVisiblePage_ = lastVisiblePage;
    fraction_ = fraction;
    effectiveScale_ = effectiveScale;
    progress_ = pageCount() > 0 ? (lastVisiblePage + 1.0) / pageCount() : 0;
    placeKnown_ = true;
    saveTimer_.start();
    if (ocr_) {
        ocr_->near(currentPage);
    }
    if (changed) {
        emit placeChanged();
    }
}

void folio::BookViewModel::savePosition()
{
    if (state_ != State::Open || !placeKnown_) {
        return;
    }
    misc().submit([core = core_, id = info_->id, position = position()](std::stop_token) {
        (void)core->savePosition(id, position);
    });
}

QString folio::BookViewModel::location() const
{
    if (reflowable_) {
        return reflowable_->location();
    }
    if (pageCount() == 0) {
        return {};
    }
    if (lastVisiblePage_ > currentPage_) {
        return QStringLiteral("Pages %1–%2 of %3").arg(currentPage_ + 1).arg(lastVisiblePage_ + 1).arg(pageCount());
    }
    return QStringLiteral("Page %1 of %2").arg(currentPage_ + 1).arg(pageCount());
}

void folio::BookViewModel::setWantedPages(std::vector<RenderRequest> wanted)
{
    wanted_ = std::move(wanted);
    if (rendering_) {
        // The page being drawn at this size is coming already.
        std::erase_if(wanted_, [&](const RenderRequest& r) {
            return r.page == inFlight_.page && r.width == inFlight_.width && r.height == inFlight_.height;
        });
    }
    pump();
}

void folio::BookViewModel::pump()
{
    if (rendering_ || wanted_.empty() || state_ != State::Open || !isPaged()) {
        return;
    }
    const RenderRequest job = wanted_.front();
    wanted_.erase(wanted_.begin());
    if (job.width <= 0 || job.height <= 0 || job.page < 0 || job.page >= pageCount()) {
        pump();
        return;
    }
    if (!render_) {
        render_ = std::make_unique<TaskQueue>();
    }
    rendering_ = true;
    inFlight_ = job;
    render_->submit([this, core = core_, id = info_->id, job](std::stop_token stop) {
        if (stop.stop_requested()) {
            return;
        }
        QImage image(job.width, job.height, QImage::Format_ARGB32_Premultiplied);
        auto result = image.isNull() ? core::Result<void>(std::unexpected(core::Error{core::ErrorKind::Internal,
                                           "There is not enough memory to draw the page."}))
                                     : core->renderPage(id, static_cast<std::uint32_t>(job.page),
                                           static_cast<std::uint32_t>(job.width),
                                           static_cast<std::uint32_t>(job.height), image.bits(),
                                           static_cast<std::size_t>(image.bytesPerLine()));
        QString failure = result ? QString() : qt(result.error().message);
        post(this, [this, job, image = result ? std::move(image) : QImage(), failure] {
            rendering_ = false;
            if (state_ != State::Open) {
                return;
            }
            if (failure.isEmpty()) {
                emit pageRendered(job.page, image);
            } else {
                emit pageFailed(job.page, failure);
            }
            pump();
        });
    });
}

void folio::BookViewModel::startSearch(const QString& query, bool matchCase, bool wholeWord)
{
    cancelSearch();
    searchResults_.clear();
    currentHit_ = -1;
    searchQuery_ = query.trimmed();
    searchedPages_ = 0;
    if (reflowable_) {
        reflowable_->setSearch(searchQuery_, matchCase, wholeWord);
    }
    if (searchQuery_.isEmpty() || state_ != State::Open) {
        emit searchChanged();
        emit currentHitChanged();
        return;
    }
    if (!search_) {
        search_ = std::make_unique<LatestJob>();
    }
    searching_ = true;
    const std::uint64_t generation = ++searchGeneration_;
    emit searchChanged();
    emit currentHitChanged();
    const bool paged = isPaged();
    const int count = paged ? pageCount() : static_cast<int>(info_->spine.size());
    // The first match at or after the reader's place is shown first, as in Jupiter Folio.
    const int from = currentPage_;
    search_->submit([this, core = core_, id = info_->id, count, paged, from, labels = sectionLabels_,
                        query = utf8(searchQuery_), options = core::SearchOptions{matchCase, wholeWord},
                        generation](std::stop_token stop) {
        using Clock = std::chrono::steady_clock;
        constexpr std::size_t limit = 5000;
        std::vector<SearchResultsModel::Hit> batch;
        std::size_t total = 0;
        auto sent = Clock::now();
        const auto send = [&](int searched, bool done) {
            post(this, [this, hits = std::exchange(batch, {}), searched, done, from, generation]() mutable {
                if (generation != searchGeneration_) {
                    return;
                }
                searchedPages_ = searched;
                const int before = static_cast<int>(searchResults_.hits().size());
                searchResults_.append(std::move(hits));
                if (done) {
                    searching_ = false;
                }
                if (currentHit_ < 0) {
                    const auto& all = searchResults_.hits();
                    for (int i = before; i < static_cast<int>(all.size()); ++i) {
                        if (all[static_cast<std::size_t>(i)].page >= from) {
                            currentHit_ = i;
                            break;
                        }
                    }
                    if (currentHit_ < 0 && done && !all.empty()) {
                        currentHit_ = 0;
                    }
                    if (currentHit_ >= 0) {
                        emit currentHitChanged();
                    }
                }
                emit searchChanged();
            });
            sent = Clock::now();
        };
        for (int unit = 0; unit < count && total < limit; ++unit) {
            if (stop.stop_requested()) {
                return;
            }
            if (paged) {
                if (auto found = core->searchPage(id, static_cast<std::uint32_t>(unit), query, options)) {
                    for (auto& hit : *found) {
                        batch.push_back({unit, std::move(hit.rects), qt(hit.context), -1, {}});
                        ++total;
                    }
                }
            } else if (auto found = core->searchText(id, static_cast<std::uint32_t>(unit), query, options)) {
                for (auto& hit : *found) {
                    batch.push_back({unit, {}, qt(hit.context), static_cast<int>(hit.ordinal),
                        labels[static_cast<std::size_t>(unit)]});
                    ++total;
                }
            }
            if (Clock::now() - sent > std::chrono::milliseconds(150)) {
                send(unit + 1, false);
            }
        }
        if (!stop.stop_requested()) {
            send(count, true);
        }
    });
}

void folio::BookViewModel::cancelSearch()
{
    ++searchGeneration_;
    if (search_) {
        search_->cancel();
    }
    if (searching_) {
        searching_ = false;
        emit searchChanged();
    }
}

QString folio::BookViewModel::searchStatus() const
{
    const int found = static_cast<int>(searchResults_.hits().size());
    if (searching_) {
        return isPaged() ? QStringLiteral("Searching page %1 of %2 \u00b7 %3 found")
                               .arg(searchedPages_ + 1)
                               .arg(pageCount())
                               .arg(found)
                         : QStringLiteral("Searching section %1 of %2 \u00b7 %3 found")
                               .arg(searchedPages_ + 1)
                               .arg(info_ ? static_cast<int>(info_->spine.size()) : 0)
                               .arg(found);
    }
    if (searchQuery_.isEmpty()) {
        return {};
    }
    if (info_ && !info_->searchable && found == 0) {
        return QStringLiteral("This book has no text to search.");
    }
    if (found == 0) {
        return QStringLiteral("No matches");
    }
    if (found >= 5000) {
        return QStringLiteral("Showing the first 5,000 matches");
    }
    return found == 1 ? QStringLiteral("1 match") : QStringLiteral("%1 matches").arg(found);
}

void folio::BookViewModel::setCurrentHit(int index)
{
    if (index < 0 || index >= static_cast<int>(searchResults_.hits().size()) || index == currentHit_) {
        if (index == currentHit_) {
            emit currentHitChanged();
        }
        return;
    }
    currentHit_ = index;
    emit currentHitChanged();
}

void folio::BookViewModel::stepHit(int direction)
{
    const int count = static_cast<int>(searchResults_.hits().size());
    if (count == 0) {
        return;
    }
    setCurrentHit(((currentHit_ < 0 ? (direction > 0 ? -1 : 0) : currentHit_) + direction + count) % count);
}

void folio::BookViewModel::select(int page, QPointF from, QPointF to, bool byWord)
{
    if (state_ != State::Open || !isPaged()) {
        return;
    }
    if (!select_) {
        select_ = std::make_unique<LatestJob>();
    }
    select_->submit([this, core = core_, id = info_->id, page, from, to, byWord](std::stop_token stop) {
        auto result = core->selectText(id, static_cast<std::uint32_t>(page), static_cast<float>(from.x()),
            static_cast<float>(from.y()), static_cast<float>(to.x()), static_cast<float>(to.y()), byWord);
        if (stop.stop_requested() || !result) {
            return;
        }
        post(this, [this, page, selection = std::move(*result)]() mutable {
            if (state_ != State::Open) {
                return;
            }
            selectionPage_ = page;
            selection_ = std::move(selection);
            emit selectionChanged();
        });
    });
}

void folio::BookViewModel::clearSelection()
{
    if (select_) {
        select_->cancel();
    }
    if (selectionPage_ < 0 && selection_.text.empty()) {
        return;
    }
    selectionPage_ = -1;
    selection_ = {};
    emit selectionChanged();
}
