#pragma once

#include <QColor>
#include <QImage>
#include <QRectF>
#include <QSizeF>
#include <QString>

#include <functional>
#include <map>
#include <memory>
#include <optional>
#include <string>
#include <vector>

namespace folio {

// How reflowable text is set. Text and link colors come from the theme.
struct ReadingStyle {
    static constexpr int defaultTextSize = 16;
    static const std::vector<int>& textSizes(); // 12 to 36
    static constexpr double lineHeight = 1.625;

    int textSize = defaultTextSize; // pixels at 100% display scale
    QString font = QStringLiteral("book"); // "book" keeps the book's fonts; "serif" and "sans" replace them
    bool twoPages = true; // two columns when the view is wide enough
    QColor text;
    QColor link;

    friend bool operator==(const ReadingStyle&, const ReadingStyle&) = default;
};

// Where the columns of text sit in the view, as Jupiter Folio's reader page placed them: columns at
// most 38 em wide, two side by side when asked for and there is room, a gap of 3 em between them.
struct ScreenGeometry {
    static constexpr double padding = 32; // above and below the text

    QSizeF view;
    int columns = 1;
    double column = 1; // width of a column of text
    double gap = 0;    // between columns; half of it on each outer side
    double left = 0;   // where the first column's box starts

    [[nodiscard]] static ScreenGeometry compute(QSizeF view, const ReadingStyle& style);
    [[nodiscard]] double pageHeight() const { return std::max(1.0, view.height() - 2 * padding); }
    // Where column `i` of a screen starts in the view.
    [[nodiscard]] QPointF columnOrigin(int i) const { return {left + i * (column + gap) + gap / 2, padding}; }

    friend bool operator==(const ScreenGeometry&, const ScreenGeometry&) = default;
};

// A link in a document: to another place in the book, or out of it.
struct Link {
    bool external = false;
    std::string target;   // a path in the book, or the URL
    std::string fragment; // the id in the target document, or empty
};

// A word or a space laid out on a screen, in view coordinates.
struct TextRun {
    QRectF rect;
    QString text;
    int link = -1; // index into ChapterLayout::links()
    bool space = false;
};

// A search match on a screen, in view coordinates.
struct ScreenMatch {
    int ordinal = 0;
    std::vector<QRectF> rects;
};

// One document of a reflowable book laid out with litehtml and broken into columns of the page
// height, between lines. Not thread-safe: build and use it on one thread.
class ChapterLayout {
public:
    // A file of the book by its path, or nullopt.
    using ReadResource = std::function<std::optional<std::string>(const std::string& path)>;

    ChapterLayout(std::string path, std::string markup, ReadResource read, ReadingStyle style,
        ScreenGeometry geometry);
    ~ChapterLayout();
    ChapterLayout(const ChapterLayout&) = delete;
    ChapterLayout& operator=(const ChapterLayout&) = delete;

    [[nodiscard]] const std::string& path() const noexcept { return path_; }
    [[nodiscard]] const ReadingStyle& style() const noexcept { return style_; }
    [[nodiscard]] const ScreenGeometry& geometry() const noexcept { return geometry_; }
    [[nodiscard]] int columnCount() const { return static_cast<int>(breaks_.size()) - 1; }
    [[nodiscard]] int screenCount() const;
    [[nodiscard]] const std::vector<Link>& links() const noexcept { return links_; }

    // The screen holding the element with this id (or name), or nullopt.
    [[nodiscard]] std::optional<int> screenOfAnchor(const std::string& id) const;

    // Finds the matches of a search the way the core numbers them (folio_core::textsearch).
    void setSearch(const QString& query, bool matchCase, bool wholeWord);
    [[nodiscard]] int matchCount() const { return static_cast<int>(matches_.size()); }
    [[nodiscard]] std::optional<int> screenOfMatch(int ordinal) const;

    // The screen drawn on a transparent image the size of the view.
    [[nodiscard]] QImage render(int screen, double devicePixelRatio) const;
    [[nodiscard]] std::vector<TextRun> runs(int screen) const;
    [[nodiscard]] std::vector<ScreenMatch> matches(int screen) const;
    // The document's text, as the core reads it for search (for tests).
    [[nodiscard]] QString normalizedText() const;

    // Rewrites markup that browsers accept but an HTML parser reads differently: self-closing
    // non-void elements (<title/>, <div/>) and SVG wrappers around a cover image.
    [[nodiscard]] static std::string repairMarkup(std::string markup);
    // Resolves a reference in the document at `base` to a path in the book, without a fragment.
    [[nodiscard]] static std::string resolvePath(const std::string& base, const std::string& reference);

private:
    struct Run {
        QRectF rect; // document coordinates; empty when not shown
        QString text;
        int link = -1;
        bool space = false;
        const void* block = nullptr; // the nearest block ancestor
        const void* font = nullptr;
    };
    struct Match {
        int ordinal = 0;
        std::vector<QRectF> rects; // document coordinates
    };
    class Container;

    void collect();
    void paginate();
    [[nodiscard]] int columnOf(double y) const;
    [[nodiscard]] QRectF toView(const QRectF& rect, int screen) const;

    std::string path_;
    ReadingStyle style_;
    ScreenGeometry geometry_;
    std::unique_ptr<Container> container_;
    std::shared_ptr<void> document_; // litehtml::document
    std::vector<Run> runs_;
    std::vector<QRectF> images_;
    std::vector<Link> links_;
    std::map<std::string, double> anchors_;
    std::vector<double> breaks_; // column c is document y [breaks_[c], breaks_[c + 1])
    std::vector<Match> matches_;
};

}
