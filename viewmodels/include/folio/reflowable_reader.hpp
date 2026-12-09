#pragma once

#include <folio/chapter_layout.hpp>
#include <folio/core.hpp>

#include <QImage>
#include <QObject>
#include <QSizeF>
#include <QString>

#include <memory>
#include <string>
#include <vector>

namespace folio {

class LatestJob;

// Reads a reflowable book one screen at a time: lays its documents out on a worker with
// ChapterLayout and hands back each screen as a picture, with its words for selection and links.
class ReflowableReader final : public QObject {
    Q_OBJECT

public:
    // Where to go in a document of the reading order.
    struct Target {
        enum class Kind { Fraction, Screen, Anchor, End, Match };
        Kind kind = Kind::Fraction;
        double fraction = 0;
        int screen = 0;
        std::string anchor;
        int ordinal = 0;

        static Target atFraction(double f) { return {Kind::Fraction, f, 0, {}, 0}; }
        static Target atScreen(int s) { return {Kind::Screen, 0, s, {}, 0}; }
        static Target atAnchor(std::string id) { return {Kind::Anchor, 0, 0, std::move(id), 0}; }
        static Target atEnd() { return {Kind::End, 0, 0, {}, 0}; }
        static Target atMatch(int ordinal) { return {Kind::Match, 0, 0, {}, ordinal}; }
    };

    ReflowableReader(std::shared_ptr<const core::Core> core, std::uint64_t id, std::vector<core::SpineItem> spine,
        QObject* parent = nullptr);
    ~ReflowableReader() override;

    // The view's size and pixel density; the first call shows the starting place.
    void setView(QSizeF size, double devicePixelRatio);
    void setReadingStyle(const ReadingStyle& style);
    [[nodiscard]] const ReadingStyle& style() const noexcept { return style_; }
    // Where to start, before the view is known.
    void setStart(int index, double fraction);

    void goTo(int index, Target target);
    // A path in the book (from a link or the table of contents) and an id in it.
    bool goToPath(const std::string& path, const std::string& fragment);
    void nextScreen();
    void previousScreen();
    void nextSection();
    void previousSection();
    void goToStart();
    void goToEnd();
    // Follows a link of the screen shown: within the book, or out of it (externalLink).
    void followLink(int link);

    // Marks a search's matches; an empty query removes the marks.
    void setSearch(const QString& query, bool matchCase, bool wholeWord);
    void setCurrentMatch(int index, int ordinal);
    [[nodiscard]] int currentMatchOrdinal() const;

    [[nodiscard]] bool isShown() const noexcept { return shown_; }
    [[nodiscard]] int index() const noexcept { return index_; }
    [[nodiscard]] int screen() const noexcept { return screen_; }
    [[nodiscard]] int screenCount() const noexcept { return screenCount_; }
    [[nodiscard]] int sectionCount() const noexcept { return static_cast<int>(spine_.size()); }
    [[nodiscard]] const QImage& image() const noexcept { return image_; }
    [[nodiscard]] const std::vector<TextRun>& runs() const noexcept { return runs_; }
    [[nodiscard]] const std::vector<ScreenMatch>& matches() const noexcept { return matches_; }
    [[nodiscard]] const std::vector<Link>& links() const noexcept { return links_; }
    [[nodiscard]] const ScreenGeometry& geometry() const noexcept { return geometry_; }
    // The place to save: the screen as a fraction of the document, and of the whole book.
    [[nodiscard]] double fraction() const;
    [[nodiscard]] double progress() const;
    // "Page 3 of 12 · Section 4 of 20".
    [[nodiscard]] QString location() const;

signals:
    void shown();
    void problem(const QString& message);
    void externalLink(const QString& url);

private:
    struct Engine;
    struct Result;
    // keepPlace: a new layout of the same place, which keeps the place as it was, so that
    // changing the text size and changing it back returns to the same screen.
    void request(int index, Target target, bool keepPlace = false);
    void received(Result result);

    std::shared_ptr<const core::Core> core_;
    std::uint64_t id_;
    std::vector<core::SpineItem> spine_;
    std::vector<double> before_; // bytes of the reading order before each document
    double total_ = 1;
    std::shared_ptr<Engine> engine_;
    std::unique_ptr<LatestJob> worker_;

    ReadingStyle style_;
    QSizeF view_;
    double ratio_ = 1;
    ScreenGeometry geometry_;
    QString query_;
    bool matchCase_ = false;
    bool wholeWord_ = false;
    int currentMatchIndex_ = -1;
    int currentMatchOrdinal_ = -1;

    bool shown_ = false;
    int index_ = 0;
    int screen_ = 0;
    int screenCount_ = 1;
    double startFraction_ = 0;
    double place_ = 0; // where the reader is, as a fraction of the document
    std::uint64_t generation_ = 0;
    QImage image_;
    std::vector<TextRun> runs_;
    std::vector<ScreenMatch> matches_;
    std::vector<Link> links_;
};

}
