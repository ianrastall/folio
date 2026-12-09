#include "main_window.hpp"
#include "book_pane.hpp"
#include "browse_window.hpp"
#include "message_strip.hpp"
#include "page_view.hpp"
#include "reflowable_view.hpp"
#include "shell.hpp"
#include "panes.hpp"

#include <folio/chapter_layout.hpp>
#include <folio/jupiter_import.hpp>
#include <folio/main_view_model.hpp>
#include <folio/ocr_reader.hpp>
#include <folio/page_layout.hpp>
#include <folio/reading_settings.hpp>

#include <titania/application.hpp>
#include <titania/docking.hpp>
#include <titania/icons.hpp>
#include <titania/settings_window.hpp>

#include <DockManager.h>
#include <DockWidget.h>

#include <QAction>
#include <QApplication>
#include <QCheckBox>
#include <QComboBox>
#include <QFormLayout>
#include <QHBoxLayout>
#include <QCloseEvent>
#include <QDir>
#include <QFileDialog>
#include <QFileInfo>
#include <QInputDialog>
#include <QLabel>
#include <QListView>
#include <QMenuBar>
#include <QMimeData>
#include <QPushButton>
#include <QDialog>
#include <QDialogButtonBox>
#include <QGridLayout>
#include <QMouseEvent>
#include <QScreen>
#include <QScrollArea>
#include <QShortcut>
#include <QSettings>
#include <QStackedWidget>
#include <QStatusBar>
#include <QTabBar>
#include <QVBoxLayout>

namespace {

ads::CDockWidget* dock(ads::CDockManager& manager, const char* name, const QString& title, QWidget* content)
{
    auto* panel = new ads::CDockWidget(&manager, title);
    panel->setObjectName(QString::fromLatin1(name));
    // Panes are shown and hidden from the View menu, like any sidebar; they have no close button.
    panel->setFeature(ads::CDockWidget::DockWidgetClosable, false);
    content->setBackgroundRole(QPalette::Base);
    content->setAutoFillBackground(true);
    panel->setWidget(content, ads::CDockWidget::ForceNoScrollArea);
    return panel;
}

QStringList readableFiles(const QMimeData* data)
{
    QStringList files;
    if (data && data->hasUrls()) {
        for (const QUrl& url : data->urls()) {
            if (url.isLocalFile() && folio::MainViewModel::isReadable(url.toLocalFile())) {
                files << url.toLocalFile();
            }
        }
    }
    return files;
}

QString zoomText(double zoom, double scale)
{
    if (zoom == folio::PageLayout::fitWidth) {
        return QStringLiteral("Fit width");
    }
    if (zoom == folio::PageLayout::fitPage) {
        return QStringLiteral("Fit page");
    }
    if (zoom == folio::PageLayout::actualSize) {
        return scale < 0.995 ? QStringLiteral("Actual size (fitted, %1%)").arg(qRound(scale * 100))
                             : QStringLiteral("Actual size");
    }
    return QStringLiteral("%1%").arg(qRound(zoom * 100));
}

}

folio::ui::MainWindow::MainWindow(MainViewModel& viewModel, QWidget* parent)
    : QMainWindow(parent)
    , viewModel_(viewModel)
{
    setMinimumSize(800, 500);
    setAcceptDrops(true);

    // A pane's title bar shows no close button it cannot use (the panes are not closable).
    ads::CDockManager::setConfigFlag(ads::CDockManager::DockAreaHideDisabledButtons, true);
    docks_ = new ads::CDockManager(this);
    docks_->setCentralWidget(dock(*docks_, "books", QStringLiteral("Books"), buildCentral()));
    buildDocks();
    titania::styleDockManager(*docks_);

    status_ = new QLabel(viewModel_.status(), this);
    location_ = new QLabel(this);
    zoom_ = new QLabel(this);
    statusBar()->addWidget(status_, 1);
    statusBar()->addPermanentWidget(location_);
    statusBar()->addPermanentWidget(zoom_);

    buildMenus();
    connect(viewModel_.readingSettings(), &ReadingSettings::changed, this, &MainWindow::updateActions);

    connect(&viewModel_, &MainViewModel::statusChanged, this, [this] { status_->setText(viewModel_.status()); });
    connect(&viewModel_, &MainViewModel::tabInserted, this, &MainWindow::insertTab);
    connect(&viewModel_, &MainViewModel::tabRemoved, this, &MainWindow::removeTab);
    connect(&viewModel_, &MainViewModel::tabChanged, this, &MainWindow::updateTab);
    connect(&viewModel_, &MainViewModel::currentChanged, this, &MainWindow::currentChanged);
    connect(&viewModel_, &MainViewModel::tabMoved, this, [this](int from, int to) {
        BookPane* pane = panes_[static_cast<std::size_t>(from)];
        panes_.erase(panes_.begin() + from);
        panes_.insert(panes_.begin() + to, pane);
    });
    connect(&viewModel_, &MainViewModel::openFailed, this,
        [this](const QString& path, const BookViewModel::Problem& problem) {
            const QString text = QStringLiteral("%1: %2").arg(QFileInfo(path).fileName(), problem.message);
            // Folio does not remove DRM: it names the app that opens the book and offers Open with.
            if (problem.kind == core::ErrorKind::Drm) {
                problemAction_ = [this, path] { openWithAnotherApp(path, this); };
                problem_->show(problem.title, text, QStringLiteral("Open with another app…"));
            } else {
                problemAction_ = {};
                problem_->show(problem.title, text);
            }
        });
    connect(problem_, &MessageStrip::actionClicked, this, [this] {
        problem_->hide();
        if (const auto action = std::exchange(problemAction_, {})) {
            action();
        }
    });
    connect(&viewModel_, &MainViewModel::problem, this,
        [this](const QString& title, const QString& message) { problem_->show(title, message); });
    connect(&viewModel_, &MainViewModel::reopenSkipped, this, [this](int count) {
        showNotice(QStringLiteral("Books not reopened"),
            QStringLiteral("Folio closed while reopening %1 last time, so they were left closed this time.")
                .arg(count == 1 ? QStringLiteral("a book") : QStringLiteral("%1 books").arg(count)),
            QStringLiteral("Reopen"), [this] { viewModel_.reopenSkippedBooks(); });
    });
    connect(notice_, &MessageStrip::actionClicked, this, [this] {
        notice_->hide();
        if (const auto action = std::exchange(noticeAction_, {})) {
            action();
        }
    });
    connect(&viewModel_, &MainViewModel::browseBooks, this, [this](const QStringList& paths, const QString& description) {
        if (paths.isEmpty()) {
            showNotice(QStringLiteral("Nothing to browse"), QStringLiteral("No other books were found."));
        } else if (BrowseWindow* window = browse()) {
            window->showBooks(paths, description);
            window->present();
        }
    });
    connect(&viewModel_, &MainViewModel::exportStarted, this, [this](const QString& path) {
        showNotice(QStringLiteral("Exporting"), QStringLiteral("Writing %1\u2026").arg(QFileInfo(path).fileName()));
        updateActions();
    });
    connect(&viewModel_, &MainViewModel::exported, this, [this](const QString& title, const QString& path) {
        showNotice(QStringLiteral("Exported"),
            QStringLiteral("%1 was saved as %2.").arg(title, QFileInfo(path).fileName()),
            QStringLiteral("Show in folder"), [path] { showInFolder(path); });
        updateActions();
    });
    connect(&viewModel_, &MainViewModel::exportFailed, this, [this](const QString& path, const QString& message) {
        notice_->hide();
        problem_->show(QStringLiteral("Not exported"), QStringLiteral("%1: %2").arg(QFileInfo(path).fileName(), message));
        updateActions();
    });
    connect(&viewModel_, &MainViewModel::recentChanged, this, [this] {
        const bool any = viewModel_.recentBooks()->rowCount() > 0;
        recentList_->setVisible(any);
        clearRecent_->setVisible(any);
        recentEmpty_->setText(viewModel_.recentProblem().isEmpty()
                ? QStringLiteral("Books you open appear here, with your place in each.")
                : viewModel_.recentProblem());
        recentEmpty_->setVisible(!any || !viewModel_.recentProblem().isEmpty());
    });

    restoreLayout();
    currentChanged(-1);
}

