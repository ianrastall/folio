#include <folio/book_view_model.hpp>
#include <folio/page_layout.hpp>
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

folio::BookViewModel::BookViewModel(std::shared_ptr<const core::Core> core, QString path, QObject* parent)
    : QObject(parent)
    , core_(std::move(core))
    , path_(std::move(path))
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
    info_ = std::move(info);
    state_ = State::Open;
    emit stateChanged();
}

void folio::BookViewModel::close()
{
    if (state_ == State::Closed) {
        return;
    }
    const bool wasOpen = state_ == State::Open;
    state_ = State::Closed;
    saveTimer_.stop();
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
        if (placeKnown_ && pageCount() > 0) {
            position = core::Position{static_cast<std::uint32_t>(topPage_), fraction_,
                (lastVisiblePage_ + 1.0) / pageCount(), zoom_};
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
    placeKnown_ = true;
    saveTimer_.start();
    if (changed) {
        emit placeChanged();
    }
}

void folio::BookViewModel::savePosition()
{
    if (state_ != State::Open || !placeKnown_ || pageCount() == 0) {
        return;
    }
    const core::Position position{static_cast<std::uint32_t>(topPage_), fraction_,
        (lastVisiblePage_ + 1.0) / pageCount(), zoom_};
    misc().submit([core = core_, id = info_->id, position](std::stop_token) { (void)core->savePosition(id, position); });
}

QString folio::BookViewModel::location() const
{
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
    if (searchQuery_.isEmpty() || state_ != State::Open || !isPaged()) {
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
    search_->submit([this, core = core_, id = info_->id, count = pageCount(), query = utf8(searchQuery_),
                        options = core::SearchOptions{matchCase, wholeWord}, generation](std::stop_token stop) {
        using Clock = std::chrono::steady_clock;
        std::vector<SearchResultsModel::Hit> batch;
        auto sent = Clock::now();
        const auto send = [&](int searched, bool done) {
            post(this, [this, hits = std::exchange(batch, {}), searched, done, generation]() mutable {
                if (generation != searchGeneration_) {
                    return;
                }
                searchedPages_ = searched;
                const bool first = searchResults_.hits().empty() && !hits.empty();
                searchResults_.append(std::move(hits));
                if (done) {
                    searching_ = false;
                }
                if (first) {
                    currentHit_ = 0;
                    emit currentHitChanged();
                }
                emit searchChanged();
            });
            sent = Clock::now();
        };
        for (int page = 0; page < count; ++page) {
            if (stop.stop_requested()) {
                return;
            }
            if (auto found = core->searchPage(id, static_cast<std::uint32_t>(page), query, options)) {
                for (auto& hit : *found) {
                    batch.push_back({page, std::move(hit.rects), qt(hit.context)});
                }
            }
            if (Clock::now() - sent > std::chrono::milliseconds(150)) {
                send(page + 1, false);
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
        return QStringLiteral("Searching page %1 of %2 · %3 found").arg(searchedPages_ + 1).arg(pageCount()).arg(found);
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
