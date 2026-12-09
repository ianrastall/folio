#pragma once

#include <QObject>
#include <QString>

namespace folio {

// How reflowable books are set, shared by every open book and kept in the settings.
class ReadingSettings final : public QObject {
    Q_OBJECT

public:
    explicit ReadingSettings(QObject* parent = nullptr);

    [[nodiscard]] int textSize() const noexcept { return textSize_; }
    [[nodiscard]] const QString& font() const noexcept { return font_; }
    [[nodiscard]] bool twoPages() const noexcept { return twoPages_; }

    void setTextSize(int size);
    // One step along ReadingStyle::textSizes(); returns false at either end.
    bool stepTextSize(int direction);
    void setFont(const QString& font);
    void setTwoPages(bool on);

signals:
    void changed();

private:
    int textSize_;
    QString font_;
    bool twoPages_;
};

}
