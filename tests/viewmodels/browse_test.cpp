#include <folio/browse_view_model.hpp>
#include <folio/folder_index.hpp>

#include <catch2/catch_test_macros.hpp>

#include <QCoreApplication>
#include <QDir>
#include <QElapsedTimer>
#include <QFile>
#include <QFileInfo>
#include <QTemporaryDir>

#include <algorithm>
#include <cstdio>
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

bool waitFor(const std::function<bool()>& done, qint64 limit = 10'000)
{
    QElapsedTimer timer;
    timer.start();
    while (!done() && timer.elapsed() < limit) {
        QCoreApplication::processEvents(QEventLoop::AllEvents, 20);
    }
    return done();
}

void touch(const QDir& root, const QString& relative)
{
    const QString path = root.filePath(relative);
    QDir().mkpath(QFileInfo(path).absolutePath());
    QFile file(path);
    REQUIRE(file.open(QIODevice::WriteOnly));
    file.write("x");
}

QStringList names(const QStringList& paths)
{
    QStringList result;
    for (const QString& path : paths) {
        result << QFileInfo(path).fileName();
    }
    return result;
}

const QSet<QString> readable{QStringLiteral(".pdf"), QStringLiteral(".epub")};

}

TEST_CASE("a folder is indexed by file name and searched")
{
    const QTemporaryDir dir;
    const QDir root(dir.path());
    for (const char* name : {"b 10.epub", "b 2.epub", "a.pdf", "notes.xyz", "sub/c.PDF", "sub/deep/Guide 1.pdf",
             "sub/Guide (OCR).pdf", "Guide - Copy.epub", "Guide.pdf", "cover.pdf", "x/cover.epub",
             "dnd/D&D 5e - Monster Manual 2024.pdf", "dnd/D&D 5e - Monster Manual 2024 (scan).pdf"}) {
        touch(root, QString::fromUtf8(name));
    }

    const auto index = folio::FolderIndex::scan(dir.path(), true, readable);
    REQUIRE(index);
    CHECK(index->count() == 12);
    CHECK(index->extensions() == QStringList{QStringLiteral(".epub"), QStringLiteral(".pdf")});
    CHECK(index->unreadableFolders() == 0);
    const auto top = folio::FolderIndex::scan(dir.path(), false, readable);
    REQUIRE(top);
    CHECK(top->count() == 6);
    CHECK_FALSE(folio::FolderIndex::scan(root.filePath(QStringLiteral("missing")), true, readable));

    // Natural order, every match counted, the first shown.
    folio::FolderFilter epubs;
    epubs.extension = QStringLiteral(".epub");
    auto matches = index->find(epubs, 2);
    CHECK(matches.count == 4);
    CHECK(names(matches.paths) == QStringList{QStringLiteral("b 2.epub"), QStringLiteral("b 10.epub")});

    folio::FolderFilter words;
    words.anyWords = QStringLiteral("missing  GUIDE");
    CHECK(index->find(words, 300).count == 4);
    folio::FolderFilter pattern;
    pattern.specific = QStringLiteral("*guide ?.PDF");
    CHECK(names(index->find(pattern, 300).paths) == QStringList{QStringLiteral("Guide 1.pdf")});
    folio::FolderFilter phrase;
    phrase.specific = QStringLiteral("(ocr)");
    CHECK(index->find(phrase, 300).count == 1);
    CHECK(index->find(phrase, 300, {folio::FolderIndex::pathKey(root.filePath(QStringLiteral("sub/Guide (OCR).pdf")))})
              .count == 0);

    // Copy groups by name, and by the D&D catalog once it is matched.
    auto groups = index->findCopyGroups({});
    REQUIRE(groups.size() == 2);
    CHECK(groups[0].title == QStringLiteral("D&D 5e - Monster Manual 2024"));
    CHECK(groups[1].title == QStringLiteral("Guide"));
    CHECK(groups[1].paths.size() == 3);

    auto catalog = *index;
    catalog.matchCatalog();
    CHECK(catalog.catalogEditions() == QStringList{QStringLiteral("5e (2024)")});
    const folio::CatalogEntry* book = catalog.catalogMatch(root.filePath(QStringLiteral("dnd/D&D 5e - Monster Manual 2024 (scan).pdf")));
    REQUIRE(book);
    CHECK(book->title == QStringLiteral("Monster Manual"));
    folio::FolderFilter dnd;
    dnd.edition = QString();
    CHECK(catalog.find(dnd, 300).count == 2);
    dnd.edition = QStringLiteral("4e");
    CHECK(catalog.find(dnd, 300).count == 0);
    groups = catalog.findCopyGroups({});
    REQUIRE(groups.size() == 2);
    CHECK(groups[0].title == QStringLiteral("Guide"));
    CHECK(groups[1].title == QStringLiteral("Monster Manual \u00b7 5e (2024)"));

    // A moved file.
    const auto moved = catalog.withFileChange(root.filePath(QStringLiteral("a.pdf")), root.filePath(QStringLiteral("sub/a.pdf")));
    CHECK(moved.count() == 12);
    CHECK(names(moved.find(phrase, 300).paths) == QStringList{QStringLiteral("Guide (OCR).pdf")});
    CHECK(catalog.withFileChange(root.filePath(QStringLiteral("a.pdf")), {}).count() == 11);
    CHECK(moved.catalogEditions() == catalog.catalogEditions());
}

