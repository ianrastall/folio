#include <folio/chapter_layout.hpp>
#include <folio/jupiter_import.hpp>
#include <folio/reading_settings.hpp>

#include <QSettings>

#include <algorithm>

namespace {

int validSize(int size)
{
    const auto& sizes = folio::ReadingStyle::textSizes();
    return std::ranges::find(sizes, size) != sizes.end() ? size : folio::ReadingStyle::defaultTextSize;
}

QString validFont(const QString& font)
{
    return font == QLatin1String("serif") || font == QLatin1String("sans") ? font : QStringLiteral("book");
}

}

folio::ReadingSettings::ReadingSettings(QObject* parent)
    : QObject(parent)
{
    const QSettings settings;
    textSize_ = validSize(settings.value(keys::textSize, ReadingStyle::defaultTextSize).toInt());
    font_ = validFont(settings.value(keys::font).toString());
    twoPages_ = settings.value(keys::reflowableTwoPages, true).toBool();
    readScannedText_ = settings.value(keys::readScannedText, true).toBool();
}

void folio::ReadingSettings::setTextSize(int size)
{
    size = validSize(size);
    if (size != textSize_) {
        textSize_ = size;
        QSettings().setValue(keys::textSize, size);
        emit changed();
    }
}

bool folio::ReadingSettings::stepTextSize(int direction)
{
    const auto& sizes = ReadingStyle::textSizes();
    const auto at = std::ranges::find(sizes, textSize_) - sizes.begin();
    const auto next = std::clamp<std::ptrdiff_t>(at + (direction > 0 ? 1 : -1), 0,
        static_cast<std::ptrdiff_t>(sizes.size()) - 1);
    if (next == at) {
        return false;
    }
    setTextSize(sizes[static_cast<std::size_t>(next)]);
    return true;
}

void folio::ReadingSettings::setFont(const QString& font)
{
    const QString valid = validFont(font);
    if (valid != font_) {
        font_ = valid;
        QSettings().setValue(keys::font, valid);
        emit changed();
    }
}

void folio::ReadingSettings::setTwoPages(bool on)
{
    if (on != twoPages_) {
        twoPages_ = on;
        QSettings().setValue(keys::reflowableTwoPages, on);
        emit changed();
    }
}

void folio::ReadingSettings::setReadScannedText(bool on)
{
    if (on != readScannedText_) {
        readScannedText_ = on;
        QSettings().setValue(keys::readScannedText, on);
        emit changed();
    }
}
