#pragma once

// C++ access to the Rust core through core.h: owning types, std::expected errors, and pixels
// written straight into the caller's image. Qt-free; the view models convert at their boundary.

#include <folio/core.h>

#include <cstddef>
#include <cstdint>
#include <expected>
#include <memory>
#include <optional>
#include <span>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace folio::core {

enum class ErrorKind : std::int32_t {
    InvalidArgument = FC_INVALID_ARGUMENT,
    NotFound = FC_NOT_FOUND,
    Io = FC_IO,
    Unsupported = FC_UNSUPPORTED,
    Damaged = FC_DAMAGED,
    Password = FC_PASSWORD,
    Engine = FC_ENGINE,
    Internal = FC_INTERNAL,
    Drm = FC_DRM,
};

enum class Drm : std::int32_t {
    None = FC_DRM_NONE,
    Adobe = FC_DRM_ADOBE,
    ReadiumLcp = FC_DRM_READIUM_LCP,
    Apple = FC_DRM_APPLE,
    Kindle = FC_DRM_KINDLE,
    Other = FC_DRM_OTHER,
};

enum class Layout : std::int32_t { Reflowable = FC_LAYOUT_REFLOWABLE, Paged = FC_LAYOUT_PAGED };

struct Error {
    ErrorKind kind = ErrorKind::Internal;
    std::string message;
    Drm drm = Drm::None;
};

template <typename T>
using Result = std::expected<T, Error>;

namespace detail {

inline fc_str in(std::string_view text) noexcept
{
    return {text.data(), text.size()};
}

inline std::string out(fc_str text)
{
    return text.size ? std::string(text.data, text.size) : std::string();
}

inline std::string_view view(fc_str text) noexcept
{
    return text.size ? std::string_view(text.data, text.size) : std::string_view();
}

template <typename T>
std::span<const T> items(const T* data, std::size_t count) noexcept
{
    return count ? std::span<const T>(data, count) : std::span<const T>();
}

inline Error lastError(fc_status status)
{
    return {static_cast<ErrorKind>(status), out(fc_last_error()), static_cast<Drm>(fc_last_error_drm())};
}

inline Result<void> check(fc_status status)
{
    if (status == FC_OK) {
        return {};
    }
    return std::unexpected(lastError(status));
}

template <typename T, void (*Free)(T*)>
struct Deleter {
    void operator()(T* value) const noexcept { Free(value); }
};

template <typename T, void (*Free)(T*)>
using Owned = std::unique_ptr<T, Deleter<T, Free>>;

}

inline std::string_view version() noexcept
{
    return detail::view(fc_version());
}

struct Format {
    std::string key;
    std::string name;
    std::vector<std::string> extensions;
    Layout layout = Layout::Paged;
};

struct Position {
    std::uint32_t index = 0;
    double fraction = 0;
    double progress = 0;
    double zoom = 0;
};

struct PageSize {
    float width = 0;
    float height = 0;
};

struct SpineItem {
    std::string path;
    std::uint64_t size = 0;
};

struct TocEntry {
    std::string title;
    std::uint32_t depth = 0;
    std::optional<std::uint32_t> targetIndex;
    std::string targetAnchor;
};

struct BookInfo {
    std::uint64_t id = 0;
    std::string formatKey;
    std::string formatName;
    Layout layout = Layout::Paged;
    std::string path;
    std::string title;
    std::string authors;
    std::string language;
    std::vector<PageSize> pages;
    std::vector<SpineItem> spine;
    std::vector<TocEntry> toc;
    std::optional<Position> position;
    bool searchable = false;
    bool rightToLeft = false;
    bool twoPages = false;
    bool ocrAvailable = false;
};

struct Resource {
    std::string mediaType;
    std::vector<std::uint8_t> data;
};

struct RecentBook {
    std::string path;
    std::string title;
    std::string authors;
    std::string formatKey;
    std::string formatName;
    double progress = 0;
    std::int64_t lastOpened = 0;
    bool exists = false;
};

struct RecentList {
    std::vector<RecentBook> books;
    std::string problem;
};

