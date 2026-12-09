#pragma once

#include <folio/core.hpp>
#include <folio/jupiter_import.hpp>

#include <QObject>
#include <QString>

#include <memory>

namespace folio {

class TaskQueue;

// Owns the one core of the process. Starting imports Jupiter Folio's data once and creates the
// core on a worker, so the window shows before the library loads.
class CoreHost final : public QObject {
    Q_OBJECT

public:
    struct Paths {
        QString dataDir;    // the library and OCR readings
        QString jupiterDir; // Jupiter Folio's data, imported once; empty to skip
        QString pdfium;     // pdfium.dll
        QString tesseract;  // the bundled Tesseract folder, or empty
    };

    // %LOCALAPPDATA%\Titania\Folio, %LOCALAPPDATA%\folio and the files beside the executable.
    [[nodiscard]] static Paths defaultPaths();

    explicit CoreHost(Paths paths, QObject* parent = nullptr);
    ~CoreHost() override;

    void start();

    [[nodiscard]] bool isReady() const noexcept { return core_ != nullptr; }
    [[nodiscard]] std::shared_ptr<const core::Core> core() const noexcept { return core_; }
    [[nodiscard]] const Paths& paths() const noexcept { return paths_; }
    [[nodiscard]] const JupiterImport& jupiterImport() const noexcept { return import_; }

signals:
    void ready();
    void failed(const QString& message);

private:
    Paths paths_;
    JupiterImport import_;
    std::shared_ptr<const core::Core> core_;
    std::unique_ptr<TaskQueue> worker_;
};

}
