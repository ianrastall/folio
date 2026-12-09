#pragma once

#include <QString>
#include <QStringList>

#include <filesystem>

class QSettings;

namespace folio {

// What the one-time import from Jupiter Folio did.
struct JupiterImport {
    bool ran = false;             // false when it had already run, or Jupiter left nothing
    bool library = false;         // library.json (recent books and positions) was copied
    int ocrPages = 0;             // OCR readings copied
    bool settings = false;        // ui.json was read into QSettings
    QString problem;              // what could not be imported, or empty
};

// Copies Jupiter Folio's library.json and OCR readings from `jupiterDir` (%LOCALAPPDATA%\folio)
// into `dataDir`, without replacing anything already there, and reads its ui.json into
// `settings`. Runs once: `settings` records that it ran. Touches the disk, so call it off the GUI
// thread, before the core opens `dataDir`.
JupiterImport importJupiterData(const std::filesystem::path& jupiterDir, const std::filesystem::path& dataDir,
    QSettings& settings);

// QSettings keys shared by the view models and the app.
namespace keys {
inline constexpr auto jupiterImported = "import/jupiter";
inline constexpr auto openBooks = "session/openBooks";
inline constexpr auto activeBook = "session/activeBook";
inline constexpr auto reopenBooks = "reading/reopenBooks";
inline constexpr auto readScannedText = "ocr/readScannedText";
inline constexpr auto textSize = "reflowable/textSize";
inline constexpr auto font = "reflowable/font";
inline constexpr auto reflowableTwoPages = "reflowable/twoPages";
inline constexpr auto browseSample = "browse/sample";
inline constexpr auto browseZoom = "browse/zoom";
inline constexpr auto watchFolders = "browse/watchFolders";
inline constexpr auto exportType = "export/type";
}

}
