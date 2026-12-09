#include <folio/chapter_layout.hpp>
#include <folio/core.hpp>

#include <catch2/catch_test_macros.hpp>

#include <QDir>
#include <QPainter>
#include <QElapsedTimer>
#include <QTemporaryDir>

#include <cstdio>
#include <cstdlib>

namespace {

QString environment(const char* name)
{
    char* value = nullptr;
    std::size_t size = 0;
    if (_dupenv_s(&value, &size, name) != 0 || !value) {
        return {};
    }
    QString text = QString::fromLocal8Bit(value);
    std::free(value);
    return text;
}

QString fixtures()
{
    return environment("FOLIO_FIXTURES");
}

folio::ReadingStyle style()
{
    folio::ReadingStyle s;
    s.text = QColor(230, 230, 230);
    s.link = QColor(120, 170, 255);
    return s;
}

std::string paragraphs(int count)
{
    std::string body = "<html><head><title/><style>p { margin: 0 0 1em 0; }</style></head><body>";
    for (int i = 0; i < count; ++i) {
        body += "<p id=\"p" + std::to_string(i) + "\">Paragraph " + std::to_string(i)
            + " has enough words in it to wrap across a few lines of a narrow column of text.</p>";
    }
    return body + "</body></html>";
}

bool hasInk(const QImage& image)
{
    for (int y = 0; y < image.height(); y += 2) {
        const auto* line = reinterpret_cast<const QRgb*>(image.constScanLine(y));
        for (int x = 0; x < image.width(); x += 2) {
            if (qAlpha(line[x]) != 0) {
                return true;
            }
        }
    }
    return false;
}

}

TEST_CASE("paths in a book resolve like URLs")
{
    using folio::ChapterLayout;
    CHECK(ChapterLayout::resolvePath("OEBPS/text/ch1.xhtml", "../images/a%20b.png") == "OEBPS/images/a b.png");
    CHECK(ChapterLayout::resolvePath("OEBPS/text/ch1.xhtml", "ch2.xhtml#note") == "OEBPS/text/ch2.xhtml");
    CHECK(ChapterLayout::resolvePath("OEBPS/text/ch1.xhtml", "/style.css") == "style.css");
    CHECK(ChapterLayout::resolvePath("ch1.xhtml", "./img.png") == "img.png");
    CHECK(ChapterLayout::resolvePath("a/b.xhtml", "#top") == "a/b.xhtml");
}

TEST_CASE("markup an HTML parser would misread is repaired")
{
    using folio::ChapterLayout;
    CHECK(ChapterLayout::repairMarkup("<head><title/></head><p>x</p>") == "<head><title></title></head><p>x</p>");
    CHECK(ChapterLayout::repairMarkup("<div class=\"a/b\" /><br/>") == "<div class=\"a/b\" ></div><br/>");
    CHECK(ChapterLayout::repairMarkup("<!-- <a/> --><p>x</p>") == "<!-- <a/> --><p>x</p>");
    const std::string cover = ChapterLayout::repairMarkup(
        "<body><svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 10 10\"><image width=\"10\" height=\"10\" "
        "xlink:href=\"cover.jpg\"/></svg><p>after</p></body>");
    CHECK(cover == "<body><img class=\"folio-svg-image\" src=\"cover.jpg\" alt=\"\"/><p>after</p></body>");
}

TEST_CASE("columns follow Jupiter Folio's reader page")
{
    folio::ReadingStyle s = style();
    const auto wide = folio::ScreenGeometry::compute({1600, 900}, s);
    CHECK(wide.columns == 2);
    CHECK(wide.column <= 38 * 16);
    CHECK(wide.left + 2 * (wide.column + wide.gap) <= 1600);
    s.twoPages = false;
    const auto one = folio::ScreenGeometry::compute({1600, 900}, s);
    CHECK(one.columns == 1);
    CHECK(one.column == 38 * 16);
    s.twoPages = true;
    CHECK(folio::ScreenGeometry::compute({800, 900}, s).columns == 1);
}

TEST_CASE("a long document breaks into columns between lines")
{
    const auto geometry = folio::ScreenGeometry::compute({1400, 600}, style());
    folio::ChapterLayout layout("text/long.xhtml", paragraphs(120), [](const std::string&) { return std::nullopt; },
        style(), geometry);
    REQUIRE(layout.columnCount() > 4);
    CHECK(layout.screenCount() == (layout.columnCount() + geometry.columns - 1) / geometry.columns);

    // Every word on a screen sits wholly inside a column.
    for (int screen = 0; screen < layout.screenCount(); ++screen) {
        for (const auto& run : layout.runs(screen)) {
            CHECK(run.rect.top() >= geometry.padding - 0.5);
            CHECK(run.rect.bottom() <= geometry.padding + geometry.pageHeight() + 0.5);
        }
    }
    CHECK(layout.screenOfAnchor("p0") == 0);
    const auto last = layout.screenOfAnchor("p119");
    REQUIRE(last);
    CHECK(*last == layout.screenCount() - 1);
    CHECK_FALSE(layout.screenOfAnchor("missing"));

    layout.setSearch(QStringLiteral("PARAGRAPH 11"), false, false);
    // 11 and 110 to 119.
    CHECK(layout.matchCount() == 11);
    layout.setSearch(QStringLiteral("paragraph 11"), false, true);
    CHECK(layout.matchCount() == 1);
    const auto screen = layout.screenOfMatch(0);
    REQUIRE(screen);
    const auto shown = layout.matches(*screen);
    REQUIRE(shown.size() == 1);
    CHECK(shown.front().rects.size() == 1);

    const QImage image = layout.render(0, 1.5);
    CHECK(image.size() == QSize(2100, 900));
    CHECK(hasInk(image));
}

