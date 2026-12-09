#include "single_instance.hpp"

#include <QDataStream>
#include <QLocalServer>
#include <QLocalSocket>

#ifdef Q_OS_WIN
#include <windows.h>
#endif

namespace {

QString serverName()
{
    // Per user: another user's Folio on the same machine is not this one.
    return QStringLiteral("Titania.Folio.%1").arg(qEnvironmentVariable("USERNAME", QStringLiteral("user")));
}

}

folio::ui::SingleInstance::SingleInstance(QObject* parent)
    : QObject(parent)
{
}

bool folio::ui::SingleInstance::claim(const QStringList& files)
{
    {
        QLocalSocket socket;
        socket.connectToServer(serverName(), QIODevice::WriteOnly);
        if (socket.waitForConnected(500)) {
#ifdef Q_OS_WIN
            // Lets the running Folio bring its window forward.
            AllowSetForegroundWindow(ASFW_ANY);
#endif
            QByteArray message;
            QDataStream stream(&message, QIODevice::WriteOnly);
            stream << files;
            socket.write(message);
            socket.waitForBytesWritten(2000);
            socket.disconnectFromServer();
            return false;
        }
    }
    server_ = new QLocalServer(this);
    server_->setSocketOptions(QLocalServer::UserAccessOption);
    if (!server_->listen(serverName())) {
        // A stale name from a Folio that ended badly; take it over.
        QLocalServer::removeServer(serverName());
        server_->listen(serverName());
    }
    connect(server_, &QLocalServer::newConnection, this, [this] {
        while (QLocalSocket* socket = server_->nextPendingConnection()) {
            connect(socket, &QLocalSocket::disconnected, socket, &QObject::deleteLater);
            connect(socket, &QLocalSocket::readChannelFinished, this, [this, socket] {
                QDataStream stream(socket->readAll());
                QStringList files;
                stream >> files;
                if (stream.status() == QDataStream::Ok) {
                    emit filesReceived(files);
                }
            });
        }
    });
    return true;
}
