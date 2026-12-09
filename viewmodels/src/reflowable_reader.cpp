#include <folio/item_models.hpp>
#include <folio/reflowable_reader.hpp>
#include <folio/workers.hpp>

#include <QUrl>

#include <algorithm>
#include <cmath>
#include <list>
#include <map>
#include <mutex>

// What the worker keeps between requests: laid-out documents and drawn screens. Only the worker's
// thread touches it.
struct folio::ReflowableReader::Engine {
    std::shared_ptr<const core::Core> core;
    std::uint64_t id = 0;
    std::vector<core::SpineItem> spine;

    struct Cached {
        int index;
        std::unique_ptr<ChapterLayout> layout;
        QString query;
        bool matchCase = false;
        bool wholeWord = false;
    };
    std::list<Cached> layouts; // most recent first, at most three
    std::map<std::pair<int, int>, QImage> screens;
    double ratio = 0;

    std::optional<std::string> read(const std::string& path) const
    {
        auto resource = core->readResource(id, path);
        if (!resource) {
            return std::nullopt;
        }
        return std::string(reinterpret_cast<const char*>(resource->data.data()), resource->data.size());
    }

    // The layout of document `index` for this style and view, made if need be.
    ChapterLayout* layout(int index, const ReadingStyle& style, const ScreenGeometry& geometry, QString& problem)
    {
        if (!layouts.empty()
            && (layouts.front().layout->style() != style || !(layouts.front().layout->geometry() == geometry))) {
            layouts.clear();
            screens.clear();
        }
        const auto found = std::ranges::find(layouts, index, &Cached::index);
        if (found != layouts.end()) {
            layouts.splice(layouts.begin(), layouts, found);
            return layouts.front().layout.get();
        }
        const auto& item = spine[static_cast<std::size_t>(index)];
        auto markup = read(item.path);
        if (!markup) {
            problem = QStringLiteral("Section %1 of the book could not be read.").arg(index + 1);
            markup = std::string("<html><body></body></html>");
        }
        auto made = std::make_unique<ChapterLayout>(item.path, std::move(*markup),
            [this](const std::string& path) { return read(path); }, style, geometry);
        layouts.push_front({index, std::move(made), {}, false, false});
        while (layouts.size() > 3) {
            const int dropped = layouts.back().index;
            std::erase_if(screens, [&](const auto& entry) { return entry.first.first == dropped; });
            layouts.pop_back();
        }
        return layouts.front().layout.get();
    }

    void search(int index, const QString& query, bool matchCase, bool wholeWord)
    {
        auto found = std::ranges::find(layouts, index, &Cached::index);
        if (found != layouts.end()
            && (found->query != query || found->matchCase != matchCase || found->wholeWord != wholeWord)) {
            found->layout->setSearch(query, matchCase, wholeWord);
            found->query = query;
            found->matchCase = matchCase;
            found->wholeWord = wholeWord;
        }
    }

    const QImage& screen(int index, int number, const ChapterLayout& layout, double devicePixelRatio)
    {
        if (devicePixelRatio != ratio) {
            screens.clear();
            ratio = devicePixelRatio;
        }
        auto& image = screens[{index, number}];
        if (image.isNull()) {
            image = layout.render(number, devicePixelRatio);
        }
        return image;
    }
};

struct folio::ReflowableReader::Result {
    std::uint64_t generation = 0;
    int index = 0;
    int screen = 0;
    int screenCount = 1;
    bool keepPlace = false;
    QImage image;
    std::vector<TextRun> runs;
    std::vector<ScreenMatch> matches;
    std::vector<Link> links;
    QString problem;
};

folio::ReflowableReader::ReflowableReader(std::shared_ptr<const core::Core> core, std::uint64_t id,
    std::vector<core::SpineItem> spine, QObject* parent)
    : QObject(parent)
    , core_(std::move(core))
    , id_(id)
    , spine_(std::move(spine))
    , engine_(std::make_shared<Engine>())
    , worker_(std::make_unique<LatestJob>())
{
    double sum = 0;
    for (const auto& item : spine_) {
        before_.push_back(sum);
        sum += std::max<double>(1, static_cast<double>(item.size));
    }
    total_ = std::max(1.0, sum);
    engine_->core = core_;
    engine_->id = id_;
    engine_->spine = spine_;
}

