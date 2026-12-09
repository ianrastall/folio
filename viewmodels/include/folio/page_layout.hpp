#pragma once

#include <QRectF>
#include <QSizeF>

#include <vector>

namespace folio {

// Where the pages of a paged book sit in one continuous column, in device-independent pixels.
//
// Pages are laid out in rows: one page each, or with two pages the cover alone and then portrait
// pages in pairs, a landscape page (a spread) on a row of its own. Fit width and fit page size each
// page on its own, so a book mixing sizes shows every page at the width or whole; a set zoom is the
// same for every page. Actual size shows pages at 100%, or fitted when that would not show them
// whole, one row per screen ("snapped"): each row gets a slot the height of the view.
class PageLayout {
public:
    static constexpr double fitWidth = 0;
    static constexpr double fitPage = -1;
    static constexpr double actualSize = -2;
    static constexpr double margin = 24; // around the column of pages
    static constexpr double gap = 16;    // between rows
    static constexpr double minScale = 0.1;
    static constexpr double maxScale = 8;
    static constexpr double pointsToPixels = 96.0 / 72.0;

    // The zoom steps, 100% being Actual size.
    static const std::vector<double>& zoomSteps();
    // The zoom one step in `direction` (+1 in, -1 out) from the scale of the page being read.
    [[nodiscard]] static double steppedZoom(double effectiveScale, int direction);
    // Clamps a stored zoom: fit width, fit page, actual size or a scale within range.
    [[nodiscard]] static double sanitizedZoom(double zoom);

    void compute(const std::vector<QSizeF>& pagesInPoints, QSizeF viewport, double zoom, bool twoPages,
        bool rightToLeft);

    [[nodiscard]] bool isEmpty() const noexcept { return count_ == 0; }
    [[nodiscard]] int pageCount() const noexcept { return count_; }
    [[nodiscard]] bool snapped() const noexcept { return snapped_; }
    [[nodiscard]] QSizeF extent() const noexcept { return extent_; }
    [[nodiscard]] QRectF pageRect(int page) const;
    [[nodiscard]] double scale(int page) const { return scales_.at(page); }
    [[nodiscard]] int rowStart(int page) const { return rowStart_.at(page); }
    [[nodiscard]] int rowEnd(int page) const { return rowEnd_.at(page); }
    // Where a row's region starts (a gap's half above its pages) and how tall it is.
    [[nodiscard]] double rowTop(int page) const { return tops_.at(page) - gap / 2; }
    [[nodiscard]] double rowHeight(int page) const { return rowHeights_.at(page) + gap; }

    // The first page of the last row whose region starts at or above y.
    [[nodiscard]] int pageAt(double y) const;
    // The last page whose row region starts at or above y.
    [[nodiscard]] int lastPageAbove(double y) const;
    // The page under a point, or -1 between pages.
    [[nodiscard]] int pageUnder(QPointF point) const;

    // The vertical offset that shows `page` with `fraction` of its row above the top of the view.
    [[nodiscard]] double offsetFor(int page, double fraction, double viewportHeight) const;
    // The fraction of the top page's row above the top of the view.
    [[nodiscard]] double fractionAt(double offset) const;

private:
    int count_ = 0;
    bool snapped_ = false;
    QSizeF extent_;
    std::vector<double> tops_, rowHeights_, pageTops_, lefts_, widths_, heights_, scales_;
    std::vector<int> rowStart_, rowEnd_;
};

}
