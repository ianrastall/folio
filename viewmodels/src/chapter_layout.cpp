#include <folio/chapter_layout.hpp>

#include <litehtml.h>

#include <QBuffer>
#include <QFont>
#include <QFontMetricsF>
#include <QGuiApplication>
#include <QPalette>
#include <QImageReader>
#include <QPainter>
#include <QPainterPath>
#include <QUrl>

#include <algorithm>
#include <array>
#include <cmath>
#include <cstring>
#include <unordered_map>

namespace {

QString qt(const std::string& text)
{
    return QString::fromUtf8(text.data(), static_cast<qsizetype>(text.size()));
}

QString qt(const char* text)
{
    return QString::fromUtf8(text);
}

// litehtml passes null for an absent base URL.
std::string cstr(const char* value)
{
    return value ? std::string(value) : std::string();
}

std::string utf8(const QString& text)
{
    const QByteArray bytes = text.toUtf8();
    return {bytes.constData(), static_cast<std::size_t>(bytes.size())};
}

QColor color(const litehtml::web_color& c)
{
    return QColor(c.red, c.green, c.blue, c.alpha);
}

QRectF rect(const litehtml::position& p)
{
    return {p.x, p.y, p.width, p.height};
}

std::string lower(std::string text)
{
    std::ranges::transform(text, text.begin(), [](unsigned char c) { return static_cast<char>(std::tolower(c)); });
    return text;
}

bool isVoid(const std::string& tag)
{
    static const std::array<std::string_view, 14> voids{"area", "base", "br", "col", "embed", "hr", "img", "input",
        "link", "meta", "param", "source", "track", "wbr"};
    return std::ranges::find(voids, tag) != voids.end();
}

// The characters the core's search treats as white space (Unicode White_Space).
bool isSpace(char32_t c)
{
    return (c >= 0x09 && c <= 0x0D) || c == 0x20 || c == 0x85 || c == 0xA0 || c == 0x1680
        || (c >= 0x2000 && c <= 0x200A) || c == 0x2028 || c == 0x2029 || c == 0x202F || c == 0x205F || c == 0x3000;
}

char32_t fold(char32_t c)
{
    return QChar::toLower(c);
}

bool isWord(char32_t c)
{
    return QChar::isLetterOrNumber(c);
}

}

// ---------------------------------------------------------------------------------------------------
// The litehtml container: fonts, text, images and borders on a QPainter, files from the book.

class folio::ChapterLayout::Container final : public litehtml::document_container {
public:
    Container(std::string path, ReadResource read, const ReadingStyle& style, const ScreenGeometry& geometry)
        : path_(std::move(path))
        , read_(std::move(read))
        , style_(style)
        , geometry_(geometry)
    {
    }

    [[nodiscard]] const QFont* font(litehtml::uint_ptr handle) const
    {
        return handle ? &reinterpret_cast<const FontEntry*>(handle)->font : nullptr;
    }

    litehtml::uint_ptr create_font(const litehtml::font_description& description, const litehtml::document*,
        litehtml::font_metrics* metrics) override
    {
        auto entry = std::make_unique<FontEntry>();
        QFont& font = entry->font;
        font.setFamilies(families(description.family));
        font.setPixelSize(std::max(1, static_cast<int>(std::lround(description.size))));
        font.setWeight(static_cast<QFont::Weight>(std::clamp(description.weight, 100, 900)));
        font.setItalic(description.style == litehtml::font_style_italic);
        font.setUnderline((description.decoration_line & litehtml::text_decoration_line_underline) != 0);
        font.setStrikeOut((description.decoration_line & litehtml::text_decoration_line_line_through) != 0);
        font.setOverline((description.decoration_line & litehtml::text_decoration_line_overline) != 0);
        // Unhinted, so widths measured here hold at any display scale.
        font.setHintingPreference(QFont::PreferNoHinting);
        font.setKerning(true);
        const QFontMetricsF fm(font);
        if (metrics) {
            metrics->font_size = description.size;
            metrics->height = static_cast<float>(fm.height());
            metrics->ascent = static_cast<float>(fm.ascent());
            metrics->descent = static_cast<float>(fm.descent());
            metrics->x_height = static_cast<float>(fm.xHeight());
            metrics->ch_width = static_cast<float>(fm.horizontalAdvance(QLatin1Char('0')));
            metrics->draw_spaces = description.decoration_line != litehtml::text_decoration_line_none;
            metrics->sub_shift = static_cast<float>(description.size / 5);
            metrics->super_shift = static_cast<float>(description.size / 3);
        }
        entry->descent = fm.descent();
        auto handle = reinterpret_cast<litehtml::uint_ptr>(entry.get());
        fonts_.push_back(std::move(entry));
        return handle;
    }

    void delete_font(litehtml::uint_ptr) override
    {
        // Fonts live as long as the document.
    }