TEST_CASE("folder index helpers")
{
    CHECK(folio::FolderIndex::copyStem(QStringLiteral("C:/x/Guide - Copy (2).pdf")) == QStringLiteral("Guide"));
    CHECK(folio::FolderIndex::copyStem(QStringLiteral("Guide [300 dpi] (OCR).pdf")) == QStringLiteral("Guide"));
    CHECK(folio::FolderIndex::copyStem(QStringLiteral("Guide 2nd Edition (1999).pdf")) == QStringLiteral("Guide 2nd Edition (1999)"));
    CHECK(folio::FolderIndex::copyStem(QStringLiteral("(scan).pdf")) == QStringLiteral("(scan)"));
    CHECK(folio::FolderIndex::inScope(QStringLiteral("C:\\Books"), QStringLiteral("c:/books/a.pdf"), false));
    CHECK_FALSE(folio::FolderIndex::inScope(QStringLiteral("C:\\Books"), QStringLiteral("C:\\Books\\sub\\a.pdf"), false));
    CHECK(folio::FolderIndex::inScope(QStringLiteral("C:\\Books\\"), QStringLiteral("C:\\Books\\sub\\a.pdf"), true));
    CHECK_FALSE(folio::FolderIndex::inScope(QStringLiteral("C:\\Books"), QStringLiteral("C:\\Books2\\a.pdf"), true));
    CHECK(folio::FolderIndex::matchesWildcard(QStringLiteral("*.p?f"), QStringLiteral("Book.PDF")));
    CHECK_FALSE(folio::FolderIndex::matchesWildcard(QStringLiteral("*.p?f"), QStringLiteral("Book.pdf.txt")));
    CHECK(folio::FolderIndex::matchesWildcard(QStringLiteral("a*b*c"), QStringLiteral("aXXbYYbc")));
    CHECK(folio::FolderIndex::comparePaths(QStringLiteral("b 2"), QStringLiteral("B 10")) < 0);
}

