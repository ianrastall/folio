#pragma once

#include <QStringList>

#include <atomic>
#include <memory>
#include <thread>

namespace folio::services {

// Notices files and folders added, removed or renamed in some folders, as Windows reports them.
// The owner asks changed() on a timer, so a burst of changes leads to one rescan.
class FolderWatcher {
public:
    FolderWatcher() = default;
    ~FolderWatcher();
    FolderWatcher(const FolderWatcher&) = delete;
    FolderWatcher& operator=(const FolderWatcher&) = delete;

    // Watches these folders (and their subfolders when `recursive`), replacing any before.
    // Folders that do not exist are skipped. Windows allows 63 folders to one watcher.
    void watch(const QStringList& folders, bool recursive);
    void stop();
    // Whether anything changed since the last call.
    [[nodiscard]] bool changed() noexcept { return changed_.exchange(false); }

private:
    std::atomic<bool> changed_ = false;
    void* stopEvent_ = nullptr;
    std::thread thread_;
};

}
