#include <folio/item_models.hpp>
#include <folio/ocr_reader.hpp>
#include <folio/workers.hpp>

#include <algorithm>

folio::OcrReader::OcrReader(std::shared_ptr<const core::Core> core, std::uint64_t id, int pageCount, QObject* parent)
    : QObject(parent)
    , core_(std::move(core))
    , id_(id)
    , pageCount_(pageCount)
    , queue_(std::make_unique<DetachedQueue>(this))
{
    settle_.setSingleShot(true);
    settle_.setInterval(settleMs);
    connect(&settle_, &QTimer::timeout, this, &OcrReader::run);
}

folio::OcrReader::~OcrReader() = default;

void folio::OcrReader::setAutomatic(bool on)
{
    automatic_ = on;
    if (on) {
        near(near_);
    }
}

void folio::OcrReader::close()
{
    closed_ = true;
    readingAll_ = false;
    settle_.stop();
    queue_->cancel();
}

void folio::OcrReader::near(int page)
{
    near_ = std::clamp(page, 0, std::max(0, pageCount_ - 1));
    if (stopped_ || closed_) {
        return;
    }
    settle_.start();
}

void folio::OcrReader::setReadingAll(bool on)
{
    readingAll_ = on && !stopped_ && !closed_;
    emit changed();
    if (readingAll_) {
        run();
    }
}

QString folio::OcrReader::status() const
{
    if (!reading_) {
        return {};
    }
    return readingAll_ ? QStringLiteral("Reading text: %1 of %2 pages").arg(done()).arg(pageCount_)
                       : QStringLiteral("Reading text on page %1…").arg(*reading_ + 1);
}

std::optional<int> folio::OcrReader::nextPage()
{
    if (pageCount_ == 0) {
        return std::nullopt;
    }
    const auto open = [&](int page) { return page >= 0 && page < pageCount_ && !done_.contains(page); };
    if (automatic_) {
        // The page being read, the next two, then the one before.
        for (const int page : {near_, near_ + 1, near_ + 2, near_ - 1}) {
            if (open(page)) {
                return page;
            }
        }
    }
    if (readingAll_) {
        for (int i = 0; i < pageCount_; ++i) {
            if (const int page = (near_ + i) % pageCount_; open(page)) {
                return page;
            }
        }
        readingAll_ = false;
    }
    return std::nullopt;
}

void folio::OcrReader::run()
{
    if (reading_ || stopped_ || closed_) {
        return;
    }
    const std::optional<int> page = nextPage();
    if (!page) {
        emit changed();
        return;
    }
    reading_ = page;
    emit changed();
    queue_->submit([this, core = core_, id = id_, page = *page](const DetachedQueue::Deliver& deliver) {
        auto result = core->ocrPage(id, static_cast<std::uint32_t>(page));
        deliver([this, page, result = std::move(result)]() mutable { finished(page, std::move(result)); });
    });
}

void folio::OcrReader::finished(int page, core::Result<core::OcrOutcome> result)
{
    reading_.reset();
    done_.insert(page);
    if (closed_) {
        return;
    }
    if (!result && result.error().kind == core::ErrorKind::Engine) {
        stopped_ = true;
        readingAll_ = false;
        emit changed();
        emit unavailable(qt(result.error().message));
        return;
    }
    // One page that cannot be read does not stop the others.
    if (result && !result->ownText && result->words > 0) {
        emit pageRead(page);
    }
    run();
}