folio::ui::MainWindow::~MainWindow() = default;

QWidget* folio::ui::MainWindow::buildCentral()
{
    auto* central = new QWidget;
    auto* layout = new QVBoxLayout(central);
    layout->setContentsMargins(0, 0, 0, 0);
    layout->setSpacing(0);

    problem_ = new MessageStrip(MessageStrip::Kind::error, central);
    notice_ = new MessageStrip(MessageStrip::Kind::info, central);
    layout->addWidget(problem_);
    layout->addWidget(notice_);

    tabs_ = new QTabBar(central);
    tabs_->setDocumentMode(true);
    tabs_->setTabsClosable(true);
    tabs_->setMovable(true);
    tabs_->setExpanding(false);
    tabs_->setElideMode(Qt::ElideRight);
    tabs_->setUsesScrollButtons(true);
    tabs_->setAccessibleName(QStringLiteral("Open books"));
    tabs_->hide();
    tabs_->installEventFilter(this);
    layout->addWidget(tabs_);

    stack_ = new QStackedWidget(central);
    startPage_ = buildStartPage();
    stack_->addWidget(startPage_);
    layout->addWidget(stack_, 1);

    connect(tabs_, &QTabBar::currentChanged, this, [this](int index) {
        if (!syncingTabs_) {
            viewModel_.select(index);
        }
    });
    connect(tabs_, &QTabBar::tabCloseRequested, this, [this](int index) { viewModel_.close(index); });
    connect(tabs_, &QTabBar::tabMoved, this, [this](int from, int to) {
        if (!syncingTabs_) {
            viewModel_.moveTab(from, to);
        }
    });
    return central;
}

QWidget* folio::ui::MainWindow::buildStartPage()
{
    auto* page = new QWidget;
    auto* outer = new QHBoxLayout(page);
    auto* column = new QVBoxLayout;
    column->setContentsMargins(24, 48, 24, 24);
    column->setSpacing(8);

    auto* heading = new QLabel(QStringLiteral("No book open"), page);
    QFont font = heading->font();
    font.setPointSizeF(font.pointSizeF() * 1.5);
    font.setWeight(QFont::DemiBold);
    heading->setFont(font);
    column->addWidget(heading);
    column->addWidget(new QLabel(QStringLiteral("Open a book, or drop one on this window."), page));

    auto* open = new QPushButton(titania::fluentIcon(titania::glyph::open), QStringLiteral("Open…"), page);
    open->setDefault(true);
    connect(open, &QPushButton::clicked, this, &MainWindow::openFiles);
    auto* buttons = new QHBoxLayout;
    buttons->addWidget(open);
    buttons->addStretch();
    column->addLayout(buttons);

    auto* recentHeading = new QLabel(QStringLiteral("Recent books"), page);
    QFont section = recentHeading->font();
    section.setPointSizeF(section.pointSizeF() * 1.25);
    section.setWeight(QFont::DemiBold);
    recentHeading->setFont(section);
    column->addSpacing(16);
    column->addWidget(recentHeading);

    recentEmpty_ = new QLabel(QStringLiteral("Books you open appear here, with your place in each."), page);
    recentEmpty_->setWordWrap(true);
    recentEmpty_->setForegroundRole(QPalette::PlaceholderText);
    column->addWidget(recentEmpty_);

    recentList_ = new QListView(page);
    recentList_->setModel(viewModel_.recentBooks());
    recentList_->setEditTriggers(QAbstractItemView::NoEditTriggers);
    recentList_->setAccessibleName(QStringLiteral("Recent books"));
    recentList_->setWordWrap(true);
    recentList_->hide();
    column->addWidget(recentList_, 1);
    connect(recentList_, &QListView::activated, this,
        [this](const QModelIndex& index) { viewModel_.open({viewModel_.recentBooks()->path(index.row())}); });

    clearRecent_ = new QPushButton(titania::fluentIcon(titania::glyph::del), QStringLiteral("Clear recent books"), page);
    clearRecent_->hide();
    connect(clearRecent_, &QPushButton::clicked, &viewModel_, &MainViewModel::clearRecent);
    auto* clearRow = new QHBoxLayout;
    clearRow->addWidget(clearRecent_);
    clearRow->addStretch();
    column->addLayout(clearRow);
    column->addStretch();

    auto* holder = new QWidget(page);
    holder->setLayout(column);
    holder->setMaximumWidth(720);
    outer->addWidget(holder, 1);
    outer->addStretch(0);
    return page;
}

void folio::ui::MainWindow::buildDocks()
{
    contents_ = new ContentsPane;
    contentsDock_ = dock(*docks_, "contents", QStringLiteral("Contents"), contents_);
    docks_->addDockWidget(ads::LeftDockWidgetArea, contentsDock_);
    connect(contents_, &ContentsPane::entryActivated, this, [this](int target, const QString& anchor) {
        if (ReaderPane* view = reader()) {
            view->goToEntry(target, anchor);
            readerWidget()->setFocus();
        }
    });

    search_ = new SearchPane;
    searchDock_ = dock(*docks_, "search", QStringLiteral("Search"), search_);
    docks_->addDockWidget(ads::RightDockWidgetArea, searchDock_);
    searchDock_->toggleView(false);
}