struct Rect {
    float left = 0;
    float top = 0;
    float right = 0;
    float bottom = 0;
};

struct PageHit {
    std::vector<Rect> rects;
    std::string context;
};

struct TextHit {
    std::uint32_t ordinal = 0;
    std::string context;
};

struct OcrOutcome {
    bool ownText = false;
    std::uint32_t words = 0;
    std::uint32_t agreed = 0;
    std::uint32_t reread = 0;
};

struct Fact {
    std::string label;
    std::string value;
};

// Facts about a book and one of its pages, for Browse.
struct Inspection {
    std::vector<Fact> facts;
    // Source pixels of the whole page for a scan, or 0.
    float nativeWidth = 0;
    float nativeHeight = 0;
    // The centre of the page's text, as fractions of the page, if it has any.
    std::optional<std::pair<float, float>> center;
};

struct Sample {
    std::uint32_t index = 0;
    std::string text;
};

struct CatalogMatch {
    std::string_view title;
    std::string_view edition;
    std::string_view bookType;
};

// The book of the bundled D&D catalog that a file's name and folders identify.
inline std::optional<CatalogMatch> matchCatalog(std::string_view path)
{
    fc_catalog_match raw{};
    if (fc_match_catalog(fc_str{path.data(), path.size()}, &raw) != FC_OK || !raw.found) {
        return std::nullopt;
    }
    return CatalogMatch{
        std::string_view(raw.title.data, raw.title.size), std::string_view(raw.edition.data, raw.edition.size),
        std::string_view(raw.book_type.data, raw.book_type.size)};
}

enum class ExportFormat : std::uint32_t { Markdown = FC_EXPORT_MARKDOWN, Text = FC_EXPORT_TEXT, Word = FC_EXPORT_WORD };

struct Selection {
    std::string text;
    std::vector<Rect> rects;
};

struct SearchOptions {
    bool matchCase = false;
    bool wholeWord = false;
};

inline Result<std::vector<Format>> formats()
{
    fc_format_list* raw = nullptr;
    if (auto status = fc_formats(&raw); status != FC_OK) {
        return std::unexpected(detail::lastError(status));
    }
    const detail::Owned<fc_format_list, fc_format_list_free> list(raw);
    std::vector<Format> result;
    for (const auto& format : detail::items(list->formats, list->count)) {
        Format& item = result.emplace_back();
        item.key = detail::out(format.key);
        item.name = detail::out(format.name);
        for (const auto& extension : detail::items(format.extensions, format.extension_count)) {
            item.extensions.push_back(detail::out(extension));
        }
        item.layout = static_cast<Layout>(format.layout);
    }
    return result;
}

namespace detail {

inline std::vector<Rect> rects(const fc_rect* data, std::size_t count)
{
    std::vector<Rect> result;
    result.reserve(count);
    for (const auto& r : items(data, count)) {
        result.push_back({r.left, r.top, r.right, r.bottom});
    }
    return result;
}

inline BookInfo book(const fc_book_info& raw)
{
    BookInfo info;
    info.id = raw.id;
    info.formatKey = out(raw.format_key);
    info.formatName = out(raw.format_name);
    info.layout = static_cast<Layout>(raw.layout);
    info.path = out(raw.path);
    info.title = out(raw.title);
    info.authors = out(raw.authors);
    info.language = out(raw.language);
    for (const auto& page : items(raw.pages, raw.page_count)) {
        info.pages.push_back({page.width, page.height});
    }
    for (const auto& item : items(raw.spine, raw.spine_count)) {
        info.spine.push_back({out(item.path), item.size});
    }
    for (const auto& entry : items(raw.toc, raw.toc_count)) {
        TocEntry& toc = info.toc.emplace_back();
        toc.title = out(entry.title);
        toc.depth = entry.depth;
        if (entry.has_target) {
            toc.targetIndex = entry.target_index;
        }
        toc.targetAnchor = out(entry.target_anchor);
    }
    if (raw.has_position) {
        info.position = Position{raw.position.index, raw.position.fraction, raw.position.progress, raw.position.zoom};
    }
    info.searchable = raw.searchable != 0;
    info.rightToLeft = raw.right_to_left != 0;
    info.twoPages = raw.two_pages != 0;
    info.ocrAvailable = raw.ocr_available != 0;
    return info;
}

}

