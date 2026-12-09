#include <folio/core.hpp>
#include <folio/jupiter_import.hpp>
#include <folio/main_view_model.hpp>
#include <folio/ocr_reader.hpp>
#include <folio/page_layout.hpp>
#include <folio/reflowable_reader.hpp>

#include <catch2/catch_approx.hpp>
#include <catch2/catch_session.hpp>
#include <catch2/catch_test_macros.hpp>

#include <QCoreApplication>
#include <QGuiApplication>
#include <QDir>
#include <QElapsedTimer>
#include <QFile>
#include <QImage>
#include <QSettings>
#include <QTemporaryDir>

#include <algorithm>
#include <cstdlib>
#include <functional>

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

// Runs the event loop until `done` or the time passes (ten seconds by default).
bool waitFor(const std::function<bool()>& done, qint64 limit = 10'000)
{
    QElapsedTimer timer;
    timer.start();
    while (!done() && timer.elapsed() < limit) {
        QCoreApplication::processEvents(QEventLoop::AllEvents, 20);
    }
    return done();
}

void write(const QString& path, const QByteArray& bytes)
{
    QDir().mkpath(QFileInfo(path).absolutePath());
    QFile file(path);
    REQUIRE(file.open(QIODevice::WriteOnly));
    file.write(bytes);
}

folio::CoreHost::Paths paths(const QTemporaryDir& dir)
{
    return {dir.filePath(QStringLiteral("data")), {}, environment("FOLIO_TEST_PDFIUM"),
        environment("FOLIO_TEST_TESSERACT")};
}

}

TEST_CASE("main view model reports its version before the core starts")
{
    const QTemporaryDir dir;
    const folio::MainViewModel viewModel(paths(dir));
    CHECK(viewModel.version().toStdString() == folio::core::version());
    CHECK(viewModel.status() == QStringLiteral("Starting"));
    CHECK(folio::MainViewModel::isReadable(QStringLiteral("C:/Books/A.PDF")));
    CHECK(folio::MainViewModel::isReadable(QStringLiteral("a.cbz")));
    CHECK_FALSE(folio::MainViewModel::isReadable(QStringLiteral("a.exe")));
    CHECK(folio::MainViewModel::openFilter().startsWith(QStringLiteral("Books (")));
}

TEST_CASE("one column of pages at fit width")
{
    folio::PageLayout layout;
    // Two portrait letter pages and a landscape spread, in points.
    const std::vector<QSizeF> pages{{612, 792}, {612, 792}, {1224, 792}};
    layout.compute(pages, QSizeF(1000, 800), folio::PageLayout::fitWidth, false, false);
    REQUIRE(layout.pageCount() == 3);
    CHECK_FALSE(layout.snapped());
    const double width = 1000 - 2 * folio::PageLayout::margin;
    CHECK(layout.pageRect(0).width() == Catch::Approx(width).margin(1));
    CHECK(layout.pageRect(2).width() == Catch::Approx(width).margin(1));
    CHECK(layout.pageRect(0).top() == folio::PageLayout::margin);
    CHECK(layout.pageRect(1).top() == Catch::Approx(layout.pageRect(0).bottom() + folio::PageLayout::gap).margin(1));
    CHECK(layout.pageAt(0) == 0);
    CHECK(layout.pageAt(layout.pageRect(1).top() + 5) == 1);
    CHECK(layout.pageUnder(layout.pageRect(2).center()) == 2);
    CHECK(layout.pageUnder(QPointF(1, 1)) == -1);

    // An offset restores to the same page and fraction.
    const double offset = layout.offsetFor(1, 0.25, 800);
    CHECK(layout.pageAt(offset + 1) == 1);
    CHECK(layout.fractionAt(offset) == Catch::Approx(0.25).margin(0.01));
}