void folio::ui::MainWindow::buildMenus()
{
    QWidget* bookArea = stack_;
    const auto bookShortcut = [bookArea](QAction* action) {
        // Keys such as arrows and Home act on the pages only, never on a text field or a pane.
        action->setShortcutContext(Qt::WidgetWithChildrenShortcut);
        bookArea->addAction(action);
    };

    QMenu* file = menuBar()->addMenu(QStringLiteral("&File"));
    QAction* open = file->addAction(titania::fluentIcon(titania::glyph::open), QStringLiteral("Open…"));
    open->setShortcut(QKeySequence::Open);
    connect(open, &QAction::triggered, this, &MainWindow::openFiles);
    recentMenu_ = file->addMenu(QStringLiteral("Open recent"));
    connect(recentMenu_, &QMenu::aboutToShow, this, &MainWindow::fillRecentMenu);
    QMenu* browseMenu = file->addMenu(QStringLiteral("Browse"));
    connect(browseMenu->addAction(QStringLiteral("Choose books\u2026")), &QAction::triggered, this,
        &MainWindow::browseChosen);
    browseType_ = browseMenu->addAction(QStringLiteral("Books of this type in this folder"));
    connect(browseType_, &QAction::triggered, this, [this] {
        if (BookViewModel* current = book(); current && current->state() == BookViewModel::State::Open) {
            viewModel_.findBooksLike(*current, false);
        }
    });
    browseName_ = browseMenu->addAction(QStringLiteral("Books with this name in this folder"));
    connect(browseName_, &QAction::triggered, this, [this] {
        if (BookViewModel* current = book(); current && current->state() == BookViewModel::State::Open) {
            viewModel_.findBooksLike(*current, true);
        }
    });
    connect(browseMenu->addAction(QStringLiteral("Find books in a folder\u2026")), &QAction::triggered, this,
        &MainWindow::browseFolder);
    connect(browseMenu->addAction(QStringLiteral("Watched folders")), &QAction::triggered, this,
        &MainWindow::browseWatchedFolders);
    export_ = file->addAction(QStringLiteral("Export\u2026"));
    export_->setShortcut(QKeySequence(Qt::CTRL | Qt::Key_E));
    connect(export_, &QAction::triggered, this, &MainWindow::exportBook);
    file->addSeparator();
    closeBook_ = file->addAction(QStringLiteral("Close book"));
    closeBook_->setShortcuts({QKeySequence(Qt::CTRL | Qt::Key_W), QKeySequence(Qt::CTRL | Qt::Key_F4)});
    connect(closeBook_, &QAction::triggered, this, [this] { viewModel_.close(viewModel_.currentIndex()); });
    closeOthers_ = file->addAction(QStringLiteral("Close other books"));
    connect(closeOthers_, &QAction::triggered, this, [this] { viewModel_.closeOthers(viewModel_.currentIndex()); });
    closeAll_ = file->addAction(QStringLiteral("Close all books"));
    connect(closeAll_, &QAction::triggered, &viewModel_, &MainViewModel::closeAll);
    file->addSeparator();
    QAction* settings = file->addAction(titania::fluentIcon(titania::glyph::settings), QStringLiteral("Settings"));
    settings->setShortcut(QKeySequence(Qt::CTRL | Qt::Key_Comma));
    connect(settings, &QAction::triggered, this, &MainWindow::showSettings);
    file->addSeparator();
    QAction* exit = file->addAction(QStringLiteral("E&xit"));
    connect(exit, &QAction::triggered, this, &QWidget::close);

    QMenu* edit = menuBar()->addMenu(QStringLiteral("&Edit"));
    copy_ = edit->addAction(QStringLiteral("Copy"));
    copy_->setShortcut(QKeySequence::Copy);
    bookShortcut(copy_);
    connect(copy_, &QAction::triggered, this, [this] {
        if (ReaderPane* view = reader()) {
            view->copySelection();
        }
    });
    edit->addSeparator();
    find_ = edit->addAction(titania::fluentIcon(titania::glyph::search), QStringLiteral("Find…"));
    find_->setShortcut(QKeySequence::Find);
    connect(find_, &QAction::triggered, this, [this] {
        searchDock_->toggleView(true);
        searchDock_->raise();
        search_->focusQuery();
    });
    findNext_ = edit->addAction(QStringLiteral("Find next"));
    findNext_->setShortcut(QKeySequence(Qt::Key_F3));
    connect(findNext_, &QAction::triggered, this, [this] {
        if (BookViewModel* current = book()) {
            current->stepHit(1);
        }
    });
    findPrevious_ = edit->addAction(QStringLiteral("Find previous"));
    findPrevious_->setShortcut(QKeySequence(Qt::SHIFT | Qt::Key_F3));
    connect(findPrevious_, &QAction::triggered, this, [this] {
        if (BookViewModel* current = book()) {
            current->stepHit(-1);
        }
    });

    QMenu* view = menuBar()->addMenu(QStringLiteral("&View"));
    QAction* contents = contentsDock_->toggleViewAction();
    contents->setShortcut(QKeySequence(Qt::CTRL | Qt::Key_B));
    view->addAction(contents);
    view->addAction(searchDock_->toggleViewAction());
    view->addSeparator();
    zoomIn_ = view->addAction(QStringLiteral("Zoom in"));
    zoomIn_->setShortcuts({QKeySequence::ZoomIn, QKeySequence(Qt::CTRL | Qt::Key_Equal)});
    connect(zoomIn_, &QAction::triggered, this, [this] {
        if (ReaderPane* pageView = reader()) {
            pageView->zoomIn();
        }
    });
    zoomOut_ = view->addAction(QStringLiteral("Zoom out"));
    zoomOut_->setShortcut(QKeySequence::ZoomOut);
    connect(zoomOut_, &QAction::triggered, this, [this] {
        if (ReaderPane* pageView = reader()) {
            pageView->zoomOut();
        }
    });
    actualSize_ = view->addAction(QStringLiteral("Actual size"));
    actualSize_->setCheckable(true);
    actualSize_->setShortcut(QKeySequence(Qt::CTRL | Qt::Key_0));
    connect(actualSize_, &QAction::triggered, this, [this] {
        if (BookViewModel* current = book(); current && current->reflowable()) {
            viewModel_.readingSettings()->setTextSize(ReadingStyle::defaultTextSize);
        } else if (current) {
            current->setZoom(PageLayout::actualSize);
        }
        updateActions();
    });
    fitWidth_ = view->addAction(QStringLiteral("Fit width"));
    fitWidth_->setCheckable(true);
    fitWidth_->setShortcut(QKeySequence(Qt::CTRL | Qt::Key_1));
    connect(fitWidth_, &QAction::triggered, this, [this] {
        if (BookViewModel* current = book()) {
            current->setZoom(PageLayout::fitWidth);
        }
        updateActions();
    });
    fitPage_ = view->addAction(QStringLiteral("Fit page"));
    fitPage_->setCheckable(true);
    fitPage_->setShortcut(QKeySequence(Qt::CTRL | Qt::Key_2));
    connect(fitPage_, &QAction::triggered, this, [this] {
        if (BookViewModel* current = book()) {
            current->setZoom(PageLayout::fitPage);
        }
        updateActions();
    });
    view->addSeparator();
    twoPages_ = view->addAction(QStringLiteral("Two pages"));
    twoPages_->setCheckable(true);
    connect(twoPages_, &QAction::triggered, this, [this](bool on) {
        if (BookViewModel* current = book(); current && current->reflowable()) {
            viewModel_.readingSettings()->setTwoPages(on);
        } else if (current) {
            current->setTwoPages(on);
        }
    });
    rightToLeft_ = view->addAction(QStringLiteral("Right to left"));
    rightToLeft_->setCheckable(true);
    connect(rightToLeft_, &QAction::triggered, this, [this](bool on) {
        if (BookViewModel* current = book()) {
            current->setRightToLeft(on);
        }
    });
    view->addSeparator();
    nextTab_ = view->addAction(QStringLiteral("Next tab"));
    nextTab_->setShortcuts({QKeySequence(Qt::CTRL | Qt::Key_Tab), QKeySequence(Qt::CTRL | Qt::Key_PageDown)});
    connect(nextTab_, &QAction::triggered, this,
        [this] { viewModel_.select((viewModel_.currentIndex() + 1) % viewModel_.count()); });
    previousTab_ = view->addAction(QStringLiteral("Previous tab"));
    previousTab_->setShortcuts(
        {QKeySequence(Qt::CTRL | Qt::SHIFT | Qt::Key_Tab), QKeySequence(Qt::CTRL | Qt::Key_PageUp)});
    connect(previousTab_, &QAction::triggered, this, [this] {
        viewModel_.select((viewModel_.currentIndex() + viewModel_.count() - 1) % viewModel_.count());
    });
    view->addSeparator();
    fullScreen_ = view->addAction(QStringLiteral("Full screen"));
    fullScreen_->setCheckable(true);
    fullScreen_->setShortcut(QKeySequence(Qt::Key_F11));
    connect(fullScreen_, &QAction::triggered, this, &MainWindow::toggleFullScreen);
    addAction(fullScreen_);
    // Escape leaves full screen; otherwise it stays with the field or pane that has focus.
    leaveFullScreen_ = new QShortcut(QKeySequence(Qt::Key_Escape), this, this, &MainWindow::toggleFullScreen);
    leaveFullScreen_->setEnabled(false);

    QMenu* bookMenu = menuBar()->addMenu(QStringLiteral("&Book"));
    // Right and Left follow the pages: when they run right to left, Left turns forward.
    const auto bookAction = [&](const QString& text, const QList<QKeySequence>& keys, void (ReaderPane::*move)(),
                                void (ReaderPane::*mirrored)() = nullptr) {
        QAction* action = bookMenu->addAction(text);
        action->setShortcuts(keys);
        bookShortcut(action);
        connect(action, &QAction::triggered, this, [this, move, mirrored] {
            if (ReaderPane* pageView = reader()) {
                (pageView->*(mirrored && readingRightToLeft() ? mirrored : move))();
            }
        });
        bookActions_.push_back(action);
        return action;
    };
    bookAction(QStringLiteral("Next page"), {QKeySequence(Qt::Key_Right)}, &ReaderPane::nextPage, &ReaderPane::previousPage);
    bookAction(QStringLiteral("Previous page"), {QKeySequence(Qt::Key_Left)}, &ReaderPane::previousPage, &ReaderPane::nextPage);
    bookMenu->addSeparator();
    bookAction(QStringLiteral("Next chapter"), {QKeySequence(Qt::CTRL | Qt::Key_Right)}, &ReaderPane::nextChapter,
        &ReaderPane::previousChapter);
    bookAction(QStringLiteral("Previous chapter"), {QKeySequence(Qt::CTRL | Qt::Key_Left)}, &ReaderPane::previousChapter,
        &ReaderPane::nextChapter);
    bookMenu->addSeparator();
    bookAction(QStringLiteral("Beginning of book"), {QKeySequence(Qt::Key_Home), QKeySequence(Qt::CTRL | Qt::Key_Home)},
        &ReaderPane::goToStart);
    bookAction(QStringLiteral("End of book"), {QKeySequence(Qt::Key_End), QKeySequence(Qt::CTRL | Qt::Key_End)},
        &ReaderPane::goToEnd);
    bookMenu->addSeparator();
    goToPage_ = bookMenu->addAction(QStringLiteral("Go to page…"));
    goToPage_->setShortcut(QKeySequence(Qt::CTRL | Qt::Key_G));
    connect(goToPage_, &QAction::triggered, this, &MainWindow::goToPage);
    bookMenu->addSeparator();
    readAll_ = bookMenu->addAction(QStringLiteral("Read text of all pages"));
    readAll_->setCheckable(true);
    connect(readAll_, &QAction::triggered, this, [this](bool on) {
        if (BookViewModel* current = book(); current && current->ocr()) {
            current->ocr()->setReadingAll(on);
        }
    });

    QMenu* help = menuBar()->addMenu(QStringLiteral("&Help"));
    QAction* shortcuts = help->addAction(QStringLiteral("Keyboard shortcuts"));
    shortcuts->setShortcut(QKeySequence::HelpContents);
    connect(shortcuts, &QAction::triggered, this, &MainWindow::showShortcuts);
    help->addSeparator();
    QAction* about = help->addAction(QStringLiteral("&About %1").arg(titania::identity().name));
    connect(about, &QAction::triggered, this, [this] { titania::showAbout(this); });
}