    litehtml::pixel_t text_width(const char* text, litehtml::uint_ptr handle) override
    {
        const auto* entry = reinterpret_cast<const FontEntry*>(handle);
        return static_cast<litehtml::pixel_t>(QFontMetricsF(entry->font).horizontalAdvance(qt(text)));
    }

    void draw_text(litehtml::uint_ptr hdc, const char* text, litehtml::uint_ptr handle, litehtml::web_color c,
        const litehtml::position& pos) override
    {
        auto* painter = reinterpret_cast<QPainter*>(hdc);
        const auto* entry = reinterpret_cast<const FontEntry*>(handle);
        painter->setFont(entry->font);
        painter->setPen(color(c));
        painter->drawText(QPointF(pos.x, pos.bottom() - entry->descent), qt(text));
    }

    litehtml::pixel_t pt_to_px(float pt) const override { return pt * 96.0f / 72.0f; }
    litehtml::pixel_t get_default_font_size() const override { return static_cast<float>(style_.textSize); }
    const char* get_default_font_name() const override { return "serif"; }

    void draw_list_marker(litehtml::uint_ptr hdc, const litehtml::list_marker& marker) override
    {
        auto* painter = reinterpret_cast<QPainter*>(hdc);
        const QRectF box = rect(marker.pos);
        if (!marker.image.empty()) {
            if (const QImage* image = this->image(resolve(marker.image, cstr(marker.baseurl)))) {
                painter->drawImage(box, *image);
                return;
            }
        }
        painter->setRenderHint(QPainter::Antialiasing);
        const QColor ink = color(marker.color);
        switch (marker.marker_type) {
        case litehtml::list_style_type_none:
            return;
        case litehtml::list_style_type_circle:
            painter->setPen(QPen(ink, 1));
            painter->setBrush(Qt::NoBrush);
            painter->drawEllipse(box.adjusted(0.5, 0.5, -0.5, -0.5));
            return;
        case litehtml::list_style_type_square:
            painter->fillRect(box, ink);
            return;
        case litehtml::list_style_type_disc:
            painter->setPen(Qt::NoPen);
            painter->setBrush(ink);
            painter->drawEllipse(box);
            return;
        default:
            break;
        }
        // Numbered and lettered lists: the number before the item's text, on its baseline.
        QString label;
        const int n = marker.index;
        switch (marker.marker_type) {
        case litehtml::list_style_type_lower_alpha:
        case litehtml::list_style_type_lower_latin:
            label = QChar(u'a' + (n - 1) % 26);
            break;
        case litehtml::list_style_type_upper_alpha:
        case litehtml::list_style_type_upper_latin:
            label = QChar(u'A' + (n - 1) % 26);
            break;
        case litehtml::list_style_type_lower_roman:
            label = roman(n).toLower();
            break;
        case litehtml::list_style_type_upper_roman:
            label = roman(n);
            break;
        case litehtml::list_style_type_decimal_leading_zero:
            label = QStringLiteral("%1").arg(n, 2, 10, QLatin1Char('0'));
            break;
        default:
            label = QString::number(n);
        }
        label += QLatin1Char('.');
        const auto* entry = reinterpret_cast<const FontEntry*>(marker.font);
        if (!entry) {
            return;
        }
        painter->setFont(entry->font);
        painter->setPen(ink);
        const QFontMetricsF fm(entry->font);
        const double width = fm.horizontalAdvance(label);
        painter->drawText(QPointF(box.right() - width, box.bottom() - entry->descent), label);
    }

    void load_image(const char* src, const char* baseurl, bool) override
    {
        (void)image(resolve(cstr(src), cstr(baseurl)));
    }

    void get_image_size(const char* src, const char* baseurl, litehtml::size& size) override
    {
        if (const QImage* found = image(resolve(cstr(src), cstr(baseurl)))) {
            size.width = static_cast<float>(found->width() / found->devicePixelRatio());
            size.height = static_cast<float>(found->height() / found->devicePixelRatio());
        } else {
            size.width = 0;
            size.height = 0;
        }
    }

    void draw_image(litehtml::uint_ptr hdc, const litehtml::background_layer& layer, const std::string& url,
        const std::string& base_url) override
    {
        const QImage* found = image(resolve(url, base_url));
        if (!found || found->isNull()) {
            return;
        }
        auto* painter = reinterpret_cast<QPainter*>(hdc);
        painter->save();
        painter->setClipRect(rect(layer.clip_box), Qt::IntersectClip);
        painter->setRenderHint(QPainter::SmoothPixmapTransform);
        painter->drawImage(rect(layer.origin_box), *found);
        painter->restore();
    }

    // The book's own backgrounds are left out: the text is set on the window, as in Jupiter Folio.
    void draw_solid_fill(litehtml::uint_ptr, const litehtml::background_layer&, const litehtml::web_color&) override {}
    void draw_linear_gradient(litehtml::uint_ptr, const litehtml::background_layer&,
        const litehtml::background_layer::linear_gradient&) override
    {
    }
    void draw_radial_gradient(litehtml::uint_ptr, const litehtml::background_layer&,
        const litehtml::background_layer::radial_gradient&) override
    {
    }
    void draw_conic_gradient(litehtml::uint_ptr, const litehtml::background_layer&,
        const litehtml::background_layer::conic_gradient&) override
    {
    }