folio::ReflowableReader::~ReflowableReader()
{
    worker_.reset();
}

void folio::ReflowableReader::setStart(int index, double fraction)
{
    index_ = std::clamp(index, 0, std::max(0, sectionCount() - 1));
    startFraction_ = std::clamp(fraction, 0.0, 1.0);
}

void folio::ReflowableReader::setView(QSizeF size, double devicePixelRatio)
{
    if (size.width() < 1 || size.height() < 1) {
        return;
    }
    const bool first = view_.isEmpty();
    if (size == view_ && devicePixelRatio == ratio_) {
        return;
    }
    view_ = size;
    ratio_ = devicePixelRatio;
    geometry_ = ScreenGeometry::compute(view_, style_);
    request(index_, Target::atFraction(first || !shown_ ? startFraction_ : place_), true);
}

void folio::ReflowableReader::setReadingStyle(const ReadingStyle& style)
{
    if (style == style_) {
        return;
    }
    style_ = style;
    if (view_.isEmpty()) {
        return;
    }
    geometry_ = ScreenGeometry::compute(view_, style_);
    request(index_, Target::atFraction(shown_ ? place_ : startFraction_), true);
}

double folio::ReflowableReader::fraction() const
{
    return shown_ ? place_ : startFraction_;
}

double folio::ReflowableReader::progress() const
{
    if (spine_.empty()) {
        return 0;
    }
    const double size = std::max<double>(1, static_cast<double>(spine_[static_cast<std::size_t>(index_)].size));
    return std::clamp((before_[static_cast<std::size_t>(index_)] + size * (screen_ + 1) / std::max(1, screenCount_))
            / total_,
        0.0, 1.0);
}

QString folio::ReflowableReader::location() const
{
    if (!shown_) {
        return {};
    }
    return QStringLiteral("Page %1 of %2 · Section %3 of %4")
        .arg(screen_ + 1)
        .arg(screenCount_)
        .arg(index_ + 1)
        .arg(sectionCount());
}

void folio::ReflowableReader::goTo(int index, Target target)
{
    if (index < 0 || index >= sectionCount()) {
        return;
    }
    if (view_.isEmpty()) {
        // Not laid out yet: remember where to start.
        index_ = index;
        startFraction_ = target.kind == Target::Kind::Fraction ? target.fraction : 0;
        return;
    }
    request(index, std::move(target));
}

bool folio::ReflowableReader::goToPath(const std::string& path, const std::string& fragment)
{
    for (int i = 0; i < sectionCount(); ++i) {
        if (spine_[static_cast<std::size_t>(i)].path == path) {
            goTo(i, fragment.empty() ? Target::atFraction(0) : Target::atAnchor(fragment));
            return true;
        }
    }
    return false;
}

void folio::ReflowableReader::nextScreen()
{
    if (!shown_) {
        return;
    }
    if (screen_ + 1 < screenCount_) {
        request(index_, Target::atScreen(screen_ + 1));
    } else if (index_ + 1 < sectionCount()) {
        request(index_ + 1, Target::atFraction(0));
    }
}

void folio::ReflowableReader::previousScreen()
{
    if (!shown_) {
        return;
    }
    if (screen_ > 0) {
        request(index_, Target::atScreen(screen_ - 1));
    } else if (index_ > 0) {
        request(index_ - 1, Target::atEnd());
    }
}

void folio::ReflowableReader::nextSection()
{
    if (index_ + 1 < sectionCount()) {
        goTo(index_ + 1, Target::atFraction(0));
    }
}

void folio::ReflowableReader::previousSection()
{
    // To the start of this section, or from its start to the previous one.
    goTo(screen_ > 0 || index_ == 0 ? index_ : index_ - 1, Target::atFraction(0));
}

void folio::ReflowableReader::goToStart()
{
    goTo(0, Target::atFraction(0));
}

void folio::ReflowableReader::goToEnd()
{
    goTo(sectionCount() - 1, Target::atEnd());
}