// One core per process: the library and the PDF engine are shared by every open book. Thread-safe;
// every call works on the calling thread, so call from workers, never the GUI thread.
class Core {
public:
    static Result<Core> create(std::string_view dataDir, std::string_view pdfiumPath, std::string_view tesseractDir)
    {
        fc_core* raw = nullptr;
        if (auto status = fc_core_create(detail::in(dataDir), detail::in(pdfiumPath), detail::in(tesseractDir), &raw);
            status != FC_OK) {
            return std::unexpected(detail::lastError(status));
        }
        return Core(raw);
    }

    [[nodiscard]] const fc_core* handle() const noexcept { return m_core.get(); }

    Result<BookInfo> openBook(std::string_view path, bool preview = false) const
    {
        fc_book_info* raw = nullptr;
        if (auto status = fc_open_book(handle(), detail::in(path), preview ? 1 : 0, &raw); status != FC_OK) {
            return std::unexpected(detail::lastError(status));
        }
        const detail::Owned<fc_book_info, fc_book_info_free> info(raw);
        return detail::book(*info);
    }

    Result<void> closeBook(std::uint64_t id) const { return detail::check(fc_close_book(handle(), id)); }

    // Draws a page into height rows of stride bytes (BGRA, premultiplied, opaque).
    Result<void> renderPage(std::uint64_t id, std::uint32_t page, std::uint32_t width, std::uint32_t height,
        std::uint8_t* pixels, std::size_t stride) const
    {
        return detail::check(fc_render_page(handle(), id, page, width, height, pixels, stride));
    }

    Result<Resource> readResource(std::uint64_t id, std::string_view path) const
    {
        fc_resource* raw = nullptr;
        if (auto status = fc_read_resource(handle(), id, detail::in(path), &raw); status != FC_OK) {
            return std::unexpected(detail::lastError(status));
        }
        const detail::Owned<fc_resource, fc_resource_free> resource(raw);
        const auto bytes = detail::items(resource->data, resource->size);
        return Resource{detail::out(resource->media_type), {bytes.begin(), bytes.end()}};
    }

    Result<void> savePosition(std::uint64_t id, const Position& position) const
    {
        const fc_position raw{position.index, position.fraction, position.progress, position.zoom};
        return detail::check(fc_save_position(handle(), id, &raw));
    }

    Result<void> savePageLayout(std::uint64_t id, bool twoPages, bool rightToLeft) const
    {
        return detail::check(fc_save_page_layout(handle(), id, twoPages ? 1 : 0, rightToLeft ? 1 : 0));
    }

    Result<OcrOutcome> ocrPage(std::uint64_t id, std::uint32_t page) const
    {
        fc_ocr_outcome raw{};
        if (auto status = fc_ocr_page(handle(), id, page, &raw); status != FC_OK) {
            return std::unexpected(detail::lastError(status));
        }
        return OcrOutcome{raw.own_text != 0, raw.words, raw.agreed, raw.reread};
    }

    Result<void> exportBook(std::uint64_t id, ExportFormat format, std::string_view path) const
    {
        return detail::check(fc_export_book(handle(), id, static_cast<std::uint32_t>(format), detail::in(path)));
    }

    Result<Inspection> inspectBook(std::uint64_t id, std::uint32_t page, bool sampleOnly) const
    {
        fc_inspection* raw = nullptr;
        if (auto status = fc_inspect_book(handle(), id, page, sampleOnly ? 1 : 0, &raw); status != FC_OK) {
            return std::unexpected(detail::lastError(status));
        }
        const detail::Owned<fc_inspection, fc_inspection_free> inspection(raw);
        Inspection result;
        for (const auto& fact : detail::items(inspection->facts, inspection->fact_count)) {
            result.facts.push_back({detail::out(fact.label), detail::out(fact.value)});
        }
        result.nativeWidth = inspection->native_width;
        result.nativeHeight = inspection->native_height;
        if (inspection->has_center) {
            result.center = std::pair{inspection->center_x, inspection->center_y};
        }
        return result;
    }