TEST_CASE("two pages put the cover alone, pairs together and a spread alone")
{
    folio::PageLayout layout;
    const std::vector<QSizeF> pages{{600, 800}, {600, 800}, {600, 800}, {1200, 800}, {600, 800}};
    layout.compute(pages, QSizeF(1200, 900), folio::PageLayout::fitPage, true, false);
    CHECK(layout.rowStart(0) == 0);
    CHECK(layout.rowEnd(0) == 0);
    CHECK(layout.rowStart(2) == 1);
    CHECK(layout.rowEnd(1) == 2);
    CHECK(layout.rowStart(3) == 3);
    CHECK(layout.rowEnd(3) == 3);
    CHECK(layout.rowStart(4) == 4);
    CHECK(layout.pageRect(1).left() < layout.pageRect(2).left());
    CHECK(layout.pageRect(1).top() == layout.pageRect(2).top());
    // Fit page shows the whole pair.
    CHECK(layout.pageRect(1).height() <= 900 - 2 * folio::PageLayout::gap + 1);

    layout.compute(pages, QSizeF(1200, 900), folio::PageLayout::fitPage, true, true);
    CHECK(layout.pageRect(1).left() > layout.pageRect(2).left());
}

TEST_CASE("actual size snaps one row to each screen")
{
    folio::PageLayout layout;
    const std::vector<QSizeF> pages(4, QSizeF(300, 400)); // 400 x 533 pixels at 100%
    layout.compute(pages, QSizeF(1000, 800), folio::PageLayout::actualSize, false, false);
    CHECK(layout.snapped());
    CHECK(layout.scale(0) == 1);
    CHECK(layout.offsetFor(1, 0.7, 800) == Catch::Approx(800));
    CHECK(layout.extent().height() == Catch::Approx(4 * 800));
    CHECK(layout.pageRect(0).center().y() == Catch::Approx(400).margin(1));

    // Too big for the window: fitted.
    layout.compute({QSizeF(1200, 1600)}, QSizeF(1000, 800), folio::PageLayout::actualSize, false, false);
    CHECK(layout.scale(0) < 1);
    CHECK(layout.pageRect(0).height() <= 800);
}

TEST_CASE("zoom steps land on actual size at 100%")
{
    using folio::PageLayout;
    CHECK(PageLayout::steppedZoom(0.9, 1) == PageLayout::actualSize);
    CHECK(PageLayout::steppedZoom(1.0, 1) == 1.1);
    CHECK(PageLayout::steppedZoom(1.0, -1) == 0.9);
    CHECK(PageLayout::steppedZoom(8, 1) == 8);
    CHECK(PageLayout::steppedZoom(0.2, -1) == 0.25);
    CHECK(PageLayout::sanitizedZoom(1) == PageLayout::actualSize);
    CHECK(PageLayout::sanitizedZoom(-1) == PageLayout::fitPage);
    CHECK(PageLayout::sanitizedZoom(50) == 8);
    CHECK(PageLayout::sanitizedZoom(0) == PageLayout::fitWidth);
}