TEST_CASE("Browse previews books, marks, hides and moves them")
{
    const QString fixtures = environment("FOLIO_FIXTURES");
    if (fixtures.isEmpty() || environment("FOLIO_TEST_PDFIUM").isEmpty()) {
        SKIP("FOLIO_FIXTURES or FOLIO_TEST_PDFIUM is not set");
    }
    const QTemporaryDir dir;
    const QDir root(dir.path());
    for (const char* name : {"sample.pdf", "long.pdf", "sample.epub"}) {
        REQUIRE(QFile::copy(QDir(fixtures).filePath(QString::fromUtf8(name)), root.filePath(QString::fromUtf8(name))));
    }
    REQUIRE(QFile::copy(QDir(fixtures).filePath(QStringLiteral("sample.pdf")), root.filePath(QStringLiteral("sample - Copy.pdf"))));
    auto core = folio::core::Core::create(root.filePath(QStringLiteral("data")).toStdString(),
        environment("FOLIO_TEST_PDFIUM").toStdString(), "");
    REQUIRE(core);
    const std::shared_ptr<const folio::core::Core> shared = std::make_shared<folio::core::Core>(std::move(*core));

    folio::BrowseViewModel browse(shared);
    browse.setSample(QStringLiteral("3"));
    browse.setLinked(true);
    browse.setZoom(QStringLiteral("1"));
    const QStringList books{root.filePath(QStringLiteral("long.pdf")), root.filePath(QStringLiteral("sample.epub")),
        root.filePath(QStringLiteral("sample.pdf"))};
    browse.showBooks(books, QStringLiteral("chosen books"));
    REQUIRE(browse.count() == 3);
    CHECK(browse.status() == QStringLiteral("3 books \u00b7 chosen books"));
    const auto done = [&] {
        for (int i = 0; i < browse.count(); ++i) {
            if (browse.card(i).loading) {
                return false;
            }
        }
        return true;
    };
    REQUIRE(waitFor(done, 30'000));

    const folio::BrowseCard& longPdf = browse.card(0);
    CHECK(longPdf.name == QStringLiteral("long.pdf"));
    CHECK(longPdf.problem.isEmpty());
    REQUIRE(longPdf.page);
    CHECK(longPdf.page->index == 2);
    CHECK(longPdf.shown.startsWith(QStringLiteral("Page 3 of ")));
    CHECK(longPdf.shown.endsWith(QStringLiteral(" \u00b7 100%")));
    CHECK_FALSE(longPdf.picture.isNull());
    CHECK(longPdf.picture.width() <= folio::BrowseViewModel::snapshotSize);
    CHECK(longPdf.detailsAvailable);
    CHECK(std::ranges::any_of(longPdf.facts, [](const folio::BrowseFact& fact) {
        return fact.label == QLatin1String("Format") && fact.value == QLatin1String("PDF");
    }));
    const folio::BrowseCard& epub = browse.card(1);
    CHECK_FALSE(epub.page);
    CHECK(epub.shown.startsWith(QStringLiteral("Section ")));
    CHECK_FALSE(epub.excerpt.isEmpty());

    // Zoom and panning move every snapshot together, then one alone. Only cards on screen redraw.
    const std::uint64_t first = longPdf.id;
    browse.setVisibleCards({browse.card(0).id, browse.card(1).id, browse.card(2).id});
    browse.setZoom(QStringLiteral("2"));
    REQUIRE(waitFor([&] { return browse.card(0).shown.endsWith(QStringLiteral("200%")) && browse.card(2).shown.endsWith(QStringLiteral("200%")); }));
    browse.setLinked(false);
    browse.activate(first);
    browse.setZoom(QStringLiteral("3"));
    CHECK(browse.shownZoom() == QStringLiteral("3"));
    REQUIRE(waitFor([&] { return browse.card(0).shown.endsWith(QStringLiteral("300%")); }));
    CHECK(browse.card(2).shown.endsWith(QStringLiteral("200%")));
    const QPointF before = browse.card(0).center;
    browse.pan(first, QPointF(-100, -50));
    CHECK(browse.card(0).center.x() > before.x());
    browse.stepZoom(first, 1);
    CHECK(browse.shownZoom() == QStringLiteral("4"));

    // Best copy and removing a card.
    browse.toggleBest(first);
    CHECK(browse.card(0).best);
    browse.hide(browse.card(1).id);
    CHECK(browse.count() == 2);
    browse.addBooks({root.filePath(QStringLiteral("sample.epub"))});
    CHECK(browse.count() == 3);

    // Moving a file keeps its card, at its new place.
    QDir().mkpath(root.filePath(QStringLiteral("moved")));
    QString source;
    QString destination;
    QObject::connect(&browse, &folio::BrowseViewModel::fileChanged, [&](const QString& from, const QString& to) {
        source = from;
        destination = to;
    });
    browse.moveFile(first, root.filePath(QStringLiteral("moved")));
    REQUIRE(waitFor([&] { return !destination.isEmpty(); }));
    CHECK(QFileInfo(destination).absolutePath() == QFileInfo(root.filePath(QStringLiteral("moved"))).absoluteFilePath());
    CHECK_FALSE(QFileInfo::exists(source));
    REQUIRE(browse.indexOf(first) >= 0);
    CHECK(browse.card(browse.indexOf(first)).path == QDir::toNativeSeparators(destination));
    CHECK(browse.card(browse.indexOf(first)).best);
    REQUIRE(waitFor([&] { return browse.card(browse.indexOf(first)).canChangeFile; }));

    // A move onto a file of the same name fails and leaves both.
    QString failure;
    QObject::connect(&browse, &folio::BrowseViewModel::notice,
        [&](folio::BrowseViewModel::NoticeKind kind, const QString&, const QString& message) {
            if (kind == folio::BrowseViewModel::NoticeKind::error) {
                failure = message;
            }
        });
    REQUIRE(QFile::copy(root.filePath(QStringLiteral("sample.pdf")), root.filePath(QStringLiteral("moved/sample.pdf"))));
    std::uint64_t sampleId = 0;
    for (int i = 0; i < browse.count(); ++i) {
        if (browse.card(i).name == QLatin1String("sample.pdf")) {
            sampleId = browse.card(i).id;
        }
    }
    REQUIRE(sampleId != 0);
    browse.moveFile(sampleId, root.filePath(QStringLiteral("moved")));
    REQUIRE(waitFor([&] { return !failure.isEmpty(); }));
    CHECK(failure.startsWith(QStringLiteral("A file is already present at")));
    CHECK(QFileInfo::exists(root.filePath(QStringLiteral("sample.pdf"))));
}

TEST_CASE("Browse searches a folder and groups likely copies")
{
    const QString fixtures = environment("FOLIO_FIXTURES");
    if (fixtures.isEmpty() || environment("FOLIO_TEST_PDFIUM").isEmpty()) {
        SKIP("FOLIO_FIXTURES or FOLIO_TEST_PDFIUM is not set");
    }
    const QTemporaryDir dir;
    const QDir root(dir.path());
    QDir().mkpath(root.filePath(QStringLiteral("sub")));
    for (const auto& [from, to] : {std::pair{"sample.pdf", "sample.pdf"}, std::pair{"sample.pdf", "sub/sample (OCR).pdf"},
             std::pair{"sample.epub", "sample.epub"}, std::pair{"long.pdf", "long.pdf"}}) {
        REQUIRE(QFile::copy(QDir(fixtures).filePath(QString::fromUtf8(from)), root.filePath(QString::fromUtf8(to))));
    }
    auto core = folio::core::Core::create(root.filePath(QStringLiteral("data")).toStdString(),
        environment("FOLIO_TEST_PDFIUM").toStdString(), "");
    REQUIRE(core);
    const std::shared_ptr<const folio::core::Core> shared = std::make_shared<folio::core::Core>(std::move(*core));

    folio::BrowseViewModel browse(shared);
    browse.showFolder(dir.path());
    CHECK(browse.hasFolderScope());
    REQUIRE(waitFor([&] { return browse.fileTypesEnabled(); }));
    CHECK(browse.fileTypes() == QStringList{QStringLiteral("All file types"), QStringLiteral(".epub"), QStringLiteral(".pdf")});
    CHECK(browse.count() == 0);
    CHECK(browse.status() == QStringLiteral("4 readable books \u00b7 Folder and subfolders"));

    browse.setWords(QStringLiteral("sample"));
    browse.setFileType(2);
    browse.search();
    REQUIRE(waitFor([&] { return browse.count() == 2; }));
    CHECK(browse.status() == QStringLiteral("2 books \u00b7 Folder and subfolders"));

    browse.setRecursive(false);
    REQUIRE(waitFor([&] { return browse.count() == 1; }));

    browse.setRecursive(true);
    browse.setWords({});
    browse.setFileType(0);
    browse.setMultipleCopies(true);
    REQUIRE(waitFor([&] { return browse.copyGroupLabels().size() == 1 && browse.count() == 2; }));
    CHECK(browse.copyGroupLabels().front() == QStringLiteral("1. sample (2)"));
    CHECK_FALSE(browse.canAddBooks());
    CHECK(browse.status() == QStringLiteral("2 books \u00b7 Group 1 of 1"));

    // Removing a card from the only group leaves no group.
    browse.hide(browse.card(0).id);
    REQUIRE(waitFor([&] { return browse.copyGroupLabels().isEmpty(); }));
    CHECK(browse.count() == 0);
    CHECK(browse.status() == QStringLiteral("No likely copies match the current filters."));
}

// Release timings on a real folder: FOLIO_MEASURE_BROWSE names it, and FOLIO_MEASURE_OUT a file for
// the numbers. Hidden: run with viewmodel_tests "[.measure-browse]".
TEST_CASE("Browse timings", "[.measure-browse]")
{
    const QString folder = environment("FOLIO_MEASURE_BROWSE");
    if (folder.isEmpty() || environment("FOLIO_TEST_PDFIUM").isEmpty()) {
        SKIP("FOLIO_MEASURE_BROWSE or FOLIO_TEST_PDFIUM is not set");
    }
    QStringList lines;
    QElapsedTimer clock;
    const QSet<QString> extensions = folio::BrowseViewModel::readableExtensions();
    for (int run = 0; run < 2; ++run) {
        clock.start();
        auto index = folio::FolderIndex::scan(folder, true, extensions);
        REQUIRE(index);
        const qint64 scan = clock.restart();
        index->matchCatalog();
        const qint64 catalog = clock.restart();
        folio::FolderFilter filter;
        filter.anyWords = QStringLiteral("the guide");
        const auto found = index->find(filter, folio::BrowseViewModel::maxBooks);
        const qint64 find = clock.restart();
        const auto groups = index->findCopyGroups({});
        const qint64 group = clock.restart();
        lines << QStringLiteral("%1 books, %2 unreadable folders: scan %3 ms, catalog %4 ms (%5 editions), find %6 ms (%7), copy groups %8 ms (%9)")
                     .arg(index->count()).arg(index->unreadableFolders()).arg(scan).arg(catalog)
                     .arg(index->catalogEditions().size()).arg(find).arg(found.count).arg(group).arg(groups.size());
    }

    const QTemporaryDir data;
    auto core = folio::core::Core::create(data.filePath(QStringLiteral("data")).toStdString(),
        environment("FOLIO_TEST_PDFIUM").toStdString(), "");
    REQUIRE(core);
    const std::shared_ptr<const folio::core::Core> shared = std::make_shared<folio::core::Core>(std::move(*core));
    auto index = folio::FolderIndex::scan(folder, true, extensions);
    REQUIRE(index);
    const QStringList six = index->find({}, 6).paths;
    folio::BrowseViewModel browse(shared);
    browse.setSample(QStringLiteral("10"));
    browse.setLinked(true);
    browse.setZoom(QStringLiteral("1"));
    QStringList order;
    QList<qint64> times;
    QObject::connect(&browse, &folio::BrowseViewModel::cardChanged, [&](int i) {
        if (!browse.card(i).loading && !order.contains(browse.card(i).name)) {
            order << browse.card(i).name;
            times << clock.elapsed();
        }
    });
    clock.start();
    browse.showBooks(six, QStringLiteral("measure"));
    REQUIRE(waitFor([&] { return order.size() == browse.count(); }, 120'000));
    for (int i = 0; i < order.size(); ++i) {
        lines << QStringLiteral("card %1 ready at %2 ms: %3").arg(i + 1).arg(times[i]).arg(order[i]);
    }
    // Redraw all six at 200%, as a zoom change does.
    QSet<std::uint64_t> ids;
    for (int i = 0; i < browse.count(); ++i) {
        ids.insert(browse.card(i).id);
    }
    browse.setVisibleCards(ids);
    clock.start();
    browse.setZoom(QStringLiteral("2"));
    REQUIRE(waitFor([&] {
        for (int i = 0; i < browse.count(); ++i) {
            if (browse.card(i).page && !browse.card(i).shown.endsWith(QStringLiteral("200%"))) {
                return false;
            }
        }
        return true;
    }, 120'000));
    lines << QStringLiteral("zoom to 200%: every page snapshot redrawn in %1 ms").arg(clock.elapsed());

    const QString text = lines.join(QLatin1Char('\n'));
    std::printf("%s\n", qPrintable(text));
    if (const QString out = environment("FOLIO_MEASURE_OUT"); !out.isEmpty()) {
        QFile file(out);
        REQUIRE(file.open(QIODevice::WriteOnly | QIODevice::Text));
        file.write(text.toUtf8());
    }
}