    // Draws the part of a page between the fractions left, top, right and bottom, as renderPage does.
    Result<void> renderRegion(std::uint64_t id, std::uint32_t page, float left, float top, float right, float bottom,
        std::uint32_t width, std::uint32_t height, std::uint8_t* pixels, std::size_t stride) const
    {
        return detail::check(
            fc_render_region(handle(), id, page, left, top, right, bottom, width, height, pixels, stride));
    }

    Result<Sample> sampleText(std::uint64_t id, std::uint32_t from) const
    {
        fc_sample* raw = nullptr;
        if (auto status = fc_sample_text(handle(), id, from, &raw); status != FC_OK) {
            return std::unexpected(detail::lastError(status));
        }
        const detail::Owned<fc_sample, fc_sample_free> sample(raw);
        return Sample{sample->index, detail::out(sample->text)};
    }

    Result<RecentList> recent(std::uint32_t limit) const
    {
        fc_recent_list* raw = nullptr;
        if (auto status = fc_recent(handle(), limit, &raw); status != FC_OK) {
            return std::unexpected(detail::lastError(status));
        }
        const detail::Owned<fc_recent_list, fc_recent_list_free> list(raw);
        RecentList result;
        result.problem = detail::out(list->problem);
        for (const auto& book : detail::items(list->books, list->count)) {
            result.books.push_back({detail::out(book.path), detail::out(book.title), detail::out(book.authors),
                detail::out(book.format_key), detail::out(book.format_name), book.progress, book.last_opened,
                book.exists != 0});
        }
        return result;
    }

    Result<void> clearRecent() const { return detail::check(fc_clear_recent(handle())); }

    Result<std::vector<PageHit>> searchPage(
        std::uint64_t id, std::uint32_t page, std::string_view query, SearchOptions options = {}) const
    {
        fc_page_hits* raw = nullptr;
        if (auto status = fc_search_page(handle(), id, page, detail::in(query), options.matchCase ? 1 : 0,
                options.wholeWord ? 1 : 0, &raw);
            status != FC_OK) {
            return std::unexpected(detail::lastError(status));
        }
        const detail::Owned<fc_page_hits, fc_page_hits_free> hits(raw);
        std::vector<PageHit> result;
        for (const auto& hit : detail::items(hits->hits, hits->count)) {
            result.push_back({detail::rects(hit.rects, hit.rect_count), detail::out(hit.context)});
        }
        return result;
    }

    Result<std::vector<TextHit>> searchText(
        std::uint64_t id, std::uint32_t index, std::string_view query, SearchOptions options = {}) const
    {
        fc_text_hits* raw = nullptr;
        if (auto status = fc_search_text(handle(), id, index, detail::in(query), options.matchCase ? 1 : 0,
                options.wholeWord ? 1 : 0, &raw);
            status != FC_OK) {
            return std::unexpected(detail::lastError(status));
        }
        const detail::Owned<fc_text_hits, fc_text_hits_free> hits(raw);
        std::vector<TextHit> result;
        for (const auto& hit : detail::items(hits->hits, hits->count)) {
            result.push_back({hit.ordinal, detail::out(hit.context)});
        }
        return result;
    }

    Result<Selection> selectText(std::uint64_t id, std::uint32_t page, float fromX, float fromY, float toX, float toY,
        bool byWord) const
    {
        fc_selection* raw = nullptr;
        if (auto status = fc_select_text(handle(), id, page, fromX, fromY, toX, toY, byWord ? 1 : 0, &raw);
            status != FC_OK) {
            return std::unexpected(detail::lastError(status));
        }
        const detail::Owned<fc_selection, fc_selection_free> selection(raw);
        return Selection{detail::out(selection->text), detail::rects(selection->rects, selection->rect_count)};
    }

private:
    explicit Core(fc_core* core) : m_core(core) {}

    detail::Owned<fc_core, fc_core_destroy> m_core;
};

}