TEST_CASE("Jupiter Folio's data is imported once without replacing anything")
{
    const QTemporaryDir dir;
    const QString jupiter = dir.filePath(QStringLiteral("jupiter"));
    const QString data = dir.filePath(QStringLiteral("data"));
    write(jupiter + QStringLiteral("/library.json"), R"({"version":1,"books":[]})");
    write(jupiter + QStringLiteral("/ocr/abc/1.txt"), "text");
    write(jupiter + QStringLiteral("/ui.json"),
        R"({"OpenBooks":["C:\\Books\\a.pdf","C:\\Books\\b.djvu"],"ActiveBook":"C:\\Books\\b.djvu",)"
        R"("ReopenLastBook":false,"TextSize":20,"Font":"serif","ExportType":"docx","WatchFolders":["D:\\Comics"]})");
    write(data + QStringLiteral("/ocr/abc/2.txt"), "mine");

    QSettings settings(dir.filePath(QStringLiteral("settings.ini")), QSettings::IniFormat);
    const auto path = [](const QString& text) { return std::filesystem::path(text.toStdWString()); };
    const auto result = folio::importJupiterData(path(jupiter), path(data), settings);
    CHECK(result.ran);
    CHECK(result.library);
    CHECK(result.ocrPages == 1);
    CHECK(result.settings);
    CHECK(result.problem.isEmpty());
    CHECK(QFile::exists(data + QStringLiteral("/library.json")));
    CHECK(QFile::exists(data + QStringLiteral("/ocr/abc/1.txt")));
    CHECK(settings.value(folio::keys::openBooks).toStringList()
        == QStringList{QStringLiteral("C:\\Books\\a.pdf"), QStringLiteral("C:\\Books\\b.djvu")});
    CHECK(settings.value(folio::keys::activeBook).toString() == QStringLiteral("C:\\Books\\b.djvu"));
    CHECK_FALSE(settings.value(folio::keys::reopenBooks).toBool());
    CHECK(settings.value(folio::keys::textSize).toInt() == 20);
    CHECK(settings.value(folio::keys::exportType).toString() == QStringLiteral("docx"));

    // A second run does nothing, even with a newer Jupiter library.
    write(jupiter + QStringLiteral("/ocr/abc/3.txt"), "later");
    const auto again = folio::importJupiterData(path(jupiter), path(data), settings);
    CHECK_FALSE(again.ran);
    CHECK_FALSE(QFile::exists(data + QStringLiteral("/ocr/abc/3.txt")));
}

TEST_CASE("main view model opens books in tabs and reopens them next time")
{
    const QString fixtures = environment("FOLIO_FIXTURES");
    if (fixtures.isEmpty()) {
        SKIP("FOLIO_FIXTURES is not set");
    }
    const QTemporaryDir dir;
    const QString pdf = QDir(fixtures).filePath(QStringLiteral("sample.pdf"));
    const QString epub = QDir(fixtures).filePath(QStringLiteral("sample.epub"));
    {
        folio::MainViewModel viewModel(paths(dir));
        viewModel.open({epub}); // asked before the core is ready
        viewModel.start();
        REQUIRE(waitFor([&] { return viewModel.isReady() && viewModel.count() == 1; }));
        REQUIRE(waitFor([&] { return viewModel.book(0)->state() != folio::BookViewModel::State::Opening; }));
        CHECK(viewModel.book(0)->state() == folio::BookViewModel::State::Open);
        CHECK_FALSE(viewModel.book(0)->isPaged());

        viewModel.open({pdf, epub});
        CHECK(viewModel.count() == 2); // the EPUB was open already
        CHECK(viewModel.currentIndex() == 0);
        viewModel.select(1);
        folio::BookViewModel* book = viewModel.book(1);
        REQUIRE(waitFor([&] { return book->state() != folio::BookViewModel::State::Opening; }));
        if (book->state() == folio::BookViewModel::State::Failed) {
            // Without PDFium the PDF cannot open; the tab closes and says why.
            CHECK(viewModel.count() == 1);
            return;
        }
        CHECK(book->isPaged());
        CHECK(book->pageCount() == 3);
        CHECK(book->contents() != nullptr);

        book->setPlace(2, 0.5, 2, 2, 1.0);
        CHECK(book->location() == QStringLiteral("Page 3 of 3"));

        book->startSearch(QStringLiteral("page"), false, false);
        REQUIRE(waitFor([&] { return !book->isSearching(); }));
        CHECK_FALSE(book->searchResults()->hits().empty());
        // The first match at or after the reader's place comes first.
        const auto& hits = book->searchResults()->hits();
        const auto first = std::ranges::find_if(hits, [](const auto& hit) { return hit.page >= 2; });
        REQUIRE(first != hits.end());
        CHECK(book->currentHit() == static_cast<int>(first - hits.begin()));
        book->setCurrentHit(0);
        book->stepHit(-1);
        CHECK(book->currentHit() == static_cast<int>(hits.size()) - 1);

        viewModel.shutdown();
    }
    {
        folio::MainViewModel viewModel(paths(dir));
        viewModel.start();
        REQUIRE(waitFor([&] { return viewModel.isReady() && viewModel.count() == 2; }));
        CHECK(viewModel.currentIndex() == 1);
        folio::BookViewModel* book = viewModel.book(1);
        REQUIRE(waitFor([&] { return book->state() == folio::BookViewModel::State::Open; }));
        REQUIRE(book->initialPosition().has_value());
        CHECK(book->initialPosition()->index == 2);
        REQUIRE(waitFor([&] { return viewModel.recentBooks()->rowCount() == 2; }));
        viewModel.closeAll();
        CHECK(viewModel.count() == 0);
        viewModel.shutdown();
    }
}

