#include <folio/folder_watcher.hpp>

#include <QDir>

#include <vector>

#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

folio::services::FolderWatcher::~FolderWatcher()
{
    stop();
}

void folio::services::FolderWatcher::watch(const QStringList& folders, bool recursive)
{
    stop();
    std::vector<HANDLE> handles;
    for (const QString& folder : folders) {
        if (handles.size() == MAXIMUM_WAIT_OBJECTS - 1) {
            break;
        }
        const HANDLE handle = FindFirstChangeNotificationW(QDir::toNativeSeparators(folder).toStdWString().c_str(),
            recursive ? TRUE : FALSE, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME);
        if (handle != INVALID_HANDLE_VALUE) {
            handles.push_back(handle);
        }
    }
    if (handles.empty()) {
        return;
    }
    stopEvent_ = CreateEventW(nullptr, TRUE, FALSE, nullptr);
    handles.insert(handles.begin(), static_cast<HANDLE>(stopEvent_));
    thread_ = std::thread([this, handles] {
        for (;;) {
            const DWORD signalled =
                WaitForMultipleObjects(static_cast<DWORD>(handles.size()), handles.data(), FALSE, INFINITE);
            if (signalled == WAIT_OBJECT_0 || signalled == WAIT_FAILED) {
                break;
            }
            const DWORD index = signalled - WAIT_OBJECT_0;
            if (index < handles.size()) {
                changed_ = true;
                if (!FindNextChangeNotification(handles[index])) {
                    break;
                }
            }
        }
        for (std::size_t i = 1; i < handles.size(); ++i) {
            FindCloseChangeNotification(handles[i]);
        }
    });
}

void folio::services::FolderWatcher::stop()
{
    if (thread_.joinable()) {
        SetEvent(static_cast<HANDLE>(stopEvent_));
        thread_.join();
    }
    if (stopEvent_) {
        CloseHandle(static_cast<HANDLE>(stopEvent_));
        stopEvent_ = nullptr;
    }
    changed_ = false;
}