void folio::ReflowableReader::followLink(int link)
{
    if (link < 0 || link >= static_cast<int>(links_.size())) {
        return;
    }
    const Link& target = links_[static_cast<std::size_t>(link)];
    if (target.external) {
        const QUrl url(qt(target.target));
        const QString scheme = url.scheme().toLower();
        if (scheme == QLatin1String("http") || scheme == QLatin1String("https") || scheme == QLatin1String("mailto")) {
            emit externalLink(url.toString());
        }
        return;
    }
    if (!goToPath(target.target, target.fragment)) {
        emit problem(QStringLiteral("The link leads to a part of the book that is not in its reading order."));
    }
}

void folio::ReflowableReader::setSearch(const QString& query, bool matchCase, bool wholeWord)
{
    query_ = query;
    matchCase_ = matchCase;
    wholeWord_ = wholeWord;
    currentMatchIndex_ = -1;
    currentMatchOrdinal_ = -1;
    if (shown_) {
        request(index_, Target::atScreen(screen_), true);
    }
}

void folio::ReflowableReader::setCurrentMatch(int index, int ordinal)
{
    currentMatchIndex_ = index;
    currentMatchOrdinal_ = ordinal;
    goTo(index, Target::atMatch(ordinal));
}

int folio::ReflowableReader::currentMatchOrdinal() const
{
    return currentMatchIndex_ == index_ ? currentMatchOrdinal_ : -1;
}

void folio::ReflowableReader::request(int index, Target target, bool keepPlace)
{
    if (view_.isEmpty() || spine_.empty()) {
        return;
    }
    index = std::clamp(index, 0, sectionCount() - 1);
    const std::uint64_t generation = ++generation_;
    worker_->submit([this, engine = engine_, index, target = std::move(target), style = style_, geometry = geometry_,
                        ratio = ratio_, query = query_, matchCase = matchCase_, wholeWord = wholeWord_,
                        generation, keepPlace](std::stop_token stop) {
        Result result;
        result.generation = generation;
        result.index = index;
        result.keepPlace = keepPlace;
        ChapterLayout* layout = engine->layout(index, style, geometry, result.problem);
        engine->search(index, query, matchCase, wholeWord);
        const int count = layout->screenCount();
        int screen = 0;
        switch (target.kind) {
        case Target::Kind::Fraction:
            screen = static_cast<int>(std::floor(target.fraction * count + 1e-6));
            break;
        case Target::Kind::Screen:
            screen = target.screen;
            break;
        case Target::Kind::Anchor:
            screen = layout->screenOfAnchor(target.anchor).value_or(0);
            break;
        case Target::Kind::End:
            screen = count - 1;
            break;
        case Target::Kind::Match:
            screen = layout->screenOfMatch(target.ordinal).value_or(0);
            break;
        }
        screen = std::clamp(screen, 0, count - 1);
        result.screen = screen;
        result.screenCount = count;
        result.image = engine->screen(index, screen, *layout, ratio);
        result.runs = layout->runs(screen);
        result.matches = layout->matches(screen);
        result.links = layout->links();
        post(this, [this, result = std::move(result)]() mutable { received(std::move(result)); });
        // The next screen, drawn ahead so turning the page is immediate.
        if (!stop.stop_requested() && screen + 1 < count) {
            (void)engine->screen(index, screen + 1, *layout, ratio);
        }
    });
}

void folio::ReflowableReader::received(Result result)
{
    if (result.generation != generation_) {
        return;
    }
    const bool first = !shown_;
    shown_ = true;
    index_ = result.index;
    screen_ = result.screen;
    screenCount_ = result.screenCount;
    if (!result.keepPlace) {
        place_ = static_cast<double>(screen_) / std::max(1, screenCount_);
    } else if (first) {
        place_ = startFraction_;
    }
    image_ = std::move(result.image);
    runs_ = std::move(result.runs);
    matches_ = std::move(result.matches);
    links_ = std::move(result.links);
    emit shown();
    if (!result.problem.isEmpty()) {
        emit problem(result.problem);
    }
}
