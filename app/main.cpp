#include "main_window.hpp"
#include "single_instance.hpp"

#include <folio/main_view_model.hpp>

#include <titania/application.hpp>

#include <QApplication>
#include <QCommandLineParser>
#include <QDir>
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
    QObject::connect(&instance, &folio::ui::SingleInstance::filesReceived, &window, [&](const QStringList& received) {
        viewModel.open(received);
        window.present();
    });
    window.show();
    viewModel.open(files);
    viewModel.start();
    if (smoke) {
        // Without fixtures the test checks the window; with them it also opens a PDF and waits
        // for pages to be drawn, saving a picture of the window to FOLIO_SMOKE_GRAB if set.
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
            viewModel.open({QDir(fixtures).filePath(QStringLiteral("long.pdf"))});
            auto* poll = new QTimer(&window);
            auto* clock = new QElapsedTimer;
            clock->start();
            QObject::connect(poll, &QTimer::timeout, &window, [&, poll, clock] {
                const bool drawn = window.drawnPages() >= 2;
                if (!drawn && clock->elapsed() < 20'000) {
                    return;
                }
                poll->stop();
                std::printf("Opened long.pdf and drew its first pages in %lld ms\n",
                    static_cast<long long>(clock->elapsed()));
                std::fflush(stdout);
                if (const QString grab = qEnvironmentVariable("FOLIO_SMOKE_GRAB"); !grab.isEmpty()) {
                    window.grab().save(grab);
                }
                delete clock;
                app.exit(drawn ? 0 : 1);
            });
            poll->start(50);
        });
    }
    return app.exec();
}