void folio::ui::MainWindow::fillRecentMenu()
{
    recentMenu_->clear();
    const auto* recent = viewModel_.recentBooks();
    const int count = std::min(recent->rowCount(), 10);
    for (int row = 0; row < count; ++row) {
        const QModelIndex index = recent->index(row);
        QAction* action = recentMenu_->addAction(index.data().toString().replace(QLatin1Char('&'), QStringLiteral("&&")));
        action->setToolTip(recent->path(row));
        action->setEnabled(index.data(RecentBooksModel::ExistsRole).toBool());
        connect(action, &QAction::triggered, this, [this, path = recent->path(row)] { viewModel_.open({path}); });
    }
    if (count == 0) {
        recentMenu_->addAction(QStringLiteral("No recent books"))->setEnabled(false);
        return;
    }
    recentMenu_->addSeparator();
    recentMenu_->addAction(QStringLiteral("Clear recent books"), &viewModel_, &MainViewModel::clearRecent);
}

void folio::ui::MainWindow::openFiles()
{
    QSettings settings;
    const QString folder = settings.value(QStringLiteral("window/openFolder")).toString();
    const QStringList files =
        QFileDialog::getOpenFileNames(this, QStringLiteral("Open"), folder, MainViewModel::openFilter());
    if (files.isEmpty()) {
        return;
    }
    settings.setValue(QStringLiteral("window/openFolder"), QFileInfo(files.front()).absolutePath());
    viewModel_.open(files);
}

