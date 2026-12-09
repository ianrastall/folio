#pragma once

#include <QString>

#include <expected>

namespace folio::services {

// Moves a file to `destination`, across volumes if need be, never replacing a file there.
// Blocks; call it off the GUI thread. Fails with a message to show.
std::expected<void, QString> moveFile(const QString& source, const QString& destination);

// Sends a file to the Recycle Bin through the Windows shell, without its dialogs. Blocks; call
// it off the GUI thread. Fails with a message to show.
std::expected<void, QString> recycleFile(const QString& path);

}