    void draw_borders(litehtml::uint_ptr hdc, const litehtml::borders& borders, const litehtml::position& pos,
        bool) override
    {
        auto* painter = reinterpret_cast<QPainter*>(hdc);
        const QRectF box = rect(pos);
        // Borders take the text color, so a book's dark rules stay visible on the dark window.
        const auto line = [&](const litehtml::border& border, QPointF a, QPointF b) {
            if (border.width <= 0 || border.style == litehtml::border_style_none
                || border.style == litehtml::border_style_hidden) {
                return;
            }
            QColor ink = style_.text;
            ink.setAlphaF(ink.alphaF() * border.color.alpha / 255.0f * 0.6f);
            const Qt::PenStyle dash = border.style == litehtml::border_style_dotted ? Qt::DotLine
                : border.style == litehtml::border_style_dashed                    ? Qt::DashLine
                                                                                   : Qt::SolidLine;
            painter->setPen(QPen(ink, border.width, dash, Qt::FlatCap));
            painter->drawLine(a, b);
        };
        const double l = borders.left.width / 2;
        const double t = borders.top.width / 2;
        const double r = borders.right.width / 2;
        const double b = borders.bottom.width / 2;
        line(borders.top, {box.left(), box.top() + t}, {box.right(), box.top() + t});
        line(borders.bottom, {box.left(), box.bottom() - b}, {box.right(), box.bottom() - b});
        line(borders.left, {box.left() + l, box.top()}, {box.left() + l, box.bottom()});
        line(borders.right, {box.right() - r, box.top()}, {box.right() - r, box.bottom()});
    }

    void set_caption(const char*) override {}
    void set_base_url(const char* base) override
    {
        if (base && *base) {
            path_ = ChapterLayout::resolvePath(path_, base);
        }
    }
    void link(const std::shared_ptr<litehtml::document>&, const litehtml::element::ptr&) override {}
    void on_anchor_click(const char*, const litehtml::element::ptr&) override {}
    void on_mouse_event(const litehtml::element::ptr&, litehtml::mouse_event) override {}
    void set_cursor(const char*) override {}

    void transform_text(litehtml::string& text, litehtml::text_transform transform) override
    {
        QString value = qt(text);
        switch (transform) {
        case litehtml::text_transform_uppercase:
            value = value.toUpper();
            break;
        case litehtml::text_transform_lowercase:
            value = value.toLower();
            break;
        case litehtml::text_transform_capitalize:
            if (!value.isEmpty()) {
                value[0] = value[0].toUpper();
            }
            break;
        default:
            return;
        }
        text = utf8(value);
    }

    void import_css(litehtml::string& text, const litehtml::string& url, litehtml::string& baseurl) override
    {
        const std::string path = resolve(url, baseurl);
        if (auto bytes = read_(path)) {
            text = std::move(*bytes);
            baseurl = path;
        }
    }

    void set_clip(const litehtml::position& pos, const litehtml::border_radiuses&) override
    {
        if (painter_) {
            painter_->save();
            painter_->setClipRect(rect(pos), Qt::IntersectClip);
        }
    }

    void del_clip() override
    {
        if (painter_) {
            painter_->restore();
        }
    }

    void get_viewport(litehtml::position& viewport) const override
    {
        viewport = litehtml::position(0, 0, static_cast<float>(geometry_.column),
            static_cast<float>(geometry_.pageHeight()));
    }

    litehtml::element::ptr create_element(const char*, const litehtml::string_map&,
        const std::shared_ptr<litehtml::document>&) override
    {
        return nullptr;
    }

    void get_media_features(litehtml::media_features& media) const override
    {
        media.type = litehtml::media_type_screen;
        media.width = static_cast<float>(geometry_.column);
        media.height = static_cast<float>(geometry_.pageHeight());
        media.device_width = static_cast<float>(geometry_.view.width());
        media.device_height = static_cast<float>(geometry_.view.height());
        media.color = 8;
        media.color_index = 0;
        media.monochrome = 0;
        media.resolution = 96;
    }

    void get_language(litehtml::string& language, litehtml::string& culture) const override
    {
        language = "en";
        culture.clear();
    }

    void setPainter(QPainter* painter) { painter_ = painter; }

private:
    struct FontEntry {
        QFont font;
        double descent = 0;
    };

    static QString roman(int n)
    {
        static const std::array<std::pair<int, const char*>, 13> numerals{{{1000, "M"}, {900, "CM"}, {500, "D"},
            {400, "CD"}, {100, "C"}, {90, "XC"}, {50, "L"}, {40, "XL"}, {10, "X"}, {9, "IX"}, {5, "V"}, {4, "IV"},
            {1, "I"}}};
        QString out;
        for (const auto& [value, text] : numerals) {
            while (n >= value) {
                out += QLatin1StringView(text);
                n -= value;
            }
        }
        return out;
    }

