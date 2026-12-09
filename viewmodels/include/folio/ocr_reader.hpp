#pragma once

#include <folio/core.hpp>

#include <QObject>
#include <QString>
#include <QTimer>

#include <memory>
#include <optional>
#include <set>

namespace folio {

class DetachedQueue;

// Reads the text of a paged book's pages by OCR in the background, one page at a time: the page
// being read and the ones around it once the reader settles on a place, or every page when asked
// to read them all. The core skips pages with text of their own and keeps what it reads, so a
// page is read once whatever opens it. A port of Jupiter Folio's OcrReader.
class OcrReader final : public QObject {
    Q_OBJECT

public:
    OcrReader(std::shared_ptr<const core::Core> core, std::uint64_t id, int pageCount, QObject* parent = nullptr);
    ~OcrReader() override;

    // Read the pages around the reader as they settle (Settings).
    void setAutomatic(bool on);
    [[nodiscard]] bool automatic() const noexcept { return automatic_; }
    // The reader is at `page`: read it and the pages around it once it settles there.
    void near(int page);
    // Starts or stops reading every page, from the reader's place on.
    void setReadingAll(bool on);
    [[nodiscard]] bool readingAll() const noexcept { return readingAll_; }
    // No OCR engine can run, so nothing more is read.
    [[nodiscard]] bool stopped() const noexcept { return stopped_; }
    // Pages done: read, or found to have text of their own.
    [[nodiscard]] int done() const noexcept { return static_cast<int>(done_.size()); }
    [[nodiscard]] int pageCount() const noexcept { return pageCount_; }
    // A page being read now.
    [[nodiscard]] std::optional<int> reading() const noexcept { return reading_; }
    // What the status bar says while pages are read, or empty.
    [[nodiscard]] QString status() const;
    // Reads nothing more: the book is closing. A page being read finishes on its own.
    void close();

    // How long the reader must stay on a page before reading starts, so turning pages quickly
    // reads nothing.
    static constexpr int settleMs = 800;

signals:
    // Reading started or ended on a page, or every page has been read.
    void changed();
    // Said once, when no OCR engine can run, with the reason.
    void unavailable(const QString& message);
    // A page had words read from it.
    void pageRead(int page);

private:
    [[nodiscard]] std::optional<int> nextPage();
    void run();
    void finished(int page, core::Result<core::OcrOutcome> result);

    std::shared_ptr<const core::Core> core_;
    std::uint64_t id_;
    int pageCount_;
    QTimer settle_;
    std::set<int> done_;
    int near_ = 0;
    bool automatic_ = true;
    bool readingAll_ = false;
    bool stopped_ = false;
    bool closed_ = false;
    std::optional<int> reading_;
    std::unique_ptr<DetachedQueue> queue_;
};

}
