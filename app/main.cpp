#include "browse_window.hpp"
#include "main_window.hpp"
#include "single_instance.hpp"

#include <folio/main_view_model.hpp>

#include <titania/application.hpp>

#include <QApplication>
#include <QCommandLineParser>
#include <QDir>
#include <QFileInfo>
#include <QElapsedTimer>
#include <QSettings>
#include <QTemporaryDir>
#include <QTimer>

#include <cstdio>

int main(int argc, char* argv[])
{
    const titania::AppIdentity identity{
        QStringLiteral("Folio"),
        QStringLiteral("Titania.Folio"),
        folio::MainViewModel::applicationVersion(),
        QStringLiteral("MIT"),
    };
    titania::prepareProcess(identity);
    QApplication app(argc, argv);

    // The smoke test keeps its settings and library in a folder of its own, never the reader's.
    const bool smoke = QCoreApplication::arguments().contains(QStringLiteral("--smoke-test"));
    QTemporaryDir scratch;
    if (smoke) {
        QSettings::setDefaultFormat(QSettings::IniFormat);
        QSettings::setPath(QSettings::IniFormat, QSettings::UserScope, scratch.path());
    }
    titania::initialize(app, identity);

    QCommandLineParser arguments;
    arguments.setApplicationDescription(QStringLiteral("Reads books."));
    arguments.addHelpOption();
    arguments.addVersionOption();
    arguments.addPositionalArgument(QStringLiteral("files"), QStringLiteral("Books to open."), QStringLiteral("[files...]"));
    QCommandLineOption smokeTest(QStringLiteral("smoke-test"));
    smokeTest.setFlags(QCommandLineOption::HiddenFromHelp);
    arguments.addOption(smokeTest);
    arguments.process(app);
    const QStringList files = arguments.positionalArguments();

    folio::ui::SingleInstance instance;
    if (!smoke && !instance.claim(files)) {
        return 0;
    }

    folio::CoreHost::Paths paths = folio::CoreHost::defaultPaths();
    if (smoke) {
        paths.dataDir = scratch.filePath(QStringLiteral("data"));
        paths.jupiterDir.clear();
    }
    folio::MainViewModel viewModel(paths);
    folio::ui::MainWindow window(viewModel);
    if (smoke) {
        QObject::connect(&viewModel, &folio::MainViewModel::openFailed, &window,
            [](const QString& path, const folio::BookViewModel::Problem& problem) {
                std::printf("Could not open %s: %s\n",qPrintable(QFileInfo(path).fileName()), qPrintable(problem.message));
                std::fflush(stdout);
            });
    }
    QObject::connect(&instance, &folio::ui::SingleInstance::filesReceived, &window, [&](const QStringList& received) {
        viewModel.open(received);
        window.present();
    });
    window.show();
    viewModel.open(files);
    viewModel.start();
    if (smoke) {
        // Without fixtures the test checks the window; with them it also opens a PDF and waits
        // for pages to be drawn, then an EPUB (FOLIO_SMOKE_EPUB, or the fixture) and waits for its
        // first screen, saving pictures of the window to FOLIO_SMOKE_GRAB and FOLIO_SMOKE_GRAB_EPUB.
        const QString fixtures = qEnvironmentVariable("FOLIO_FIXTURES");
        QTimer::singleShot(0, &app, [&, fixtures] {
            if (!window.smokeTest()) {
                app.exit(1);
                return;
            }
            if (fixtures.isEmpty()) {
                app.exit(0);
                return;
            }
            // FOLIO_SMOKE_PAGED: another paged book to open first, for timings.
            QString paged = qEnvironmentVariable("FOLIO_SMOKE_PAGED");
            if (paged.isEmpty()) {
                paged = QDir(fixtures).filePath(QStringLiteral("long.pdf"));
            }
            viewModel.open({paged});
            auto* poll = new QTimer(&window);
            auto* clock = new QElapsedTimer;
            clock->start();
            QObject::connect(poll, &QTimer::timeout, &window, [&, poll, clock, fixtures, paged] {
                const bool drawn = window.drawnPages() >= 2;
                if (!drawn && clock->elapsed() < 20'000) {
                    return;
                }
                poll->stop();
                std::printf("Opened %s and drew its first pages in %lld ms\n", qPrintable(QFileInfo(paged).fileName()),
                    static_cast<long long>(clock->elapsed()));
                std::fflush(stdout);
                if (const QString grab = qEnvironmentVariable("FOLIO_SMOKE_GRAB"); !grab.isEmpty()) {
                    window.grab().save(grab);
                }
                if (!drawn) {
                    delete clock;
                    app.exit(1);
                    return;
                }
                QString epub = qEnvironmentVariable("FOLIO_SMOKE_EPUB");
                if (epub.isEmpty()) {
                    epub = QDir(fixtures).filePath(QStringLiteral("sample.epub"));
                }
                viewModel.open({epub});
                clock->restart();
                auto* wait = new QTimer(&window);
                QObject::connect(wait, &QTimer::timeout, &window, [&, wait, clock, epub] {
                    const bool shown = window.reflowableShown();
                    if (!shown && clock->elapsed() < 20'000) {
                        return;
                    }
                    wait->stop();
                    std::printf("Opened %s and showed its first screen in %lld ms\n",
                        qPrintable(QFileInfo(epub).fileName()), static_cast<long long>(clock->elapsed()));
                    std::fflush(stdout);
                    if (const QString grab = qEnvironmentVariable("FOLIO_SMOKE_GRAB_EPUB"); !grab.isEmpty()) {
                        window.grab().save(grab);
                    }
                    if (!shown) {
                        delete clock;
                        app.exit(1);
                        return;
                    }
                    // Browse: three books side by side, each with its sample drawn.
                    const QDir books(fixtures);
                    folio::ui::BrowseWindow* browse = window.browseBooks({books.filePath(QStringLiteral("long.pdf")),
                        books.filePath(QStringLiteral("sample.pdf")), books.filePath(QStringLiteral("sample.epub"))},
                        QStringLiteral("smoke test"));
                    clock->restart();
                    auto* compare = new QTimer(&window);
                    QObject::connect(compare, &QTimer::timeout, &window, [&, compare, clock, browse] {
                        const bool drawn = browse && browse->drawnCards() >= 3;
                        if (!drawn && clock->elapsed() < 20'000) {
                            return;
                        }
                        compare->stop();
                        std::printf("Browse drew three books in %lld ms\n", static_cast<long long>(clock->elapsed()));
                        std::fflush(stdout);
                        if (const QString grab = qEnvironmentVariable("FOLIO_SMOKE_GRAB_BROWSE"); !grab.isEmpty() && browse) {
                            browse->grab().save(grab);
                        }
                        // FOLIO_SMOKE_BROWSE_FOLDER: time building the most cards Browse shows.
                        if (const QString many = qEnvironmentVariable("FOLIO_SMOKE_BROWSE_FOLDER"); drawn && !many.isEmpty()) {
                            auto index = folio::FolderIndex::scan(many, true, folio::BrowseViewModel::readableExtensions());
                            const QStringList paths = index ? index->find({}, folio::BrowseViewModel::maxBooks).paths : QStringList();
                            clock->restart();
                            window.browseBooks(paths, QStringLiteral("smoke test"));
                            const qint64 built = clock->elapsed();
                            QCoreApplication::processEvents();
                            std::printf("Browse built %lld cards in %lld ms, laid out in %lld ms\n",
                                static_cast<long long>(paths.size()), static_cast<long long>(built),
                                static_cast<long long>(clock->elapsed() - built));
                            std::fflush(stdout);
                        }
                        delete clock;
                        app.exit(drawn ? 0 : 1);
                    });
                    compare->start(20);
                });
                wait->start(20);
            });
            poll->start(50);
        });
    }
    return app.exec();
}