    // CSS font families, with the generic names and the reader's choice of font applied.
    QStringList families(const std::string& list) const
    {
        QStringList out;
        bool monospace = false;
        for (QString name : qt(list).split(QLatin1Char(','), Qt::SkipEmptyParts)) {
            name = name.trimmed();
            if (name.size() >= 2 && (name.front() == QLatin1Char('"') || name.front() == QLatin1Char('\''))) {
                name = name.mid(1, name.size() - 2);
            }
            const QString key = name.toLower();
            if (key == QLatin1String("monospace")) {
                monospace = true;
                out << QStringLiteral("Consolas") << QStringLiteral("Courier New");
            } else if (key == QLatin1String("serif")) {
                out << QStringLiteral("Georgia") << QStringLiteral("Times New Roman");
            } else if (key == QLatin1String("sans-serif") || key == QLatin1String("system-ui")) {
                out << QStringLiteral("Segoe UI");
            } else if (key != QLatin1String("cursive") && key != QLatin1String("fantasy") && !name.isEmpty()) {
                out << name;
                monospace = monospace || key.contains(QLatin1String("mono")) || key.contains(QLatin1String("courier"))
                    || key == QLatin1String("consolas");
            }
        }
        if (!monospace && style_.font == QLatin1String("serif")) {
            return {QStringLiteral("Georgia"), QStringLiteral("Times New Roman")};
        }
        if (!monospace && style_.font == QLatin1String("sans")) {
            return {QStringLiteral("Segoe UI Variable Text"), QStringLiteral("Segoe UI")};
        }
        out << QStringLiteral("Georgia") << QStringLiteral("Segoe UI Symbol");
        return out;
    }

    std::string resolve(const std::string& reference, const std::string& base) const
    {
        return ChapterLayout::resolvePath(base.empty() ? path_ : base, reference);
    }

    const QImage* image(const std::string& path)
    {
        if (path.empty()) {
            return nullptr;
        }
        if (const auto found = images_.find(path); found != images_.end()) {
            return found->second.isNull() ? nullptr : &found->second;
        }
        QImage decoded;
        if (auto bytes = read_(path)) {
            QByteArray data(bytes->data(), static_cast<qsizetype>(bytes->size()));
            QBuffer buffer(&data);
            QImageReader reader(&buffer);
            reader.setAutoTransform(true);
            // Pictures past 4096 pixels are shown smaller anyway; decoding them whole costs memory.
            const QSize size = reader.size();
            if (size.isValid() && std::max(size.width(), size.height()) > 4096) {
                reader.setScaledSize(size.scaled(4096, 4096, Qt::KeepAspectRatio));
            }
            decoded = reader.read();
            if (!decoded.isNull() && size.isValid() && decoded.size() != size) {
                // Laid out at the picture's own size, drawn from the smaller copy.
                decoded.setDevicePixelRatio(static_cast<double>(decoded.width()) / size.width());
            }
        }
        const QImage& stored = images_.emplace(path, std::move(decoded)).first->second;
        return stored.isNull() ? nullptr : &stored;
    }

    std::string path_;
    ReadResource read_;
    ReadingStyle style_;
    ScreenGeometry geometry_;
    std::vector<std::unique_ptr<FontEntry>> fonts_;
    std::unordered_map<std::string, QImage> images_;
    QPainter* painter_ = nullptr;
};

// ---------------------------------------------------------------------------------------------------

const std::vector<int>& folio::ReadingStyle::textSizes()
{
    static const std::vector<int> sizes{12, 14, 16, 18, 20, 22, 24, 28, 32, 36};
    return sizes;
}

folio::ScreenGeometry folio::ScreenGeometry::compute(QSizeF view, const ReadingStyle& style)
{
    ScreenGeometry g;
    g.view = QSizeF(std::max(1.0, view.width()), std::max(1.0, view.height()));
    const double fs = style.textSize;
    g.gap = std::round(fs * 3);
    const double maxColumn = std::round(fs * 38);
    g.columns = style.twoPages && g.view.width() >= 2 * (std::round(fs * 24) + g.gap) ? 2 : 1;
    const double target = std::min(g.view.width(), g.columns * (maxColumn + g.gap));
    g.column = std::max(1.0, std::floor(target / g.columns) - g.gap);
    const double width = g.columns * (g.column + g.gap);
    g.left = std::max(0.0, std::floor((g.view.width() - width) / 2));
    return g;
}