void folio::ui::MainWindow::goToPage()
{
    BookViewModel* current = book();
    PageView* view = pages();
    if (!current || !view) {
        return;
    }
    bool ok = false;
    const int page = QInputDialog::getInt(this, QStringLiteral("Go to page"),
        QStringLiteral("Page (1 to %1):").arg(current->pageCount()), current->currentPage() + 1, 1,
        current->pageCount(), 1, &ok);
    if (ok) {
        view->goToPage(page - 1);
        view->setFocus();
    }
}

folio::ui::BrowseWindow* folio::ui::MainWindow::browse()
{
    if (!viewModel_.core()) {
        return nullptr;
    }
    if (!browse_) {
        browse_ = new BrowseWindow(viewModel_);
        connect(browse_, &BrowseWindow::openRequested, this, [this](const QString& path) {
            viewModel_.open({path});
            present();
        });
    }
    return browse_;
}

QString folio::ui::MainWindow::suggestedFolder() const
{
    if (const BookViewModel* current = book()) {
        return QFileInfo(current->path()).absolutePath();
    }
    for (const QString& folder : QSettings().value(keys::watchFolders).toStringList()) {
        if (QFileInfo(folder).isDir()) {
            return folder;
        }
    }
    return {};
}

folio::ui::BrowseWindow* folio::ui::MainWindow::browseBooks(const QStringList& paths, const QString& description)
{
    BrowseWindow* window = browse();
    if (window) {
        window->showBooks(paths, description);
        window->present();
    }
    return window;
}

void folio::ui::MainWindow::browseChosen()
{
    const QStringList paths =
        QFileDialog::getOpenFileNames(this, QStringLiteral("Choose books"), suggestedFolder(), MainViewModel::openFilter());
    if (!paths.isEmpty()) {
        if (BrowseWindow* window = browse()) {
            window->showBooks(paths, paths.size() == 1 ? QStringLiteral("1 chosen book") : QStringLiteral("chosen books"));
            window->present();
        }
    }
}

void folio::ui::MainWindow::browseFolder()
{
    QString start;
    for (const QString& folder : QSettings().value(keys::watchFolders).toStringList()) {
        if (QFileInfo(folder).isDir()) {
            start = folder;
            break;
        }
    }
    if (start.isEmpty()) {
        start = suggestedFolder();
    }
    const QString folder = QFileDialog::getExistingDirectory(this, QStringLiteral("Find books in a folder"), start);
    if (!folder.isEmpty()) {
        if (BrowseWindow* window = browse()) {
            window->showFolder(folder);
            window->present();
        }
    }
}

void folio::ui::MainWindow::browseWatchedFolders()
{
    const QStringList folders = QSettings().value(keys::watchFolders).toStringList();
    if (folders.isEmpty()) {
        showSettings();
    } else if (BrowseWindow* window = browse()) {
        window->showWatchedFolders(folders);
        window->present();
    }
}

QWidget* folio::ui::MainWindow::buildWatchedFolders(QWidget* parent)
{
    auto* box = new QWidget(parent);
    auto* column = new QVBoxLayout(box);
    column->setContentsMargins(0, 0, 0, 0);
    column->setSpacing(8);
    auto* about = new QLabel(QStringLiteral("File > Browse > Watched folders shows the books in these folders and their "
                                            "subfolders, and updates while it is open."),
        box);
    about->setWordWrap(true);
    column->addWidget(about);
    auto* list = new QComboBox(box);
    list->setAccessibleName(QStringLiteral("Watched folders"));
    list->setPlaceholderText(QStringLiteral("No watched folders"));
    column->addWidget(list);
    auto* buttons = new QHBoxLayout;
    buttons->setSpacing(8);
    auto* add = new QPushButton(QStringLiteral("Add folder\u2026"), box);
    auto* remove = new QPushButton(QStringLiteral("Remove folder"), box);
    remove->setToolTip(QStringLiteral("Stops watching the folder. Its files stay."));
    buttons->addWidget(add);
    buttons->addWidget(remove);
    buttons->addStretch(1);
    column->addLayout(buttons);

    const auto show = [list, remove](const QString& selected) {
        const QStringList folders = QSettings().value(keys::watchFolders).toStringList();
        list->clear();
        for (const QString& folder : folders) {
            list->addItem(QDir::toNativeSeparators(folder), folder);
        }
        list->setCurrentIndex(folders.isEmpty() ? -1 : std::max(0, list->findData(selected)));
        remove->setEnabled(!folders.isEmpty());
    };
    const auto save = [this](const QStringList& folders) {
        QSettings().setValue(keys::watchFolders, folders);
        if (browse_) {
            browse_->viewModel().updateWatchedFolders(folders);
        }
    };
    show({});
    connect(add, &QPushButton::clicked, box, [this, box, list, show, save] {
        const QString folder = QFileDialog::getExistingDirectory(
            box, QStringLiteral("Add a watched folder"), list->currentData().toString());
        if (folder.isEmpty()) {
            return;
        }
        QStringList folders = QSettings().value(keys::watchFolders).toStringList();
        const bool known = std::ranges::any_of(
            folders, [&](const QString& existing) { return QDir(existing) == QDir(folder); });
        if (!known) {
            folders << QDir::toNativeSeparators(folder);
            save(folders);
        }
        show(QDir::toNativeSeparators(folder));
    });
    connect(remove, &QPushButton::clicked, box, [list, show, save] {
        QStringList folders = QSettings().value(keys::watchFolders).toStringList();
        if (folders.removeAll(list->currentData().toString()) > 0) {
            save(folders);
        }
        show({});
    });
    return box;
}

void folio::ui::MainWindow::exportBook()
{
    BookViewModel* current = book();
    if (!current || current->state() != BookViewModel::State::Open || viewModel_.isExporting(*current)) {
        return;
    }
    const QString path = QFileDialog::getSaveFileName(this, QStringLiteral("Export"), viewModel_.exportPath(*current),
        viewModel_.exportFilter());
    if (!path.isEmpty()) {
        viewModel_.exportBook(*current, path);
    }
}

