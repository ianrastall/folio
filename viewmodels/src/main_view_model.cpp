#include <folio/main_view_model.hpp>
#include <folio/core.hpp>

folio::MainViewModel::MainViewModel(QObject* parent)
    : QObject(parent)
    , status_(QStringLiteral("Ready"))
{
}

QString folio::MainViewModel::applicationVersion()
{
    const auto value = folio::core::version();
    return QString::fromUtf8(value.data(), static_cast<qsizetype>(value.size()));
}

QString folio::MainViewModel::version() const
{
    return applicationVersion();
}

QString folio::MainViewModel::status() const
{
    return status_;
}

void folio::MainViewModel::setStatus(const QString& status)
{
    if (status_ != status) {
        status_ = status;
        emit statusChanged();
    }
}