std::string folio::ChapterLayout::resolvePath(const std::string& base, const std::string& reference)
{
    std::string ref = reference;
    if (const auto cut = ref.find_first_of("#?"); cut != std::string::npos) {
        ref.resize(cut);
    }
    ref = utf8(QUrl::fromPercentEncoding(QByteArray::fromStdString(ref)));
    if (ref.empty()) {
        return base;
    }
    std::vector<std::string> parts;
    const auto split = [&](const std::string& text) {
        std::size_t start = 0;
        while (start <= text.size()) {
            const auto end = text.find('/', start);
            const std::string part = text.substr(start, end == std::string::npos ? std::string::npos : end - start);
            if (part == "..") {
                if (!parts.empty()) {
                    parts.pop_back();
                }
            } else if (!part.empty() && part != ".") {
                parts.push_back(part);
            }
            if (end == std::string::npos) {
                break;
            }
            start = end + 1;
        }
    };
    if (ref.front() != '/') {
        if (const auto slash = base.rfind('/'); slash != std::string::npos) {
            split(base.substr(0, slash));
        }
    }
    split(ref);
    std::string out;
    for (const auto& part : parts) {
        if (!out.empty()) {
            out += '/';
        }
        out += part;
    }
    return out;
}

namespace {

// For an <svg> element whose content starts at `from`: the href of its first <image> and where the
// markup after </svg> starts, or nullopt.
std::optional<std::pair<std::string, std::size_t>> svgImage(const std::string& markup, std::size_t from)
{
    const std::string rest = lower(markup.substr(from, std::min<std::size_t>(markup.size() - from, 16384)));
    std::size_t stop = std::string::npos;
    for (const char* close : {"</svg>", "</svg:svg>"}) {
        stop = std::min(stop, rest.find(close));
    }
    if (stop == std::string::npos) {
        return std::nullopt;
    }
    const auto image = rest.find("<image");
    if (image == std::string::npos || image > stop) {
        return std::nullopt;
    }
    for (const char* attribute : {"xlink:href=", "href="}) {
        auto value = rest.find(attribute, image);
        if (value == std::string::npos || value > stop) {
            continue;
        }
        value += std::strlen(attribute);
        const char quote = rest[value];
        if (quote != '"' && quote != '\'') {
            continue;
        }
        const auto valueEnd = rest.find(quote, value + 1);
        if (valueEnd == std::string::npos || valueEnd > stop) {
            continue;
        }
        const auto after = markup.find('>', from + stop);
        return std::pair{markup.substr(from + value + 1, valueEnd - value - 1),
            after == std::string::npos ? markup.size() : after + 1};
    }
    return std::nullopt;
}

}

std::string folio::ChapterLayout::repairMarkup(std::string markup)
{
    std::string out;
    out.reserve(markup.size() + 256);
    std::size_t at = 0;
    while (at < markup.size()) {
        const auto lt = markup.find('<', at);
        if (lt == std::string::npos) {
            out.append(markup, at, std::string::npos);
            break;
        }
        out.append(markup, at, lt - at);
        if (markup.compare(lt, 4, "<!--") == 0) {
            const auto end = markup.find("-->", lt + 4);
            const auto stop = end == std::string::npos ? markup.size() : end + 3;
            out.append(markup, lt, stop - lt);
            at = stop;
            continue;
        }
        // The tag's end, outside quoted attribute values.
        std::size_t end = lt + 1;
        char quote = 0;
        for (; end < markup.size(); ++end) {
            const char c = markup[end];
            if (quote) {
                quote = c == quote ? 0 : quote;
            } else if (c == '"' || c == '\'') {
                quote = c;
            } else if (c == '>') {
                break;
            }
        }
        if (end >= markup.size()) {
            out.append(markup, lt, std::string::npos);
            break;
        }
        std::size_t nameEnd = lt + 1;
        while (nameEnd < end && (std::isalnum(static_cast<unsigned char>(markup[nameEnd])) || markup[nameEnd] == ':'
                                    || markup[nameEnd] == '-' || markup[nameEnd] == '_')) {
            ++nameEnd;
        }
        const std::string name = lower(markup.substr(lt + 1, nameEnd - lt - 1));
        const std::string local = name.substr(name.find(':') == std::string::npos ? 0 : name.find(':') + 1);

        if (local == "svg") {
            // A picture wrapped in SVG (common for covers) becomes a plain image.
            if (auto image = svgImage(markup, end + 1)) {
                out += "<img class=\"folio-svg-image\" src=\"" + image->first + "\" alt=\"\"/>";
                at = image->second;
                continue;
            }
        }

        const bool closing = markup[lt + 1] == '/';
        std::size_t slash = end;
        while (slash > lt && std::isspace(static_cast<unsigned char>(markup[slash - 1]))) {
            --slash;
        }
        const bool selfClosing = !closing && slash > lt + 1 && markup[slash - 1] == '/';
        if (selfClosing && !name.empty() && !isVoid(name)) {
            out.append(markup, lt, slash - 1 - lt);
            out += "></" + markup.substr(lt + 1, nameEnd - lt - 1) + ">";
        } else {
            out.append(markup, lt, end + 1 - lt);
        }
        at = end + 1;
    }
    return out;
}