TEST_CASE("a reflowable book reads by screens, searches by section and keeps its place")
{
    const QString fixtures = environment("FOLIO_FIXTURES");
    if (fixtures.isEmpty()) {
        SKIP("FOLIO_FIXTURES is not set");
    }
    const QTemporaryDir dir;
    const QString epub = QDir(fixtures).filePath(QStringLiteral("sample.epub"));
    int section = 0;
    double fraction = 0;
    {
        folio::MainViewModel viewModel(paths(dir));
        viewModel.start();
        viewModel.open({epub});
        REQUIRE(waitFor([&] { return viewModel.count() == 1; }));
        folio::BookViewModel* book = viewModel.book(0);
        REQUIRE(waitFor([&] { return book->state() == folio::BookViewModel::State::Open; }));
        folio::ReflowableReader* reader = book->reflowable();
        REQUIRE(reader != nullptr);
        CHECK(reader->sectionCount() >= 3);
        CHECK(book->sectionLabel(1).size() > 0);

        reader->setView({700, 300}, 1.0);
        REQUIRE(waitFor([&] { return reader->isShown(); }));
        CHECK(reader->index() == 0);
        CHECK(reader->image().size() == QSize(700, 300));
        CHECK(book->location().startsWith(QStringLiteral("Page 1 of ")));

        // Pages run on into the next section.
        CHECK(reader->screenCount() > 1);
        const int count = reader->screenCount();
        for (int i = 1; i < count; ++i) {
            const int before = reader->screen();
            reader->nextScreen();
            REQUIRE(waitFor([&] { return reader->screen() == before + 1; }));
        }
        reader->nextScreen();
        REQUIRE(waitFor([&] { return reader->index() == 1; }));
        CHECK(reader->screen() == 0);
        reader->previousScreen();
        REQUIRE(waitFor([&] { return reader->index() == 0; }));
        CHECK(reader->screen() == count - 1);
        CHECK(book->currentPage() == 0);
        CHECK(book->progress() > 0);

        // A link inside the book goes to its target.
        const auto& links = reader->links();
        const auto note = std::ranges::find_if(links, [](const folio::Link& link) { return link.fragment == "n1"; });
        REQUIRE(note != links.end());
        CHECK(note->target == "OEBPS/text/notes.xhtml");
        reader->followLink(static_cast<int>(note - links.begin()));
        // The non-linear notes come after the linear chapters.
        REQUIRE(waitFor([&] { return reader->index() == 2; }));

        book->startSearch(QStringLiteral("chapter"), false, false);
        REQUIRE(waitFor([&] { return !book->isSearching(); }));
        const auto& hits = book->searchResults()->hits();
        REQUIRE_FALSE(hits.empty());
        CHECK(hits.front().ordinal == 0);
        CHECK_FALSE(hits.front().location.isEmpty());
        const auto& hit = hits.back();
        reader->setCurrentMatch(hit.page, hit.ordinal);
        REQUIRE(waitFor([&] { return reader->index() == hit.page; }));
        CHECK(reader->currentMatchOrdinal() == hit.ordinal);
        CHECK(std::ranges::any_of(
            reader->matches(), [&](const folio::ScreenMatch& match) { return match.ordinal == hit.ordinal; }));

        reader->goTo(0, folio::ReflowableReader::Target::atScreen(1));
        REQUIRE(waitFor([&] { return reader->index() == 0 && reader->screen() == 1; }));
        section = reader->index();
        fraction = reader->fraction();

        // A larger text size lays the section out again on more screens, near the same place.
        viewModel.readingSettings()->setTextSize(24);
        REQUIRE(waitFor([&] { return reader->screenCount() > count; }));
        CHECK(reader->index() == 0);
        viewModel.readingSettings()->setTextSize(16);
        REQUIRE(waitFor([&] { return reader->screenCount() == count; }));
        viewModel.shutdown();
    }
    {
        folio::MainViewModel viewModel(paths(dir));
        viewModel.start();
        REQUIRE(waitFor([&] { return viewModel.isReady() && viewModel.count() == 1; }));
        folio::BookViewModel* book = viewModel.book(0);
        REQUIRE(waitFor([&] { return book->state() == folio::BookViewModel::State::Open; }));
        REQUIRE(book->initialPosition().has_value());
        CHECK(static_cast<int>(book->initialPosition()->index) == section);
        CHECK(book->initialPosition()->fraction == Catch::Approx(fraction));
        folio::ReflowableReader* reader = book->reflowable();
        reader->setView({700, 300}, 1.0);
        REQUIRE(waitFor([&] { return reader->isShown(); }));
        CHECK(reader->index() == section);
        CHECK(reader->screen() == 1);
        viewModel.shutdown();
    }
}