TEST_CASE("the EPUB fixture lays out and searches as the core does")
{
    const QString dir = fixtures();
    if (dir.isEmpty()) {
        SKIP("FOLIO_FIXTURES is not set");
    }
    const QTemporaryDir data;
    auto core = folio::core::Core::create(data.path().toStdString(), "", "");
    REQUIRE(core);
    const auto book = core->openBook(QDir(dir).filePath(QStringLiteral("sample.epub")).toStdString());
    REQUIRE(book);
    const auto read = [&](const std::string& path) -> std::optional<std::string> {
        auto resource = core->readResource(book->id, path);
        if (!resource) {
            return std::nullopt;
        }
        return std::string(reinterpret_cast<const char*>(resource->data.data()), resource->data.size());
    };
    const auto geometry = folio::ScreenGeometry::compute({1200, 800}, style());
    int links = 0;
    for (std::uint32_t index = 0; index < book->spine.size(); ++index) {
        const auto& item = book->spine[index];
        const auto markup = read(item.path);
        REQUIRE(markup);
        folio::ChapterLayout layout(item.path, *markup, read, style(), geometry);
        CHECK(layout.screenCount() >= 1);
        CHECK(hasInk(layout.render(0, 1)));
        links += static_cast<int>(layout.links().size());
        for (const char* query : {"chapter", "the", "a"}) {
            const auto hits = core->searchText(book->id, index, query);
            REQUIRE(hits);
            layout.setSearch(QString::fromLatin1(query), false, false);
            INFO(item.path << " " << query << ": " << layout.normalizedText().toStdString());
            CHECK(layout.matchCount() == static_cast<int>(hits->size()));
        }
    }
    CHECK(links >= 2);
}

TEST_CASE("pictures lay out, found or not")
{
    const auto geometry = folio::ScreenGeometry::compute({1200, 800}, style());
    const std::string svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\">"
                            "<rect width=\"40\" height=\"20\" fill=\"red\"/></svg>";
    const std::string markup = "<body><p>x</p><figure><img src=\"../i/f.svg\" alt=\"A\"/></figure><p>y</p></body>";
    const folio::ChapterLayout missing("t/a.xhtml", markup, [](const std::string&) { return std::nullopt; }, style(),
        geometry);
    CHECK(missing.screenCount() == 1);
    std::string asked;
    const folio::ChapterLayout found("t/a.xhtml", markup,
        [&](const std::string& path) {
            asked = path;
            return std::optional<std::string>(svg);
        },
        style(), geometry);
    CHECK(asked == "i/f.svg");
    CHECK(hasInk(found.render(0, 1)));
}

// Not run by default. FOLIO_MEASURE_EPUB names a book; FOLIO_MEASURE_OUT, if set, receives the
// first screens of each document as pictures. Prints how long each document takes to lay out.
TEST_CASE("measure laying out a book", "[.measure]")
{
    const QString path = environment("FOLIO_MEASURE_EPUB");
    if (path.isEmpty()) {
        SKIP("FOLIO_MEASURE_EPUB is not set");
    }
    const QString out = environment("FOLIO_MEASURE_OUT");
    const QTemporaryDir data;
    auto core = folio::core::Core::create(data.path().toStdString(), "", "");
    REQUIRE(core);
    const auto book = core->openBook(path.toStdString());
    REQUIRE(book);
    const auto read = [&](const std::string& item) -> std::optional<std::string> {
        auto resource = core->readResource(book->id, item);
        if (!resource) {
            return std::nullopt;
        }
        return std::string(reinterpret_cast<const char*>(resource->data.data()), resource->data.size());
    };
    folio::ReadingStyle look = style();
    look.text = QColor(32, 32, 32);
    look.link = QColor(0, 90, 180);
    const auto geometry = folio::ScreenGeometry::compute({1400, 900}, look);
    double worst = 0;
    double total = 0;
    for (std::uint32_t index = 0; index < book->spine.size(); ++index) {
        const auto& item = book->spine[index];
        QElapsedTimer timer;
        timer.start();
        const auto markup = read(item.path);
        REQUIRE(markup);
        const folio::ChapterLayout layout(item.path, *markup, read, look, geometry);
        const double laid = static_cast<double>(timer.nsecsElapsed()) / 1e6;
        timer.restart();
        QImage image = layout.render(0, 1.25);
        const double drawn = static_cast<double>(timer.nsecsElapsed()) / 1e6;
        worst = std::max(worst, laid + drawn);
        total += laid;
        std::printf("%3u %8llu bytes %4d screens  layout %7.1f ms  first screen %6.1f ms  %s\n", index,
            static_cast<unsigned long long>(item.size), layout.screenCount(), laid, drawn, item.path.c_str());
        if (!out.isEmpty() && index < 12) {
            QImage page(image.size(), QImage::Format_ARGB32_Premultiplied);
            page.setDevicePixelRatio(image.devicePixelRatio());
            page.fill(QColor(250, 250, 248));
            QPainter painter(&page);
            painter.drawImage(QPointF(0, 0), image);
            painter.end();
            page.save(QDir(out).filePath(QStringLiteral("screen-%1.png").arg(index, 3, 10, QLatin1Char('0'))));
        }
    }
    std::printf("documents %zu  total layout %.1f ms  slowest document %.1f ms\n", book->spine.size(), total, worst);
}