folio::ChapterLayout::ChapterLayout(std::string path, std::string markup, ReadResource read, ReadingStyle style,
    ScreenGeometry geometry)
    : path_(std::move(path))
    , style_(std::move(style))
    , geometry_(geometry)
    , container_(std::make_unique<Container>(path_, std::move(read), style_, geometry_))
{
    const auto name = [](const QColor& c) { return utf8(c.name(QColor::HexRgb)); };
    const std::string text =
        name(style_.text.isValid() ? style_.text : QGuiApplication::palette().color(QPalette::WindowText));
    const std::string link = name(style_.link.isValid() ? style_.link : style_.text);
    const auto px = [](double v) { return std::to_string(static_cast<int>(std::lround(v))) + "px"; };
    // The reader's settings over the book's style sheets, as Jupiter Folio's reader page set them.
    const std::string user = "html, body { margin: 0 !important; padding: 0 !important; "
                             "background: transparent !important; }\n"
                             "body { font-size: "
        + px(style_.textSize) + " !important; line-height: " + std::to_string(ReadingStyle::lineHeight) + " !important; color: "
        + text + " !important; }\n"
                 "body * { color: inherit !important; }\n"
                 "p, li, div, blockquote, dd, dt, td, th, span { line-height: "
        + std::to_string(ReadingStyle::lineHeight) + " !important; }\n"
                                                     "h1, h2, h3, h4, h5, h6 { line-height: 1.3 !important; }\n"
                                                     "a, a * { color: "
        + link + " !important; }\n"
                 "img { max-width: 100% !important; max-height: "
        + px(geometry_.pageHeight()) + " !important; }\n"
                                       "img.folio-svg-image { display: block; margin: 0 auto; }\n"
                                       "pre { white-space: pre-wrap !important; }\n"
                                       "table { max-width: 100% !important; }\n";

    auto document = litehtml::document::createFromString(
        litehtml::estring(repairMarkup(std::move(markup))), container_.get(), litehtml::master_css, user);
    if (document) {
        document->render(static_cast<float>(geometry_.column));
        document_ = document;
        collect();
    }
    paginate();
}

folio::ChapterLayout::~ChapterLayout()
{
    document_.reset();
}

void folio::ChapterLayout::collect()
{
    const auto document = std::static_pointer_cast<litehtml::document>(document_);
    std::unordered_map<const litehtml::element*, int> linkOf;

    const auto blockOf = [](const litehtml::element::ptr& el) -> const void* {
        for (auto parent = el->parent(); parent; parent = parent->parent()) {
            const auto display = parent->css().get_display();
            if (display != litehtml::display_inline && display != litehtml::display_inline_text) {
                return parent.get();
            }
        }
        return nullptr;
    };

    const std::function<void(const litehtml::element::ptr&, bool, int)> visit
        = [&](const litehtml::element::ptr& el, bool hidden, int link) {
              const char* tagName = el->get_tagName();
              const std::string tag = tagName ? lower(tagName) : std::string();
              if (tag == "script" || tag == "style" || tag == "template" || tag == "head" || tag == "title") {
                  return;
              }
              hidden = hidden || el->css().get_display() == litehtml::display_none;
              if (tag == "a") {
                  if (const char* href = el->get_attr("href"); href && *href) {
                      const std::string target = href;
                      Link entry;
                      const auto colon = target.find(':');
                      const auto slash = target.find('/');
                      if (colon != std::string::npos && (slash == std::string::npos || colon < slash)) {
                          entry.external = true;
                          entry.target = target;
                      } else {
                          entry.target = target.front() == '#' ? path_ : resolvePath(path_, target);
                          if (const auto hash = target.find('#'); hash != std::string::npos) {
                              entry.fragment = utf8(QUrl::fromPercentEncoding(QByteArray::fromStdString(target.substr(hash + 1))));
                          }
                      }
                      links_.push_back(std::move(entry));
                      link = static_cast<int>(links_.size()) - 1;
                  }
              }
              const litehtml::position place = el->get_placement();
              for (const char* attribute : {"id", "name"}) {
                  if (const char* id = el->get_attr(attribute); id && *id) {
                      anchors_.try_emplace(id, hidden ? -1.0 : place.y);
                  }
              }
              if (el->is_text()) {
                  std::string text;
                  el->get_text(text);
                  Run run;
                  run.text = qt(text);
                  run.space = el->is_white_space();
                  run.link = link;
                  run.block = blockOf(el);
                  run.font = reinterpret_cast<const void*>(el->css().get_font());
                  if (!hidden) {
                      run.rect = rect(place);
                  }
                  runs_.push_back(std::move(run));
                  return;
              }
              if (tag == "img" && !hidden) {
                  images_.push_back(rect(place));
              }
              for (const auto& child : el->children()) {
                  visit(child, hidden, link);
              }
          };
    if (const auto root = document->root()) {
        visit(root, false, -1);
    }
}

