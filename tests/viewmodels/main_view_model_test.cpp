#include <folio/core.hpp>
#include <folio/jupiter_import.hpp>
#include <folio/main_view_model.hpp>
#include <folio/page_layout.hpp>

#include <catch2/catch_approx.hpp>
#include <catch2/catch_session.hpp>
#include <catch2/catch_test_macros.hpp>

#include <QCoreApplication>
#include <QDir>
#include <QElapsedTimer>
#include <QFile>
#include <QSettings>
#include <QTemporaryDir>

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

// Runs the event loop until `done` or ten seconds pass.
bool waitFor(const std::function<bool()>& done)
{
    QElapsedTimer timer;
    timer.start();
    while (!done() && timer.elapsed() < 10'000) {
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
    return {dir.filePath(QStringLiteral("data")), {}, environment("FOLIO_TEST_PDFIUM"), {}};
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
        CHECK(book->currentHit() == 0);
        book->stepHit(-1);
        CHECK(book->currentHit() == static_cast<int>(book->searchResults()->hits().size()) - 1);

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

int main(int argc, char* argv[])
{
    QCoreApplication app(argc, argv);
    QCoreApplication::setOrganizationName(QStringLiteral("Titania"));
    QCoreApplication::setApplicationName(QStringLiteral("Folio"));
    // The tests' settings stay out of the reader's.
    const QTemporaryDir settings;
    QSettings::setDefaultFormat(QSettings::IniFormat);
    QSettings::setPath(QSettings::IniFormat, QSettings::UserScope, settings.path());
    return Catch::Session().run(argc, argv);
}
