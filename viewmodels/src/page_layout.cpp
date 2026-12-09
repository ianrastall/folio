#include <folio/page_layout.hpp>

#include <algorithm>
#include <cmath>
#include <utility>

const std::vector<double>& folio::PageLayout::zoomSteps()
{
    static const std::vector<double> steps{0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3, 4,
        5, 6, 8};
    return steps;
}

double folio::PageLayout::steppedZoom(double effectiveScale, int direction)
{
    const auto& steps = zoomSteps();
    double next = direction > 0 ? maxScale : steps.front();
    if (direction > 0) {
        const auto it = std::ranges::find_if(steps, [&](double z) { return z > effectiveScale + 1e-3; });
        if (it != steps.end()) {
            next = *it;
        }
    } else {
        for (const double z : steps) {
            if (z < effectiveScale - 1e-3) {
                next = z;
            }
        }
    }
    return next == 1 ? actualSize : next;
}

double folio::PageLayout::sanitizedZoom(double zoom)
{
    if (!std::isfinite(zoom) || zoom == fitWidth) {
        return fitWidth;
    }
    if (zoom == actualSize || zoom == 1) {
        // Before Jupiter Folio 0.15.1, 100% was a fixed scale; it is now Actual size.
        return actualSize;
    }
    if (zoom < 0) {
        return fitPage;
    }
    return std::clamp(zoom, zoomSteps().front(), maxScale);
}

void folio::PageLayout::compute(const std::vector<QSizeF>& pages, QSizeF viewport, double zoom, bool twoPages,
    bool rightToLeft)
{
    const int count = static_cast<int>(pages.size());
    count_ = count;
    snapped_ = zoom == actualSize;
    for (auto* v : {&tops_, &rowHeights_, &pageTops_, &lefts_, &widths_, &heights_, &scales_}) {
        v->assign(count, 0.0);
    }
    rowStart_.assign(count, 0);
    rowEnd_.assign(count, 0);
    if (count == 0) {
        extent_ = {};
        return;
    }

    const double width = std::max(1.0, viewport.width() - 2 * margin);
    const double height = std::max(1.0, viewport.height() - 2 * gap);
    const auto W = [&](int i) { return std::max(1e-3, pages[i].width() * pointsToPixels); };
    const auto H = [&](int i) { return std::max(1e-3, pages[i].height() * pointsToPixels); };
    const auto landscape = [&](int i) { return pages[i].width() > pages[i].height(); };

    std::vector<std::pair<int, int>> rows;
    for (int i = 0; i < count;) {
        const bool pair = twoPages && i > 0 && i + 1 < count && !landscape(i) && !landscape(i + 1);
        rows.emplace_back(i, pair ? i + 1 : i);
        i += pair ? 2 : 1;
    }

    std::vector<double> rowWidths(rows.size(), 0.0);
    double y = snapped_ ? 0 : margin;
    double maxWidth = 0;
    for (std::size_t r = 0; r < rows.size(); ++r) {
        const auto [a, b] = rows[r];
        if (a == b) {
            // A lone portrait page among pairs takes half the width, like its neighbours.
            const double available = twoPages && !landscape(a) ? width / 2 : width;
            const double whole = std::min(available / W(a), height / H(a));
            scales_[a] = zoom == fitWidth ? available / W(a)
                : zoom == actualSize      ? std::min(1.0, whole)
                : zoom < 0                ? whole
                                          : zoom;
        } else {
            // A pair shares one height and, fitted, the width (and, fitting the page, the height).
            double shared = width / (W(a) / H(a) + W(b) / H(b));
            if (zoom < 0) {
                shared = std::min(shared, height);
            }
            scales_[a] = zoom <= 0 ? shared / H(a) : zoom;
            scales_[b] = zoom <= 0 ? shared / H(b) : zoom;
            if (zoom == actualSize && scales_[a] >= 1 && scales_[b] >= 1) {
                scales_[a] = scales_[b] = 1;
            }
        }
        double rowHeightValue = 0;
        for (int i = a; i <= b; ++i) {
            scales_[i] = std::clamp(scales_[i], minScale, maxScale);
            widths_[i] = std::max(1.0, std::round(W(i) * scales_[i]));
            heights_[i] = std::max(1.0, std::round(H(i) * scales_[i]));
            rowHeightValue = std::max(rowHeightValue, heights_[i]);
            rowWidths[r] += widths_[i];
        }
        const double slot = snapped_ ? std::max(viewport.height(), rowHeightValue + gap) : rowHeightValue + gap;
        const double pagesTop = snapped_ ? y + std::round((slot - rowHeightValue) / 2) : y;
        for (int i = a; i <= b; ++i) {
            tops_[i] = snapped_ ? y + gap / 2 : y;
            rowHeights_[i] = snapped_ ? slot - gap : rowHeightValue;
            pageTops_[i] = pagesTop + std::round((rowHeightValue - heights_[i]) / 2);
            rowStart_[i] = a;
            rowEnd_[i] = b;
        }
        y += slot;
        maxWidth = std::max(maxWidth, rowWidths[r]);
    }
    extent_ = QSizeF(std::max(viewport.width(), maxWidth + 2 * margin), snapped_ ? y : y - gap + margin);

    // Each row centred; in a pair the first page is on the left, or on the right reading right to left.
    for (std::size_t r = 0; r < rows.size(); ++r) {
        auto [first, second] = rows[r];
        if (rightToLeft) {
            std::swap(first, second);
        }
        const double left = std::round((extent_.width() - rowWidths[r]) / 2);
        lefts_[first] = left;
        lefts_[second] = left + (first == second ? 0 : widths_[first]);
    }
}

QRectF folio::PageLayout::pageRect(int page) const
{
    return {lefts_.at(page), pageTops_.at(page), widths_.at(page), heights_.at(page)};
}

int folio::PageLayout::lastPageAbove(double y) const
{
    int lo = 0;
    int hi = count_ - 1;
    while (lo < hi) {
        const int mid = (lo + hi + 1) / 2;
        if (tops_[mid] - gap / 2 <= y) {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    return lo;
}

int folio::PageLayout::pageAt(double y) const
{
    return count_ == 0 ? 0 : rowStart_[lastPageAbove(y)];
}

int folio::PageLayout::pageUnder(QPointF point) const
{
    if (count_ == 0) {
        return -1;
    }
    const int first = pageAt(point.y());
    for (int i = first; i <= rowEnd_[first]; ++i) {
        if (pageRect(i).contains(point)) {
            return i;
        }
    }
    return -1;
}

double folio::PageLayout::offsetFor(int page, double fraction, double viewportHeight) const
{
    if (count_ == 0) {
        return 0;
    }
    page = rowStart_[std::clamp(page, 0, count_ - 1)];
    const double into = snapped_ ? 0 : std::clamp(fraction, 0.0, 1.0) * rowHeights_[page];
    return std::clamp(rowTop(page) + into, 0.0, std::max(0.0, extent_.height() - viewportHeight));
}

double folio::PageLayout::fractionAt(double offset) const
{
    if (count_ == 0) {
        return 0;
    }
    const int page = pageAt(offset + 1);
    return std::clamp((offset - rowTop(page)) / rowHeights_[page], 0.0, 1.0);
}