void folio::ChapterLayout::paginate()
{
    breaks_ = {0};
    const double height = geometry_.pageHeight();
    // Lines and pictures, merged where they overlap: a column may end only between them.
    std::vector<std::pair<double, double>> bands;
    for (const auto& run : runs_) {
        if (!run.rect.isEmpty()) {
            bands.emplace_back(run.rect.top(), run.rect.bottom());
        }
    }
    for (const auto& image : images_) {
        if (!image.isEmpty()) {
            bands.emplace_back(image.top(), image.bottom());
        }
    }
    std::ranges::sort(bands);
    std::vector<std::pair<double, double>> merged;
    for (const auto& band : bands) {
        if (!merged.empty() && band.first < merged.back().second - 0.5) {
            merged.back().second = std::max(merged.back().second, band.second);
        } else {
            merged.push_back(band);
        }
    }
    const double end = merged.empty() ? 0 : merged.back().second;
    double start = 0;
    std::size_t i = 0;
    while (start + height < end) {
        const double limit = start + height;
        while (i < merged.size() && merged[i].second <= limit) {
            ++i;
        }
        double cut = limit;
        if (i < merged.size() && merged[i].first > start + 1 && merged[i].first <= limit) {
            cut = merged[i].first;
        }
        breaks_.push_back(cut);
        start = cut;
    }
    breaks_.push_back(std::max(start + 1, end));
}

int folio::ChapterLayout::screenCount() const
{
    return std::max(1, (columnCount() + geometry_.columns - 1) / geometry_.columns);
}

int folio::ChapterLayout::columnOf(double y) const
{
    const auto it = std::ranges::upper_bound(breaks_, y);
    return std::clamp(static_cast<int>(it - breaks_.begin()) - 1, 0, columnCount() - 1);
}

QRectF folio::ChapterLayout::toView(const QRectF& r, int screen) const
{
    const int column = columnOf(r.center().y());
    if (column / geometry_.columns != screen) {
        return {};
    }
    const QPointF origin = geometry_.columnOrigin(column % geometry_.columns);
    return r.translated(origin.x(), origin.y() - breaks_[static_cast<std::size_t>(column)]);
}

std::optional<int> folio::ChapterLayout::screenOfAnchor(const std::string& id) const
{
    const auto found = anchors_.find(id);
    if (found == anchors_.end()) {
        return std::nullopt;
    }
    return found->second < 0 ? 0 : columnOf(found->second + 1) / geometry_.columns;
}

QImage folio::ChapterLayout::render(int screen, double ratio) const
{
    const QSize size(static_cast<int>(std::ceil(geometry_.view.width() * ratio)),
        static_cast<int>(std::ceil(geometry_.view.height() * ratio)));
    QImage image(size, QImage::Format_ARGB32_Premultiplied);
    if (image.isNull()) {
        return image;
    }
    image.fill(Qt::transparent);
    image.setDevicePixelRatio(ratio);
    if (!document_) {
        return image;
    }
    const auto document = std::static_pointer_cast<litehtml::document>(document_);
    QPainter painter(&image);
    painter.setRenderHint(QPainter::TextAntialiasing);
    container_->setPainter(&painter);
    for (int i = 0; i < geometry_.columns; ++i) {
        const int column = screen * geometry_.columns + i;
        if (column >= columnCount()) {
            break;
        }
        const double top = breaks_[static_cast<std::size_t>(column)];
        const double bottom = breaks_[static_cast<std::size_t>(column) + 1];
        const QPointF origin = geometry_.columnOrigin(i);
        painter.save();
        painter.translate(origin.x(), origin.y() - top);
        const QRectF clip(-geometry_.gap / 2, top, geometry_.column + geometry_.gap, bottom - top);
        painter.setClipRect(clip);
        const litehtml::position area(static_cast<float>(clip.x()), static_cast<float>(clip.y()),
            static_cast<float>(clip.width()), static_cast<float>(clip.height()));
        document->draw(reinterpret_cast<litehtml::uint_ptr>(&painter), 0, 0, &area);
        painter.restore();
    }
    container_->setPainter(nullptr);
    return image;
}

std::vector<folio::TextRun> folio::ChapterLayout::runs(int screen) const
{
    std::vector<TextRun> out;
    for (const auto& run : runs_) {
        if (run.rect.isEmpty()) {
            continue;
        }
        if (const QRectF view = toView(run.rect, screen); !view.isEmpty()) {
            out.push_back({view, run.text, run.link, run.space});
        }
    }
    return out;
}

QString folio::ChapterLayout::normalizedText() const
{
    QString out;
    bool space = true;
    const void* block = nullptr;
    for (const auto& run : runs_) {
        if (run.block != block && !space) {
            out += QLatin1Char(' ');
            space = true;
        }
        block = run.block;
        for (const char32_t c : run.text.toUcs4()) {
            if (c == 0xAD) {
                continue;
            }
            if (isSpace(c)) {
                if (!space) {
                    out += QLatin1Char(' ');
                }
                space = true;
            } else {
                out += QString::fromUcs4(&c, 1);
                space = false;
            }
        }
    }
    if (out.endsWith(QLatin1Char(' '))) {
        out.chop(1);
    }
    return out;
}