void folio::ui::MainWindow::watchOcr(BookViewModel* tab)
{
    OcrReader* ocr = tab->ocr();
    if (!ocr || ocr->property("watched").toBool()) {
        return;
    }
    ocr->setProperty("watched", true);
    connect(ocr, &OcrReader::changed, this, [this, tab] {
        if (tab == book()) {
            updateActions();
        }
    });
    connect(ocr, &OcrReader::unavailable, this, [this](const QString& message) {
        if (!ocrProblemShown_) {
            ocrProblemShown_ = true;
            problem_->show(QStringLiteral("Scanned pages cannot be read"), message);
        }
    });
}

void folio::ui::MainWindow::showNotice(
    const QString& title, const QString& text, const QString& actionText, std::function<void()> action)
{
    noticeAction_ = std::move(action);
    notice_->show(title, text, noticeAction_ ? actionText : QString());
}

void folio::ui::MainWindow::toggleFullScreen()
{
    if (isFullScreen()) {
        if (wasMaximized_) {
            showMaximized();
        } else {
            showNormal();
        }
    } else {
        wasMaximized_ = isMaximized();
        showFullScreen();
    }
    fullScreen_->setChecked(isFullScreen());
    leaveFullScreen_->setEnabled(isFullScreen());
}

bool folio::ui::MainWindow::readingRightToLeft() const
{
    const BookViewModel* current = book();
    return current && current->state() == BookViewModel::State::Open && current->isPaged() && current->rightToLeft();
}

void folio::ui::MainWindow::showShortcuts()
{
    static constexpr std::pair<const char*, const char*> rows[] = {
        {"Right / Left", "Next or previous page (the other way round when reading right to left)"},
        {"Page Down / Page Up, Space / Shift+Space",
            "Down or up a screen (PDF-style books); next or previous page (EPUB-style books)"},
        {"Down / Up", "Scroll a little (PDF-style books); next or previous page (EPUB-style books)"},
        {"Ctrl+Right / Ctrl+Left", "Next or previous chapter (PDF-style books) or section (EPUB-style books)"},
        {"Home / End", "Beginning or end of the book (also Ctrl+Home / Ctrl+End)"},
        {"Ctrl+G", "Go to a page (PDF-style books)"},
        {"Ctrl++ / Ctrl+- / Ctrl+0", "Zoom in, zoom out, actual size (EPUB-style books: text size)"},
        {"Ctrl+1 / Ctrl+2", "Fit width, fit page (PDF-style books)"},
        {"Ctrl+B", "Show or hide the Contents pane"},
        {"Ctrl+F", "Find text in the book"},
        {"F3 / Shift+F3", "Next or previous match"},
        {"Ctrl+C", "Copy the selected text; drag across a page to select, double-click for a word"},
        {"Ctrl+O", "Open books, each in its own tab"},
        {"Ctrl+E", "Export the book's text as Markdown, plain text or Word"},
        {"Ctrl+W", "Close the book in the current tab (also Ctrl+F4); a middle click on a tab also closes it"},
        {"Ctrl+Tab / Ctrl+Shift+Tab", "Next or previous tab (also Ctrl+Page Down / Ctrl+Page Up)"},
        {"F11", "Full screen; Escape leaves it"},
        {"Ctrl+,", "Settings"},
        {"F1", "This list"},
        {"Browse: drag a snapshot", "Move around the page"},
        {"Browse: Ctrl+wheel over a snapshot", "Zoom the snapshot"},
        {"Browse: wheel over the copy groups", "Previous or next group"},
    };
    QDialog dialog(this);
    dialog.setWindowTitle(QStringLiteral("Keyboard shortcuts"));
    auto* layout = new QVBoxLayout(&dialog);
    layout->setContentsMargins(12, 12, 12, 12);
    layout->setSpacing(12);
    auto* list = new QWidget;
    auto* grid = new QGridLayout(list);
    grid->setContentsMargins(0, 0, 0, 0);
    grid->setHorizontalSpacing(24);
    grid->setVerticalSpacing(8);
    grid->setColumnStretch(1, 1);
    QFont strong = dialog.font();
    strong.setWeight(QFont::DemiBold);
    int row = 0;
    for (const auto& [keys, action] : rows) {
        auto* key = new QLabel(QString::fromUtf8(keys), list);
        key->setFont(strong);
        key->setWordWrap(true);
        key->setMaximumWidth(240);
        auto* text = new QLabel(QString::fromUtf8(action), list);
        text->setWordWrap(true);
        grid->addWidget(key, row, 0, Qt::AlignTop);
        grid->addWidget(text, row, 1, Qt::AlignTop);
        ++row;
    }
    auto* scroll = new QScrollArea(&dialog);
    scroll->setFrameShape(QFrame::NoFrame);
    scroll->setWidgetResizable(true);
    scroll->setWidget(list);
    layout->addWidget(scroll, 1);
    auto* buttons = new QDialogButtonBox(QDialogButtonBox::Close, &dialog);
    connect(buttons, &QDialogButtonBox::rejected, &dialog, &QDialog::reject);
    layout->addWidget(buttons);
    dialog.resize(720, 600);
    dialog.exec();
}

bool folio::ui::MainWindow::eventFilter(QObject* watched, QEvent* event)
{
    // A middle click on a tab closes its book.
    if (watched == tabs_ && event->type() == QEvent::MouseButtonRelease) {
        const auto* mouse = static_cast<QMouseEvent*>(event);
        if (mouse->button() == Qt::MiddleButton) {
            if (const int index = tabs_->tabAt(mouse->position().toPoint()); index >= 0) {
                viewModel_.close(index);
                return true;
            }
        }
    }
    return QMainWindow::eventFilter(watched, event);
}

void folio::ui::MainWindow::insertTab(int index)
{
    BookViewModel* tab = viewModel_.book(index);
    auto* pane = new BookPane(*tab, stack_);
    stack_->addWidget(pane);
    panes_.insert(panes_.begin() + index, pane);
    connect(pane, &BookPane::renderProblem, this, [this](const QString& message) {
        problem_->show(QStringLiteral("A page could not be drawn"), message);
    });
    connect(tab, &BookViewModel::placeChanged, this, [this, tab] {
        if (tab == book()) {
            updatePlace();
        }
    });
    connect(tab, &BookViewModel::stateChanged, this, [this, tab] { watchOcr(tab); });
    watchOcr(tab);
    connect(tab, &BookViewModel::layoutChanged, this, [this, tab] {
        if (tab == book()) {
            updateActions();
        }
    });
    connect(tab, &BookViewModel::selectionChanged, this, [this, tab] {
        if (tab == book()) {
            updateActions();
        }
    });
    connect(tab, &BookViewModel::searchChanged, this, [this, tab] {
        if (tab == book()) {
            updateActions();
        }
    });
    syncingTabs_ = true;
    tabs_->insertTab(index, tab->title());
    tabs_->setTabToolTip(index, tab->path());
    tabs_->setVisible(true);
    syncingTabs_ = false;
}

