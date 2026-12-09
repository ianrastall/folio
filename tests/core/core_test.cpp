// The Rust core seen from C++ through core.h and core.hpp, as the view models use it.
// FOLIO_FIXTURES names the folder `folio-cli fixtures` wrote; FOLIO_TEST_PDFIUM names pdfium.dll.

#include <folio/core.hpp>

#include <catch2/catch_test_macros.hpp>

#include <algorithm>
#include <cstddef>
#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <iterator>
#include <string>
#include <utility>
#include <vector>

namespace {

std::string environment(const char* name)
{
    char* value = nullptr;
    std::size_t size = 0;
    REQUIRE(_dupenv_s(&value, &size, name) == 0);
    REQUIRE(value != nullptr);
    std::string result(value);
    std::free(value);
    return result;
}

std::filesystem::path fixture(const char* name)
{
    return std::filesystem::path(environment("FOLIO_FIXTURES")) / name;
}

std::string pdfium()
{
    return environment("FOLIO_TEST_PDFIUM");
}

std::string utf8(const std::filesystem::path& path)
{
    const auto text = path.u8string();
    return {text.begin(), text.end()};
}

struct DataFolder {
    std::filesystem::path path;

    explicit DataFolder(const char* name)
        : path(std::filesystem::temp_directory_path() / name)
    {
        std::filesystem::remove_all(path);
        std::filesystem::create_directories(path);
    }

    ~DataFolder() { std::filesystem::remove_all(path); }
};

}

// The C structs must match their #[repr(C)] twins in core/bridge; bridge tests assert the same numbers.
static_assert(sizeof(fc_str) == 16);
static_assert(offsetof(fc_toc_entry, target_index) == 24 && sizeof(fc_toc_entry) == 48);
static_assert(offsetof(fc_book_info, pages) == 112 && offsetof(fc_book_info, position) == 168);
static_assert(offsetof(fc_book_info, ocr_available) == 203 && sizeof(fc_book_info) == 208);
static_assert(offsetof(fc_recent_book, progress) == 80 && sizeof(fc_recent_book) == 104);
static_assert(sizeof(fc_page_hit) == 32 && sizeof(fc_selection) == 32);
static_assert(sizeof(fc_text_hit) == 24 && sizeof(fc_text_hits) == 16);
static_assert(offsetof(fc_ocr_outcome, words) == 4 && sizeof(fc_ocr_outcome) == 16);
static_assert(offsetof(fc_inspection, native_width) == 16 && offsetof(fc_inspection, center_y) == 32 && sizeof(fc_inspection) == 40);
static_assert(sizeof(fc_sample) == 24 && offsetof(fc_catalog_match, title) == 8 && sizeof(fc_catalog_match) == 56);

TEST_CASE("the core reports the project version")
{
    CHECK(folio::core::version() == FOLIO_PROJECT_VERSION);
}

TEST_CASE("the format list names every format with its extensions")
{
    const auto formats = folio::core::formats();
    REQUIRE(formats);
    CHECK(formats->size() >= 16);
    const auto pdf = std::ranges::find(*formats, std::string("pdf"), &folio::core::Format::key);
    REQUIRE(pdf != formats->end());
    CHECK(pdf->name == "PDF");
    CHECK(pdf->layout == folio::core::Layout::Paged);
    CHECK(pdf->extensions == std::vector<std::string>{"pdf"});
}

