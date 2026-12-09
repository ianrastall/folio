#include <folio/jupiter_import.hpp>

#include <QFile>
#include <QJsonArray>
#include <QJsonDocument>
#include <QJsonObject>
#include <QSettings>

#include <system_error>

namespace fs = std::filesystem;

namespace {

QString describe(const fs::path& path, const std::error_code& error)
{
    return QStringLiteral("%1: %2").arg(QString::fromStdWString(path.wstring()), QString::fromStdString(error.message()));
}

// Copies regular files under `from` into `to`, keeping existing files. Returns the count copied.
int copyTree(const fs::path& from, const fs::path& to, QString& problem)
{
    int copied = 0;
    std::error_code error;
    fs::recursive_directory_iterator it(from, fs::directory_options::skip_permission_denied, error);
    for (const fs::recursive_directory_iterator end; !error && it != end; it.increment(error)) {
        if (!it->is_regular_file(error)) {
            continue;
        }
        const fs::path target = to / fs::relative(it->path(), from, error);
        if (error || fs::exists(target, error)) {
            continue;
        }
        fs::create_directories(target.parent_path(), error);
        if (!error && fs::copy_file(it->path(), target, error)) {
            ++copied;
        }
        if (error && problem.isEmpty()) {
            problem = describe(it->path(), error);
        }
        error.clear();
    }
    if (error && problem.isEmpty()) {
        problem = describe(from, error);
    }
    return copied;
}

void readUiSettings(const QJsonObject& ui, QSettings& settings)
{
    using namespace folio;
    QStringList open;
    for (const auto& path : ui.value(QStringLiteral("OpenBooks")).toArray()) {
        if (const QString text = path.toString(); !text.isEmpty()) {
            open.append(text);
        }
    }
    if (open.isEmpty()) {
        if (const QString last = ui.value(QStringLiteral("LastBook")).toString(); !last.isEmpty()) {
            open.append(last);
        }
    }
    if (!open.isEmpty()) {
        settings.setValue(keys::openBooks, open);
        const QString active = ui.value(QStringLiteral("ActiveBook")).toString();
        settings.setValue(keys::activeBook, active.isEmpty() ? open.front() : active);
    }
    const auto copyBool = [&](const char* from, const char* to) {
        if (const auto value = ui.value(QLatin1StringView(from)); value.isBool()) {
            settings.setValue(to, value.toBool());
        }
    };
    const auto copyString = [&](const char* from, const char* to) {
        if (const auto value = ui.value(QLatin1StringView(from)); value.isString() && !value.toString().isEmpty()) {
            settings.setValue(to, value.toString());
        }
    };
    copyBool("ReopenLastBook", keys::reopenBooks);
    copyBool("ReadScannedText", keys::readScannedText);
    copyBool("TwoPages", keys::reflowableTwoPages);
    copyString("Font", keys::font);
    copyString("BrowseSample", keys::browseSample);
    copyString("BrowseZoom", keys::browseZoom);
    copyString("ExportType", keys::exportType);
    if (const auto size = ui.value(QStringLiteral("TextSize")); size.isDouble()) {
        settings.setValue(keys::textSize, size.toInt());
    }
    QStringList folders;
    for (const auto& folder : ui.value(QStringLiteral("WatchFolders")).toArray()) {
        if (const QString text = folder.toString(); !text.isEmpty()) {
            folders.append(text);
        }
    }
    if (!folders.isEmpty()) {
        settings.setValue(keys::watchFolders, folders);
    }
}

}

folio::JupiterImport folio::importJupiterData(const fs::path& jupiterDir, const fs::path& dataDir, QSettings& settings)
{
    JupiterImport result;
    if (settings.value(keys::jupiterImported).toBool()) {
        return result;
    }
    std::error_code error;
    if (!fs::is_directory(jupiterDir, error)) {
        settings.setValue(keys::jupiterImported, true);
        return result;
    }
    result.ran = true;
    fs::create_directories(dataDir, error);

    const fs::path library = jupiterDir / "library.json";
    const fs::path ownLibrary = dataDir / "library.json";
    if (fs::is_regular_file(library, error) && !fs::exists(ownLibrary, error)) {
        // Through a temporary name, so a failed copy never leaves half a library.
        const fs::path temporary = dataDir / "library.json.import";
        fs::copy_file(library, temporary, fs::copy_options::overwrite_existing, error);
        if (!error) {
            fs::rename(temporary, ownLibrary, error);
        }
        if (error) {
            result.problem = describe(library, error);
            fs::remove(temporary, error);
        } else {
            result.library = true;
        }
    }

    if (const fs::path ocr = jupiterDir / "ocr"; fs::is_directory(ocr, error)) {
        result.ocrPages = copyTree(ocr, dataDir / "ocr", result.problem);
    }

    QFile ui(QString::fromStdWString((jupiterDir / "ui.json").wstring()));
    if (ui.open(QIODevice::ReadOnly)) {
        QJsonParseError parseError;
        const QJsonDocument document = QJsonDocument::fromJson(ui.readAll(), &parseError);
        if (document.isObject()) {
            readUiSettings(document.object(), settings);
            result.settings = true;
        } else if (result.problem.isEmpty()) {
            result.problem = QStringLiteral("ui.json: %1").arg(parseError.errorString());
        }
    }
    settings.setValue(keys::jupiterImported, true);
    settings.sync();
    return result;
}
