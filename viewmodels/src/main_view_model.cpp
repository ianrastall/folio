#include <folio/main_view_model.hpp>
#include <folio/workers.hpp>

#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QSettings>

#include <algorithm>
#include <array>

namespace {

// Compares paths as Windows does: case-insensitively, separators normalised.
QString key(const QString& path)
{
    return QDir::cleanPath(QDir::fromNativeSeparators(path)).toCaseFolded();
}

const std::vector<folio::core::Format>& formats()
{
    static const std::vector<folio::core::Format> list = [] {
        auto result = folio::core::formats();
        return result ? std::move(*result) : std::vector<folio::core::Format>{};
    }();
    return list;
}

}

folio::MainViewModel::MainViewModel(CoreHost::Paths paths, QObject* parent)
    : QObject(parent)
    , host_(std::move(paths))
    , status_(QStringLiteral("Starting"))
    , worker_(std::make_unique<TaskQueue>(true))
{
    connect(&host_, &CoreHost::ready, this, &MainViewModel::ready);
    connect(&host_, &CoreHost::failed, this, [this](const QString& message) {
        setStatus(QStringLiteral("Folio could not start"));
        emit problem(QStringLiteral("Folio could not start"), message);
    });
    reopenTimer_.setSingleShot(true);
    reopenTimer_.setInterval(20'000);
    connect(&reopenTimer_, &QTimer::timeout, this, &MainViewModel::finishReopening);
}

folio::MainViewModel::~MainViewModel()
{
    shutdown();
    worker_.reset();
}

QString folio::MainViewModel::applicationVersion()
{
    return qt(std::string(core::version()));
}

QString folio::MainViewModel::openFilter()
{
    QStringList all;
    QStringList each;
    for (const auto& format : formats()) {
        QStringList patterns;
        for (const auto& extension : format.extensions) {
            patterns << QStringLiteral("*.") + qt(extension);
        }
        all << patterns;
        each << QStringLiteral("%1 (%2)").arg(qt(format.name), patterns.join(QLatin1Char(' ')));
    }
    return QStringLiteral("Books (%1);;%2;;All files (*)").arg(all.join(QLatin1Char(' ')), each.join(QStringLiteral(";;")));
}

bool folio::MainViewModel::isReadable(const QString& path)
{
    const QString name = QFileInfo(path).fileName().toLower();
    return std::ranges::any_of(formats(), [&](const core::Format& format) {
        return std::ranges::any_of(format.extensions, [&](const std::string& extension) {
            return name.endsWith(QLatin1Char('.') + qt(extension));
        });
    });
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

QString folio::MainViewModel::markerPath() const
{
    return QDir(host_.paths().dataDir).filePath(QStringLiteral("reopening"));
}

void folio::MainViewModel::start()
{
    host_.start();
}

void folio::MainViewModel::ready()
{
    setStatus(QStringLiteral("Ready"));
    if (host_.jupiterImport().ran && !host_.jupiterImport().problem.isEmpty()) {
        emit problem(QStringLiteral("Some of Jupiter Folio's data was not imported"), host_.jupiterImport().problem);
    }
    refreshRecent();

    QStringList session;
    QString active;
    if (reopenBooks()) {
        const QSettings settings;
        session = settings.value(keys::openBooks).toStringList();
        active = settings.value(keys::activeBook).toString();
    }
    // Books asked for before the core was ready (from the command line) open after the session.
    const QStringList asked = std::exchange(pending_, {});
    if (!session.isEmpty()) {
        if (QFile::exists(markerPath())) {
            // Folio stopped while reopening these last time; one of them may have taken it down.
            skipped_ = session;
            QFile::remove(markerPath());
            emit reopenSkipped(static_cast<int>(session.size()));
        } else {
            QFile marker(markerPath());
            if (marker.open(QIODevice::WriteOnly)) {
                marker.write("Folio is reopening last session's books.\n");
            }
            restoring_ = true;
            open(session);
            restoring_ = false;
            reopening_ = count();
            if (const int index = indexOf(active); index >= 0) {
                select(index);
            }
            if (reopening_ == 0) {
                finishReopening();
            }
        }
    }
    if (!asked.isEmpty()) {
        open(asked);
    }
    saveSession();
}

void folio::MainViewModel::finishReopening()
{
    reopening_ = 0;
    reopenTimer_.stop();
    QFile::remove(markerPath());
}

void folio::MainViewModel::reopenSkippedBooks()
{
    open(std::exchange(skipped_, {}));
}

void folio::MainViewModel::shutdown()
{
    if (host_.isReady()) {
        finishReopening();
    }
    for (BookViewModel* tab : tabs_) {
        tab->close();
    }
}

folio::BookViewModel* folio::MainViewModel::book(int index) const
{
    return index >= 0 && index < count() ? tabs_[static_cast<std::size_t>(index)] : nullptr;
}

int folio::MainViewModel::indexOf(const QString& path) const
{
    const QString wanted = key(path);
    for (int i = 0; i < count(); ++i) {
        if (key(tabs_[static_cast<std::size_t>(i)]->path()) == wanted) {
            return i;
        }
    }
    return -1;
}

void folio::MainViewModel::open(const QStringList& paths)
{
    if (!host_.isReady()) {
        pending_ << paths;
        return;
    }
    int last = -1;
    for (const QString& path : paths) {
        if (path.isEmpty()) {
            continue;
        }
        const QString absolute = QFileInfo(path).absoluteFilePath();
        if (const int existing = indexOf(absolute); existing >= 0) {
            last = existing;
            continue;
        }
        auto* tab = new BookViewModel(host_.core(), QDir::toNativeSeparators(absolute), &reading_, this);
        connect(tab, &BookViewModel::stateChanged, this, [this, tab] {
            const int index = static_cast<int>(std::ranges::find(tabs_, tab) - tabs_.begin());
            if (index >= count()) {
                return;
            }
            if (tab->state() == BookViewModel::State::Failed) {
                const auto problem = tab->problem();
                const QString path = tab->path();
                close(index);
                emit openFailed(path, problem);
            } else {
                emit tabChanged(index);
                saveSession();
                refreshRecent();
            }
            if (reopening_ > 0 && --reopening_ == 0) {
                // Every book of the last session has answered; the crash guard ends in 20 s.
                reopenTimer_.start();
            }
        });
        tabs_.push_back(tab);
        const int index = count() - 1;
        emit tabInserted(index);
        tab->open();
        last = index;
    }
    if (last >= 0 && !restoring_) {
        select(last);
    } else if (current_ < 0 && count() > 0) {
        select(0);
    }
    saveSession();
}

void folio::MainViewModel::close(int index)
{
    BookViewModel* tab = book(index);
    if (!tab) {
        return;
    }
    tab->close();
    tabs_.erase(tabs_.begin() + index);
    const int previous = current_;
    if (current_ >= count()) {
        current_ = count() - 1;
    } else if (index < current_) {
        --current_;
    }
    emit tabRemoved(index);
    tab->deleteLater();
    if (previous == index || current_ != previous) {
        emit currentChanged(current_);
    }
    saveSession();
    refreshRecent();
}

void folio::MainViewModel::closeOthers(int index)
{
    BookViewModel* keep = book(index);
    for (int i = count() - 1; i >= 0; --i) {
        if (tabs_[static_cast<std::size_t>(i)] != keep) {
            close(i);
        }
    }
}

void folio::MainViewModel::closeAll()
{
    for (int i = count() - 1; i >= 0; --i) {
        close(i);
    }
}

void folio::MainViewModel::moveTab(int from, int to)
{
    if (from == to || !book(from) || !book(to)) {
        return;
    }
    BookViewModel* moving = tabs_[static_cast<std::size_t>(from)];
    BookViewModel* currentTab = currentBook();
    tabs_.erase(tabs_.begin() + from);
    tabs_.insert(tabs_.begin() + to, moving);
    current_ = static_cast<int>(std::ranges::find(tabs_, currentTab) - tabs_.begin());
    emit tabMoved(from, to);
    saveSession();
}

void folio::MainViewModel::select(int index)
{
    if (index == current_ || (!book(index) && index != -1)) {
        return;
    }
    current_ = index;
    emit currentChanged(index);
    saveSession();
}

void folio::MainViewModel::saveSession()
{
    if (!host_.isReady()) {
        return;
    }
    QStringList paths;
    for (const BookViewModel* tab : tabs_) {
        paths << tab->path();
    }
    QSettings settings;
    settings.setValue(keys::openBooks, paths);
    settings.setValue(keys::activeBook, currentBook() ? currentBook()->path() : QString());
}

void folio::MainViewModel::refreshRecent()
{
    if (!host_.isReady()) {
        return;
    }
    worker_->submit([this, core = host_.core()](std::stop_token) {
        auto list = core->recent(20);
        post(this, [this, list = std::move(list)] {
            if (list) {
                recent_.setBooks(list->books);
                recentProblem_ = qt(list->problem);
            }
            emit recentChanged();
        });
    });
}

void folio::MainViewModel::clearRecent()
{
    if (!host_.isReady()) {
        return;
    }
    worker_->submit([this, core = host_.core()](std::stop_token) {
        (void)core->clearRecent();
        post(this, [this] { refreshRecent(); });
    });
}

bool folio::MainViewModel::reopenBooks() const
{
    return QSettings().value(keys::reopenBooks, true).toBool();
}

void folio::MainViewModel::setReopenBooks(bool on)
{
    QSettings().setValue(keys::reopenBooks, on);
}

namespace {

struct ExportType {
    folio::core::ExportFormat format;
    QLatin1StringView extension;
    QLatin1StringView name;
};

constexpr std::array exportTypes{
    ExportType{folio::core::ExportFormat::Markdown, QLatin1StringView("md"), QLatin1StringView("Markdown")},
    ExportType{folio::core::ExportFormat::Text, QLatin1StringView("txt"), QLatin1StringView("Plain text")},
    ExportType{folio::core::ExportFormat::Word, QLatin1StringView("docx"), QLatin1StringView("Word document")},
};

const ExportType& lastExportType()
{
    const QString last = QSettings().value(folio::keys::exportType).toString();
    for (const auto& type : exportTypes) {
        if (last == type.extension) {
            return type;
        }
    }
    return exportTypes.front();
}

// A title as a file name: characters Windows does not allow become spaces.
QString safeFileName(QString name)
{
    static const QString forbidden = QStringLiteral("<>:\"/\\|?*");
    for (QChar& c : name) {
        if (forbidden.contains(c) || c.unicode() < 32) {
            c = QLatin1Char(' ');
        }
    }
    name = name.simplified();
    while (name.endsWith(QLatin1Char('.'))) {
        name.chop(1);
    }
    return name.left(150).trimmed();
}

}

QString folio::MainViewModel::exportFilter() const
{
    const ExportType& last = lastExportType();
    QStringList filters{QStringLiteral("%1 (*.%2)").arg(last.name, last.extension)};
    for (const auto& type : exportTypes) {
        if (&type != &last) {
            filters << QStringLiteral("%1 (*.%2)").arg(type.name, type.extension);
        }
    }
    return filters.join(QStringLiteral(";;"));
}

QString folio::MainViewModel::exportPath(const BookViewModel& book) const
{
    const QFileInfo file(book.path());
    QString name = safeFileName(book.title());
    if (name.isEmpty()) {
        name = file.completeBaseName();
    }
    return QDir(file.absolutePath()).filePath(name + QLatin1Char('.') + lastExportType().extension);
}

bool folio::MainViewModel::isExporting(const BookViewModel& book) const
{
    return exporting_.contains(book.id());
}

void folio::MainViewModel::exportBook(BookViewModel& book, QString path)
{
    if (book.state() != BookViewModel::State::Open || isExporting(book) || path.isEmpty()) {
        return;
    }
    const QString extension = QFileInfo(path).suffix().toLower();
    const ExportType* chosen = nullptr;
    for (const auto& type : exportTypes) {
        if (extension == type.extension) {
            chosen = &type;
        }
    }
    if (!chosen) {
        chosen = &lastExportType();
        path += QLatin1Char('.') + chosen->extension;
    }
    QSettings().setValue(keys::exportType, QString(chosen->extension));
    path = QDir::toNativeSeparators(QFileInfo(path).absoluteFilePath());
    const std::uint64_t id = book.id();
    exporting_.insert(id);
    emit exportStarted(path);
    if (!exports_) {
        exports_ = std::make_unique<DetachedQueue>(this);
    }
    exports_->submit([this, core = host_.core(), id, format = chosen->format, path, title = book.title()](
                         const DetachedQueue::Deliver& deliver) {
        auto result = core->exportBook(id, format, utf8(path));
        deliver([this, id, path, title, result = std::move(result)] {
            exporting_.erase(id);
            if (result) {
                emit exported(title, path);
            } else {
                emit exportFailed(path, qt(result.error().message));
            }
        });
    });
}

void folio::MainViewModel::bookFileChanged(const QString& source, const QString& destination)
{
    if (const int index = indexOf(source); index >= 0) {
        const QString current = index != current_ && currentBook() ? currentBook()->path() : QString();
        close(index);
        if (!destination.isEmpty()) {
            open({destination});
            if (!current.isEmpty()) {
                select(indexOf(current));
            }
        }
    }
    refreshRecent();
}

void folio::MainViewModel::findBooksLike(const BookViewModel& book, bool sameName)
{
    const QFileInfo file(book.path());
    QStringList extensions;
    if (!sameName) {
        const QString format = book.formatName();
        for (const auto& known : formats()) {
            if (qt(known.name) == format) {
                for (const auto& extension : known.extensions) {
                    extensions << QLatin1Char('.') + qt(extension).toLower();
                }
            }
        }
        if (extensions.isEmpty()) {
            extensions << QLatin1Char('.') + file.suffix().toLower();
        }
    }
    const QString description = sameName
        ? QStringLiteral("books named %1").arg(file.completeBaseName())
        : QStringLiteral("%1 books in %2").arg(book.formatName(), file.absoluteDir().dirName());
    worker_->submit([this, folder = file.absolutePath(), stem = file.completeBaseName(), extensions, sameName,
                        description](std::stop_token) {
        QStringList paths;
        for (const QFileInfo& entry : QDir(folder).entryInfoList(QDir::Files | QDir::Hidden | QDir::System)) {
            const QString extension = QLatin1Char('.') + entry.suffix().toLower();
            const bool wanted = sameName
                ? isReadable(entry.fileName()) && entry.completeBaseName().compare(stem, Qt::CaseInsensitive) == 0
                : extensions.contains(extension);
            if (wanted) {
                paths << QDir::toNativeSeparators(entry.absoluteFilePath());
            }
        }
        post(this, [this, paths, description] { emit browseBooks(paths, description); });
    });
}
