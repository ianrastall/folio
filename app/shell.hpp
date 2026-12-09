#pragma once

#include <QString>

class QWidget;

namespace folio::ui {

// Opens the file's folder in File Explorer with the file selected.
void showInFolder(const QString& path);

// Windows' Open with dialog for the file, which opens it in the app chosen there without
// changing the default app. The dialog runs on a thread of its own, so Folio keeps working.
void openWithAnotherApp(const QString& path, QWidget* owner);

// Settings > Apps > Default apps at Folio's page, where Setup lists every type it reads.
void openDefaultApps();

}
