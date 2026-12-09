#include "shell.hpp"

#include <QDesktopServices>
#include <QDir>
#include <QFileInfo>
#include <QUrl>
#include <QWidget>

#include <thread>

#include <windows.h>

#include <objbase.h>
#include <shlobj.h>

void folio::ui::showInFolder(const QString& path)
{
    const std::wstring native = QDir::toNativeSeparators(QFileInfo(path).absoluteFilePath()).toStdWString();
    if (PIDLIST_ABSOLUTE item = ILCreateFromPathW(native.c_str())) {
        const HRESULT shown = SHOpenFolderAndSelectItems(item, 0, nullptr, 0);
        ILFree(item);
        if (SUCCEEDED(shown)) {
            return;
        }
    }
    QDesktopServices::openUrl(QUrl::fromLocalFile(QFileInfo(path).absolutePath()));
}

void folio::ui::openWithAnotherApp(const QString& path, QWidget* owner)
{
    const auto window = owner ? reinterpret_cast<HWND>(owner->window()->winId()) : nullptr;
    std::wstring file = QDir::toNativeSeparators(QFileInfo(path).absoluteFilePath()).toStdWString();
    std::thread([window, file = std::move(file)] {
        const HRESULT com = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
        OPENASINFO info{};
        info.pcszFile = file.c_str();
        info.oaifInFlags = OAIF_EXEC | OAIF_HIDE_REGISTRATION;
        SHOpenWithDialog(window, &info);
        if (SUCCEEDED(com)) {
            CoUninitialize();
        }
    }).detach();
}

void folio::ui::openDefaultApps()
{
    QDesktopServices::openUrl(QUrl(QStringLiteral("ms-settings:defaultapps?registeredAppUser=Folio")));
}
