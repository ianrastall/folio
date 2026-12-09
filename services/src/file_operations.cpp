#include <folio/file_operations.hpp>

#include <QDir>

#include <thread>

#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>

#include <shlobj.h>
#include <shobjidl.h>

namespace {

std::wstring native(const QString& path)
{
    return QDir::toNativeSeparators(path).toStdWString();
}

bool exists(const std::wstring& path)
{
    return GetFileAttributesW(path.c_str()) != INVALID_FILE_ATTRIBUTES;
}

QString systemMessage(DWORD error)
{
    wchar_t* text = nullptr;
    const DWORD size = FormatMessageW(
        FORMAT_MESSAGE_ALLOCATE_BUFFER | FORMAT_MESSAGE_FROM_SYSTEM | FORMAT_MESSAGE_IGNORE_INSERTS, nullptr, error, 0,
        reinterpret_cast<wchar_t*>(&text), 0, nullptr);
    QString message = size ? QString::fromWCharArray(text, size).trimmed() : QStringLiteral("Windows error %1.").arg(error);
    LocalFree(text);
    return message;
}

// The file must still be a file: the path may have been replaced by a folder.
std::expected<void, QString> requireFile(const std::wstring& path)
{
    const DWORD attributes = GetFileAttributesW(path.c_str());
    if (attributes == INVALID_FILE_ATTRIBUTES) {
        return std::unexpected(systemMessage(GetLastError()));
    }
    if (attributes & FILE_ATTRIBUTE_DIRECTORY) {
        return std::unexpected(QStringLiteral("That path now points to a folder."));
    }
    return {};
}

std::expected<void, QString> recycle(const std::wstring& path)
{
    const QString failed = QStringLiteral("Windows could not send this file to the Recycle Bin.");
    IShellItem* item = nullptr;
    if (FAILED(SHCreateItemFromParsingName(path.c_str(), nullptr, IID_PPV_ARGS(&item)))) {
        return std::unexpected(failed);
    }
    IFileOperation* operation = nullptr;
    HRESULT result = CoCreateInstance(CLSID_FileOperation, nullptr, CLSCTX_ALL, IID_PPV_ARGS(&operation));
    if (SUCCEEDED(result)) {
        result = operation->SetOperationFlags(
            FOF_SILENT | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_NORECURSION | FOFX_RECYCLEONDELETE | FOFX_EARLYFAILURE);
    }
    if (SUCCEEDED(result)) {
        result = operation->DeleteItem(item, nullptr);
    }
    if (SUCCEEDED(result)) {
        result = operation->PerformOperations();
    }
    BOOL aborted = FALSE;
    if (SUCCEEDED(result)) {
        result = operation->GetAnyOperationsAborted(&aborted);
    }
    if (operation) {
        operation->Release();
    }
    item->Release();
    if (FAILED(result) || aborted || exists(path)) {
        return std::unexpected(failed);
    }
    return {};
}

}

std::expected<void, QString> folio::services::moveFile(const QString& source, const QString& destination)
{
    const std::wstring from = native(source);
    const std::wstring to = native(destination);
    if (auto file = requireFile(from); !file) {
        return file;
    }
    if (!MoveFileExW(from.c_str(), to.c_str(), MOVEFILE_COPY_ALLOWED)) {
        const DWORD error = GetLastError();
        if (error == ERROR_FILE_EXISTS || error == ERROR_ALREADY_EXISTS) {
            return std::unexpected(QStringLiteral("A file is already present at %1. The original is still in its folder.")
                    .arg(QDir::toNativeSeparators(destination)));
        }
        return std::unexpected(systemMessage(error));
    }
    // Windows can leave the source behind after copying across volumes.
    if (exists(from)) {
        return std::unexpected(QStringLiteral("The destination copy was created, but the original file is still in its folder."));
    }
    return {};
}

std::expected<void, QString> folio::services::recycleFile(const QString& path)
{
    const std::wstring file = native(path);
    if (auto checked = requireFile(file); !checked) {
        return checked;
    }
    // The shell's file operation needs a single-threaded apartment of its own.
    std::expected<void, QString> result;
    std::thread([&] {
        if (FAILED(CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE))) {
            result = std::unexpected(QStringLiteral("Windows could not send this file to the Recycle Bin."));
            return;
        }
        result = recycle(file);
        CoUninitialize();
    }).join();
    return result;
}