TEST_CASE("an EPUB opens, serves its files and keeps its place")
{
    const DataFolder data("folio-core-test-epub");
    auto core = folio::core::Core::create(utf8(data.path), pdfium(), "");
    REQUIRE(core);
    const std::string path = utf8(fixture("sample.epub"));

    auto book = core->openBook(path);
    REQUIRE(book);
    CHECK(book->formatName == "EPUB");
    CHECK(book->layout == folio::core::Layout::Reflowable);
    CHECK_FALSE(book->spine.empty());
    CHECK_FALSE(book->toc.empty());
    CHECK_FALSE(book->position);

    const auto chapter = core->readResource(book->id, book->spine.front().path);
    REQUIRE(chapter);
    CHECK(chapter->mediaType.find("html") != std::string::npos);
    CHECK_FALSE(chapter->data.empty());

    std::size_t found = 0;
    for (std::uint32_t index = 0; index < book->spine.size(); ++index) {
        const auto hits = core->searchText(book->id, index, "chapter one");
        REQUIRE(hits);
        for (std::size_t i = 0; i < hits->size(); ++i) {
            CHECK((*hits)[i].ordinal == i);
            CHECK_FALSE((*hits)[i].context.empty());
        }
        found += hits->size();
    }
    CHECK(found >= 1);
    CHECK_FALSE(core->searchText(book->id, 999, "chapter"));

    REQUIRE(core->savePosition(book->id, {1, 0.25, 0.5, 0}));
    REQUIRE(core->closeBook(book->id));

    const auto recent = core->recent(10);
    REQUIRE(recent);
    REQUIRE(recent->books.size() == 1);
    CHECK(recent->books.front().path == path);
    CHECK(recent->books.front().progress == 0.5);

    const auto again = core->openBook(path);
    REQUIRE(again);
    REQUIRE(again->position);
    CHECK(again->position->index == 1);
    CHECK(core->clearRecent());
}

TEST_CASE("failures carry their kind, message and DRM scheme")
{
    const DataFolder data("folio-core-test-errors");
    auto core = folio::core::Core::create(utf8(data.path), pdfium(), "");
    REQUIRE(core);

    const auto missing = core->openBook(utf8(data.path / "missing.pdf"));
    REQUIRE_FALSE(missing);
    CHECK(missing.error().kind == folio::core::ErrorKind::NotFound);
    CHECK_FALSE(missing.error().message.empty());

    const auto locked = core->openBook(utf8(fixture("drm.epub")));
    REQUIRE_FALSE(locked);
    CHECK(locked.error().kind == folio::core::ErrorKind::Drm);
    CHECK(locked.error().drm == folio::core::Drm::Adobe);

    CHECK_FALSE(folio::core::Core::create("", pdfium(), ""));
}

TEST_CASE("a PDF page renders into a padded image and its text is found")
{
    const DataFolder data("folio-core-test-pdf");
    auto core = folio::core::Core::create(utf8(data.path), pdfium(), "");
    REQUIRE(core);
    const auto book = core->openBook(utf8(fixture("sample.pdf")), true);
    REQUIRE(book);
    REQUIRE(book->layout == folio::core::Layout::Paged);
    REQUIRE(book->pages.size() == 3);
    CHECK(book->searchable);

    constexpr std::uint32_t width = 200;
    constexpr std::uint32_t height = 260;
    constexpr std::size_t stride = 1024;
    std::vector<std::uint8_t> pixels(stride * height, 0x5a);
    REQUIRE(core->renderPage(book->id, 0, width, height, pixels.data(), stride));
    bool opaque = true;
    bool paddingKept = true;
    for (std::size_t y = 0; y < height; ++y) {
        for (std::size_t x = 0; x < width; ++x) {
            opaque = opaque && pixels[y * stride + x * 4 + 3] == 0xff;
        }
        for (std::size_t x = width * 4; x < stride; ++x) {
            paddingKept = paddingKept && pixels[y * stride + x] == 0x5a;
        }
    }
    CHECK(opaque);
    CHECK(paddingKept);

    const auto hits = core->searchPage(book->id, 0, "page");
    REQUIRE(hits);
    REQUIRE_FALSE(hits->empty());
    CHECK_FALSE(hits->front().rects.empty());
    CHECK_FALSE(core->renderPage(book->id, 99, width, height, pixels.data(), stride));
}

TEST_CASE("a page with text of its own is not read by OCR")
{
    const DataFolder data("folio-core-test-ocr");
    auto core = folio::core::Core::create(utf8(data.path), pdfium(), "");
    REQUIRE(core);
    const auto book = core->openBook(utf8(fixture("sample.pdf")), true);
    REQUIRE(book);
    const auto outcome = core->ocrPage(book->id, 0);
    REQUIRE(outcome);
    CHECK(outcome->ownText);
    CHECK_FALSE(core->ocrPage(book->id, 99));
}

