#include <folio/core_host.hpp>
#include <folio/workers.hpp>

#include <QCoreApplication>
#include <QDir>
#include <QSettings>
#include <QStandardPaths>

namespace {

std::string utf8(const QString& text)
{
    const QByteArray bytes = text.toUtf8();
    return {bytes.constData(), static_cast<std::size_t>(bytes.size())};
}

std::filesystem::path path(const QString& text)
{
    return std::filesystem::path(text.toStdWString());
}

}

folio::CoreHost::Paths folio::CoreHost::defaultPaths()
{
    const QString local = QStandardPaths::writableLocation(QStandardPaths::GenericDataLocation);
    const QDir app(QCoreApplication::applicationDirPath());
    return {
        QStandardPaths::writableLocation(QStandardPaths::AppLocalDataLocation),
        local.isEmpty() ? QString() : QDir(local).filePath(QStringLiteral("folio")),
        app.filePath(QStringLiteral("pdfium.dll")),
        app.filePath(QStringLiteral("tesseract")),
    };
}

folio::CoreHost::CoreHost(Paths paths, QObject* parent)
    : QObject(parent)
    , paths_(std::move(paths))
    , worker_(std::make_unique<TaskQueue>())
{
}

folio::CoreHost::~CoreHost() = default;

void folio::CoreHost::start()
{
    worker_->submit([this, paths = paths_](std::stop_token) {
        JupiterImport imported;
        if (!paths.jupiterDir.isEmpty()) {
            QSettings settings;
            imported = importJupiterData(path(paths.jupiterDir), path(paths.dataDir), settings);
        }
        QDir().mkpath(paths.dataDir);
        auto created = core::Core::create(utf8(paths.dataDir), utf8(paths.pdfium), utf8(paths.tesseract));
        std::shared_ptr<const core::Core> core;
        QString message;
        if (created) {
            core = std::make_shared<const core::Core>(std::move(*created));
        } else {
            message = QString::fromStdString(created.error().message);
        }
        post(this, [this, imported, core, message] {
            import_ = imported;
            if (!core) {
                emit failed(message);
                return;
            }
            core_ = core;
            emit ready();
        });
    });
}