void folio::ui::MainWindow::removeTab(int index)
{
    BookPane* pane = panes_[static_cast<std::size_t>(index)];
    panes_.erase(panes_.begin() + index);
    syncingTabs_ = true;
    tabs_->removeTab(index);
    tabs_->setVisible(tabs_->count() > 0);
    syncingTabs_ = false;
    stack_->removeWidget(pane);
    pane->deleteLater();
}

void folio::ui::MainWindow::updateTab(int index)
{
    if (BookViewModel* tab = viewModel_.book(index)) {
        tabs_->setTabText(index, tab->title());
        tabs_->setTabToolTip(index, tab->path());
    }
    if (index == viewModel_.currentIndex()) {
        currentChanged(index);
    }
}

void folio::ui::MainWindow::currentChanged(int index)
{
    syncingTabs_ = true;
    tabs_->setCurrentIndex(index);
    syncingTabs_ = false;
    BookPane* pane = index >= 0 && index < static_cast<int>(panes_.size()) ? panes_[static_cast<std::size_t>(index)]
                                                                          : nullptr;
    stack_->setCurrentWidget(pane ? static_cast<QWidget*>(pane) : startPage_);
    contents_->setBook(book());
    search_->setBook(book());
    if (QWidget* view = readerWidget(); view && isActiveWindow()) {
        view->setFocus();
    }
    updateTitle();
    updateActions();
    updatePlace();
}

void folio::ui::MainWindow::updateTitle()
{
    const QString app = titania::identity().name;
    const BookViewModel* current = book();
    if (!current) {
        setWindowTitle(app);
        return;
    }
    const QString format = current->formatName();
    setWindowTitle(format.isEmpty() ? QStringLiteral("%1 - %2").arg(current->title(), app)
                                    : QStringLiteral("%1 (%2) - %3").arg(current->title(), format, app));
}

void folio::ui::MainWindow::updateActions()
{
    BookViewModel* current = book();
    const bool any = viewModel_.count() > 0;
    const bool open = current && current->state() == BookViewModel::State::Open;
    const bool reflowable = open && current->reflowable();
    const bool paged = open && current->isPaged();
    closeBook_->setEnabled(any);
    closeOthers_->setEnabled(viewModel_.count() > 1);
    closeAll_->setEnabled(any);
    nextTab_->setEnabled(viewModel_.count() > 1);
    previousTab_->setEnabled(viewModel_.count() > 1);
    copy_->setEnabled(reflowable || (paged && current->hasSelection()));
    find_->setEnabled(paged || reflowable);
    const bool hits = open && !current->searchResults()->hits().empty();
    findNext_->setEnabled(hits);
    findPrevious_->setEnabled(hits);
    for (QAction* action : {fitWidth_, fitPage_, rightToLeft_}) {
        action->setEnabled(paged);
    }
    for (QAction* action : {zoomIn_, zoomOut_, actualSize_, twoPages_}) {
        action->setEnabled(paged || reflowable);
    }
    for (QAction* action : bookActions_) {
        action->setEnabled(paged || reflowable);
    }
    goToPage_->setEnabled(paged);
    export_->setEnabled(open && !viewModel_.isExporting(*current));
    browseType_->setEnabled(open);
    browseName_->setEnabled(open);
    const OcrReader* ocr = open ? current->ocr() : nullptr;
    readAll_->setEnabled(ocr && !ocr->stopped());
    readAll_->setChecked(ocr && ocr->readingAll());
    const ReadingSettings& reading = *viewModel_.readingSettings();
    const double zoom = paged ? current->zoom() : -100;
    actualSize_->setChecked(paged ? zoom == PageLayout::actualSize
                                  : reflowable && reading.textSize() == ReadingStyle::defaultTextSize);
    fitWidth_->setChecked(zoom == PageLayout::fitWidth);
    fitPage_->setChecked(zoom == PageLayout::fitPage);
    twoPages_->setChecked(paged ? current->twoPages() : reflowable && reading.twoPages());
    rightToLeft_->setChecked(paged && current->rightToLeft());
    updatePlace();
}

void folio::ui::MainWindow::updatePlace()
{
    const BookViewModel* current = book();
    const bool open = current && current->state() == BookViewModel::State::Open;
    const bool paged = open && current->isPaged();
    const bool reflowable = open && current->reflowable();
    QString location = open ? current->location() : QString();
    if (const OcrReader* ocr = open ? current->ocr() : nullptr; ocr && !ocr->status().isEmpty()) {
        location = location.isEmpty() ? ocr->status() : QStringLiteral("%1 \u00b7 %2").arg(location, ocr->status());
    }
    location_->setText(location);
    if (paged) {
        zoom_->setText(zoomText(current->zoom(), current->effectiveScale()));
    } else if (reflowable) {
        zoom_->setText(QStringLiteral("Text size %1").arg(viewModel_.readingSettings()->textSize()));
    } else {
        zoom_->clear();
    }
    location_->setVisible(!location_->text().isEmpty());
    zoom_->setVisible(paged || reflowable);
}

folio::BookViewModel* folio::ui::MainWindow::book() const
{
    return viewModel_.currentBook();
}

folio::ui::ReaderPane* folio::ui::MainWindow::reader() const
{
    const int index = viewModel_.currentIndex();
    return index >= 0 && index < static_cast<int>(panes_.size()) ? panes_[static_cast<std::size_t>(index)]->reader()
                                                                 : nullptr;
}

QWidget* folio::ui::MainWindow::readerWidget() const
{
    const int index = viewModel_.currentIndex();
    return index >= 0 && index < static_cast<int>(panes_.size())
        ? panes_[static_cast<std::size_t>(index)]->readerWidget()
        : nullptr;
}

folio::ui::PageView* folio::ui::MainWindow::pages() const
{
    const int index = viewModel_.currentIndex();
    return index >= 0 && index < static_cast<int>(panes_.size()) ? panes_[static_cast<std::size_t>(index)]->pageView()
                                                                 : nullptr;
}