TEST_CASE("books export as Markdown, plain text and Word")
{
    const DataFolder data("folio-core-test-export");
    auto core = folio::core::Core::create(utf8(data.path), pdfium(), "");
    REQUIRE(core);
    for (const char* name : {"sample.epub", "sample.pdf"}) {
        const auto book = core->openBook(utf8(fixture(name)), true);
        REQUIRE(book);
        for (const auto& [format, extension] : {std::pair{folio::core::ExportFormat::Markdown, ".md"},
                 std::pair{folio::core::ExportFormat::Text, ".txt"}, std::pair{folio::core::ExportFormat::Word, ".docx"}}) {
            const auto path = data.path / (std::string(name) + extension);
            INFO(path.string());
            REQUIRE(core->exportBook(book->id, format, utf8(path)));
            CHECK(std::filesystem::file_size(path) > 100);
        }
    }
    const auto book = core->openBook(utf8(fixture("sample.epub")), true);
    REQUIRE(book);
    const auto text = data.path / "sample.txt";
    REQUIRE(core->exportBook(book->id, folio::core::ExportFormat::Text, utf8(text)));
    std::ifstream file(text, std::ios::binary);
    REQUIRE(file);
    const std::string content{std::istreambuf_iterator<char>(file), std::istreambuf_iterator<char>()};
    CHECK(content.find("Chapter One") != std::string::npos);
    CHECK_FALSE(core->exportBook(book->id, folio::core::ExportFormat::Text, utf8(data.path / "missing" / "x.txt")));
}

TEST_CASE("Browse inspects, draws part of a page and samples text")
{
    const DataFolder data("folio-core-test-browse");
    auto core = folio::core::Core::create(utf8(data.path), pdfium(), "");
    REQUIRE(core);
    const auto pdf = core->openBook(utf8(fixture("sample.pdf")), true);
    REQUIRE(pdf);
    const auto inspection = core->inspectBook(pdf->id, 0, true);
    REQUIRE(inspection);
    CHECK_FALSE(inspection->facts.empty());
    REQUIRE(inspection->center);
    CHECK(inspection->center->first > 0);
    CHECK(inspection->center->first < 1);
    const auto full = core->inspectBook(pdf->id, 0, false);
    REQUIRE(full);
    CHECK(full->facts.size() >= inspection->facts.size());

    std::vector<std::uint8_t> pixels(100 * 4 * 50, 0);
    REQUIRE(core->renderRegion(pdf->id, 0, 0.25f, 0.25f, 0.75f, 0.5f, 100, 50, pixels.data(), 400));
    CHECK(pixels[3] == 255); // opaque
    CHECK_FALSE(core->renderRegion(pdf->id, 0, 0.5f, 0.25f, 0.25f, 0.5f, 100, 50, pixels.data(), 400));
    CHECK_FALSE(core->renderRegion(pdf->id, 99, 0, 0, 1, 1, 100, 50, pixels.data(), 400));

    const auto epub = core->openBook(utf8(fixture("sample.epub")), true);
    REQUIRE(epub);
    const auto sample = core->sampleText(epub->id, 0);
    REQUIRE(sample);
    CHECK_FALSE(sample->text.empty());
    CHECK_FALSE(core->sampleText(pdf->id, 0));
    CHECK(core->inspectBook(epub->id, 0, true));
}

TEST_CASE("the D&D catalog is matched by file name")
{
    const auto match = folio::core::matchCatalog("D&D 5e - Monster Manual 2024.pdf");
    REQUIRE(match);
    CHECK(match->title == "Monster Manual");
    CHECK(match->edition == "5e (2024)");
    CHECK_FALSE(match->bookType.empty());
    CHECK_FALSE(folio::core::matchCatalog("Monster Manual.pdf"));
    CHECK_FALSE(folio::core::matchCatalog("notes.txt"));
}