void folio::ChapterLayout::setSearch(const QString& query, bool matchCase, bool wholeWord)
{
    matches_.clear();
    // The query, normalized like the text.
    std::vector<char32_t> needle;
    bool space = true;
    for (const char32_t c : query.toUcs4()) {
        if (c == 0xAD) {
            continue;
        }
        if (isSpace(c)) {
            if (!space) {
                needle.push_back(U' ');
            }
            space = true;
        } else {
            needle.push_back(matchCase ? c : fold(c));
            space = false;
        }
    }
    if (!needle.empty() && needle.back() == U' ') {
        needle.pop_back();
    }
    if (needle.empty()) {
        return;
    }

    // The text one character at a time, with the run and the UTF-16 offset each came from.
    struct Where {
        int run;
        int offset;
        int length;
    };
    std::vector<char32_t> hay;
    std::vector<Where> where;
    space = true;
    const void* block = nullptr;
    for (int r = 0; r < static_cast<int>(runs_.size()); ++r) {
        const Run& run = runs_[static_cast<std::size_t>(r)];
        if (run.block != block && !space) {
            hay.push_back(U' ');
            where.push_back({r, 0, 0});
            space = true;
        }
        block = run.block;
        int offset = 0;
        const QString& text = run.text;
        while (offset < text.size()) {
            const char32_t c = text.at(offset).isHighSurrogate() && offset + 1 < text.size()
                ? QChar::surrogateToUcs4(text.at(offset), text.at(offset + 1))
                : text.at(offset).unicode();
            const int length = c > 0xFFFF ? 2 : 1;
            if (c != 0xAD) {
                if (isSpace(c)) {
                    if (!space) {
                        hay.push_back(U' ');
                        where.push_back({r, offset, length});
                    }
                    space = true;
                } else {
                    hay.push_back(matchCase ? c : fold(c));
                    where.push_back({r, offset, length});
                    space = false;
                }
            }
            offset += length;
        }
    }

    const auto word = [&](std::ptrdiff_t i) {
        return i >= 0 && i < static_cast<std::ptrdiff_t>(hay.size()) && isWord(hay[static_cast<std::size_t>(i)]);
    };
    std::size_t at = 0;
    while (at + needle.size() <= hay.size() && matches_.size() < 1000) {
        const std::size_t end = at + needle.size();
        if (!std::equal(needle.begin(), needle.end(), hay.begin() + static_cast<std::ptrdiff_t>(at))
            || (wholeWord && (word(static_cast<std::ptrdiff_t>(at) - 1) || word(static_cast<std::ptrdiff_t>(end))))) {
            ++at;
            continue;
        }
        Match match;
        match.ordinal = static_cast<int>(matches_.size());
        // One rectangle per run the match touches, cut to the matched characters.
        int r = where[at].run;
        const int lastRun = where[end - 1].run;
        for (; r <= lastRun; ++r) {
            const Run& run = runs_[static_cast<std::size_t>(r)];
            if (run.rect.isEmpty()) {
                continue;
            }
            const int from = r == where[at].run ? where[at].offset : 0;
            const int to = r == lastRun ? where[end - 1].offset + where[end - 1].length : static_cast<int>(run.text.size());
            QRectF box = run.rect;
            if ((from > 0 || to < run.text.size()) && run.font) {
                const QFontMetricsF fm(*container_->font(reinterpret_cast<litehtml::uint_ptr>(run.font)));
                const double left = fm.horizontalAdvance(run.text.left(from));
                const double right = fm.horizontalAdvance(run.text.left(to));
                box = QRectF(run.rect.left() + left, run.rect.top(), right - left, run.rect.height());
            }
            if (!match.rects.empty() && std::abs(match.rects.back().top() - box.top()) < 0.5
                && std::abs(match.rects.back().right() - box.left()) < 2) {
                match.rects.back() = match.rects.back().united(box);
            } else {
                match.rects.push_back(box);
            }
        }
        matches_.push_back(std::move(match));
        at = end;
    }
}

std::optional<int> folio::ChapterLayout::screenOfMatch(int ordinal) const
{
    if (ordinal < 0 || ordinal >= matchCount()) {
        return std::nullopt;
    }
    const auto& match = matches_[static_cast<std::size_t>(ordinal)];
    if (match.rects.empty()) {
        return std::nullopt;
    }
    return columnOf(match.rects.front().center().y()) / geometry_.columns;
}

std::vector<folio::ScreenMatch> folio::ChapterLayout::matches(int screen) const
{
    std::vector<ScreenMatch> out;
    for (const auto& match : matches_) {
        ScreenMatch shown{match.ordinal, {}};
        for (const auto& r : match.rects) {
            if (const QRectF view = toView(r, screen); !view.isEmpty()) {
                shown.rects.push_back(view);
            }
        }
        if (!shown.rects.empty()) {
            out.push_back(std::move(shown));
        }
    }
    return out;
}