void folio::ui::MainWindow::showSettings()
{
    if (!settings_) {
        settings_ = new titania::SettingsWindow(this);
        auto* reopen = new QCheckBox(QStringLiteral("Reopen the books that were open when Folio closed"), settings_);
        reopen->setChecked(viewModel_.reopenBooks());
        connect(reopen, &QCheckBox::toggled, &viewModel_, &MainViewModel::setReopenBooks);
        QVBoxLayout* reading = settings_->addSection(QStringLiteral("Reading"));
        reading->addWidget(reopen);
        auto* scanned = new QCheckBox(QStringLiteral("Read the text of scanned pages as they are shown"), settings_);
        scanned->setChecked(viewModel_.readingSettings()->readScannedText());
        connect(scanned, &QCheckBox::toggled, viewModel_.readingSettings(), &ReadingSettings::setReadScannedText);
        reading->addWidget(scanned);
        reading->addWidget(buildReflowableSettings(settings_));
        QVBoxLayout* watched = settings_->addSection(QStringLiteral("Watched folders"));
        watched->addWidget(buildWatchedFolders(settings_));
        QVBoxLayout* apps = settings_->addSection(QStringLiteral("Default apps"));
        auto* about = new QLabel(QStringLiteral("Folio is listed under Open with for every format it reads. Windows "
                                                "Settings can make it the default for any of them."),
            settings_);
        about->setWordWrap(true);
        apps->addWidget(about);
        auto* defaults = new QPushButton(QStringLiteral("Open Default apps for Folio"), settings_);
        connect(defaults, &QPushButton::clicked, this, [] { openDefaultApps(); });
        apps->addWidget(defaults, 0, Qt::AlignLeft);
    }
    settings_->present();
}

QWidget* folio::ui::MainWindow::buildReflowableSettings(QWidget* parent)
{
    ReadingSettings& reading = *viewModel_.readingSettings();
    auto* box = new QWidget(parent);
    auto* form = new QFormLayout(box);
    form->setContentsMargins(0, 0, 0, 0);

    auto* size = new QComboBox(box);
    for (const int value : ReadingStyle::textSizes()) {
        size->addItem(QString::number(value), value);
    }
    auto* font = new QComboBox(box);
    font->addItem(QStringLiteral("The book's own"), QStringLiteral("book"));
    font->addItem(QStringLiteral("Serif"), QStringLiteral("serif"));
    font->addItem(QStringLiteral("Sans serif"), QStringLiteral("sans"));
    auto* two = new QCheckBox(QStringLiteral("Show two columns when the window is wide enough"), box);
    form->addRow(QStringLiteral("Text size for EPUB and similar books:"), size);
    form->addRow(QStringLiteral("Font:"), font);
    form->addRow(two);

    const auto show = [&reading, size, font, two] {
        size->setCurrentIndex(size->findData(reading.textSize()));
        font->setCurrentIndex(font->findData(reading.font()));
        two->setChecked(reading.twoPages());
    };
    show();
    connect(&reading, &ReadingSettings::changed, box, show);
    connect(size, &QComboBox::activated, box,
        [&reading, size](int index) { reading.setTextSize(size->itemData(index).toInt()); });
    connect(font, &QComboBox::activated, box,
        [&reading, font](int index) { reading.setFont(font->itemData(index).toString()); });
    connect(two, &QCheckBox::toggled, &reading, &ReadingSettings::setTwoPages);
    return box;
}

void folio::ui::MainWindow::present()
{
    if (isMinimized()) {
        showNormal();
    }
    show();
    raise();
    activateWindow();
}

void folio::ui::MainWindow::dragEnterEvent(QDragEnterEvent* event)
{
    if (!readableFiles(event->mimeData()).isEmpty()) {
        event->acceptProposedAction();
    }
}

void folio::ui::MainWindow::dropEvent(QDropEvent* event)
{
    const QStringList files = readableFiles(event->mimeData());
    if (!files.isEmpty()) {
        event->acceptProposedAction();
        viewModel_.open(files);
    }
}

void folio::ui::MainWindow::restoreLayout()
{
    const QSettings settings;
    docks_->restoreState(settings.value(QStringLiteral("window/docks")).toByteArray());
    if (restoreGeometry(settings.value(QStringLiteral("window/geometry")).toByteArray())) {
        return;
    }
    resize(1280, 800);
    if (const QScreen* screen = QApplication::primaryScreen()) {
        move(screen->availableGeometry().center() - rect().center());
    }
}

void folio::ui::MainWindow::closeEvent(QCloseEvent* event)
{
    QSettings settings;
    settings.setValue(QStringLiteral("window/geometry"), saveGeometry());
    settings.setValue(QStringLiteral("window/docks"), docks_->saveState());
    if (browse_) {
        browse_->close();
    }
    viewModel_.shutdown();
    if (settings_) {
        settings_->close();
    }
    event->accept();
}

int folio::ui::MainWindow::drawnPages() const
{
    const PageView* view = pages();
    return view ? view->drawnPages() : 0;
}

bool folio::ui::MainWindow::reflowableShown() const
{
    const int index = viewModel_.currentIndex();
    if (index < 0 || index >= static_cast<int>(panes_.size())) {
        return false;
    }
    const auto* view = qobject_cast<const ReflowableView*>(panes_[static_cast<std::size_t>(index)]->readerWidget());
    return view && view->isShown();
}

bool folio::ui::MainWindow::smokeTest()
{
    const auto menus = menuBar()->actions();
    if (menus.size() != 5 || stack_->currentWidget() != startPage_ || !contentsDock_ || !searchDock_) {
        return false;
    }
    // No two commands share a key.
    QSet<QString> keys;
    for (const QAction* action : findChildren<QAction*>()) {
        for (const QKeySequence& key : action->shortcuts()) {
            if (!key.isEmpty() && keys.contains(key.toString(QKeySequence::PortableText))) {
                std::fprintf(stderr, "Shortcut used twice: %s\n", qPrintable(key.toString()));
                return false;
            }
            keys.insert(key.toString(QKeySequence::PortableText));
        }
    }
    // The side panes have no close button, and View still hides and shows them.
    for (ads::CDockWidget* pane : {contentsDock_, searchDock_}) {
        if (pane->features().testFlag(ads::CDockWidget::DockWidgetClosable)) {
            std::fprintf(stderr, "The %s pane has a close button\n", qPrintable(pane->objectName()));
            return false;
        }
    }
    const bool contentsShown = !contentsDock_->isClosed();
    contentsDock_->toggleViewAction()->trigger();
    const bool hidden = contentsDock_->isClosed() == contentsShown;
    contentsDock_->toggleViewAction()->trigger();
    if (!hidden || contentsDock_->isClosed() != !contentsShown) {
        std::fprintf(stderr, "View > Contents did not hide and show the pane\n");
        return false;
    }
    fillRecentMenu();
    showSettings();
    const bool settingsShown = settings_ && settings_->isVisible()
        && settings_->windowTitle() == QStringLiteral("Settings - %1").arg(titania::identity().name);
    settings_->close();
    return settingsShown;
}