TEST_CASE("a scanned page is read by OCR and its text found")
{
    const QString fixtures = environment("FOLIO_FIXTURES");
    if (fixtures.isEmpty() || environment("FOLIO_TEST_PDFIUM").isEmpty() || environment("FOLIO_TEST_TESSERACT").isEmpty()) {
        SKIP("FOLIO_FIXTURES, FOLIO_TEST_PDFIUM or FOLIO_TEST_TESSERACT is not set");
    }
    const QTemporaryDir dir;
    // A picture of a page, which has no text of its own.
    const QString picture = dir.filePath(QStringLiteral("page.png"));
    {
        auto core = folio::core::Core::create(dir.filePath(QStringLiteral("render")).toStdString(),
            environment("FOLIO_TEST_PDFIUM").toStdString(), "");
        REQUIRE(core);
        const auto book = core->openBook(QDir(fixtures).filePath(QStringLiteral("sample.pdf")).toStdString());
        REQUIRE(book);
        QImage image(1275, 1650, QImage::Format_ARGB32_Premultiplied);
        REQUIRE(core->renderPage(book->id, 0, 1275, 1650, image.bits(), static_cast<std::size_t>(image.bytesPerLine())));
        REQUIRE(image.save(picture));
    }
    QSettings().remove(QStringLiteral("session")); // earlier cases' books stay closed
    folio::MainViewModel viewModel(paths(dir));
    viewModel.start();
    viewModel.open({picture});
    REQUIRE(waitFor([&] { return viewModel.count() == 1; }));
    folio::BookViewModel* book = viewModel.book(0);
    REQUIRE(waitFor([&] { return book->state() == folio::BookViewModel::State::Open; }));
    folio::OcrReader* ocr = book->ocr();
    REQUIRE(ocr != nullptr);
    int read = 0;
    QObject::connect(ocr, &folio::OcrReader::pageRead, [&] { ++read; });
    // Reading starts once the reader settles on the page.
    REQUIRE(waitFor([&] { return ocr->reading().has_value(); }, 3'000));
    CHECK(ocr->status() == QStringLiteral("Reading text on page 1…"));
    REQUIRE(waitFor([&] { return read == 1; }, 120'000));
    CHECK(ocr->done() == 1);
    CHECK(ocr->status().isEmpty());

    book->startSearch(QStringLiteral("lamp"), false, false);
    REQUIRE(waitFor([&] { return !book->isSearching(); }));
    CHECK(book->searchResults()->hits().size() == 3);

    // Export takes the text read from the page.
    const QString text = dir.filePath(QStringLiteral("page"));
    int exported = 0;
    QObject::connect(&viewModel, &folio::MainViewModel::exported, [&] { ++exported; });
    QSettings().setValue(QStringLiteral("export/type"), QStringLiteral("txt"));
    viewModel.exportBook(*book, text);
    CHECK(viewModel.isExporting(*book));
    REQUIRE(waitFor([&] { return exported == 1; }));
    CHECK_FALSE(viewModel.isExporting(*book));
    QFile file(text + QStringLiteral(".txt"));
    REQUIRE(file.open(QIODevice::ReadOnly));
    CHECK(QString::fromUtf8(file.readAll()).contains(QStringLiteral("lamp"), Qt::CaseInsensitive));
    viewModel.shutdown();
}

TEST_CASE("books export in the type their name gives, and a failure says why")
{
    const QString fixtures = environment("FOLIO_FIXTURES");
    if (fixtures.isEmpty()) {
        SKIP("FOLIO_FIXTURES is not set");
    }
    const QTemporaryDir dir;
    QSettings().remove(QStringLiteral("session")); // earlier cases' books stay closed
    folio::MainViewModel viewModel(paths(dir));
    viewModel.start();
    viewModel.open({QDir(fixtures).filePath(QStringLiteral("sample.epub"))});
    REQUIRE(waitFor([&] { return viewModel.count() == 1; }));
    folio::BookViewModel* book = viewModel.book(0);
    REQUIRE(waitFor([&] { return book->state() == folio::BookViewModel::State::Open; }));

    QSettings().setValue(QStringLiteral("export/type"), QStringLiteral("docx"));
    CHECK(viewModel.exportFilter().startsWith(QStringLiteral("Word document (*.docx);;")));
    CHECK(viewModel.exportPath(*book).endsWith(QStringLiteral(".docx")));
    CHECK(QFileInfo(viewModel.exportPath(*book)).absolutePath() == QFileInfo(book->path()).absolutePath());

    int exported = 0;
    QString failure;
    QObject::connect(&viewModel, &folio::MainViewModel::exported, [&] { ++exported; });
    QObject::connect(&viewModel, &folio::MainViewModel::exportFailed,
        [&](const QString&, const QString& message) { failure = message.isEmpty() ? QStringLiteral("?") : message; });
    viewModel.exportBook(*book, dir.filePath(QStringLiteral("book.md")));
    REQUIRE(waitFor([&] { return exported == 1; }));
    CHECK(QFileInfo(dir.filePath(QStringLiteral("book.md"))).size() > 100);
    // The type chosen is remembered for next time.
    CHECK(viewModel.exportFilter().startsWith(QStringLiteral("Markdown (*.md);;")));

    viewModel.exportBook(*book, dir.filePath(QStringLiteral("missing/book.txt")));
    REQUIRE(waitFor([&] { return !failure.isEmpty(); }));
    CHECK(failure != QStringLiteral("?"));
    viewModel.shutdown();
}

int main(int argc, char* argv[])
{
    // Laying out reflowable text needs fonts, so a GUI application (offscreen in the tests).
    QGuiApplication app(argc, argv);
    QCoreApplication::setOrganizationName(QStringLiteral("Titania"));
    QCoreApplication::setApplicationName(QStringLiteral("Folio"));
    // The tests' settings stay out of the reader's.
    const QTemporaryDir settings;
    QSettings::setDefaultFormat(QSettings::IniFormat);
    QSettings::setPath(QSettings::IniFormat, QSettings::UserScope, settings.path());
    return Catch::Session().run(argc, argv);
}
