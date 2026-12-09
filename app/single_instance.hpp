#pragma once

#include <QObject>
#include <QStringList>

class QLocalServer;

namespace folio::ui {

// One Folio per user: a second start hands its files to the first and exits.
class SingleInstance final : public QObject {
    Q_OBJECT

public:
    explicit SingleInstance(QObject* parent = nullptr);

    // Hands `files` to a running Folio and returns false, or becomes the running Folio and returns
    // true. An empty list asks the running Folio to come forward.
    [[nodiscard]] bool claim(const QStringList& files);

signals:
    void filesReceived(const QStringList& files);

private:
    QLocalServer* server_ = nullptr;
};

}
