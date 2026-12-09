#pragma once

#include <QMainWindow>
#include <QPointer>

#include <functional>
#include <vector>

class QAction;
class QLabel;
class QListView;
class QMenu;
class QPushButton;
class QShortcut;
class QStackedWidget;
class QTabBar;

namespace ads {
class CDockManager;
class CDockWidget;
}

namespace titania {
class SettingsWindow;
}

namespace folio {
class BookViewModel;
class MainViewModel;
}

namespace folio::ui {

class BookPane;
class ContentsPane;
class BrowseWindow;
class MessageStrip;
class PageView;
class ReaderPane;
class SearchPane;

class MainWindow final : public QMainWindow {
    Q_OBJECT

public:
    explicit MainWindow(MainViewModel& viewModel, QWidget* parent = nullptr);
    ~MainWindow() override;

    // Brings the window forward, as when a second start hands its files over.
    void present();

    // Exercises the menus, the panes and the settings window; used by the offscreen app.smoke test.
    [[nodiscard]] bool smokeTest();
    // Pages drawn in the selected tab, for the smoke test.
    [[nodiscard]] int drawnPages() const;
    // Whether the current book is a reflowable one with its first screen shown.
    [[nodiscard]] bool reflowableShown() const;
    // Shows these books in Browse, for the smoke test.
    BrowseWindow* browseBooks(const QStringList& paths, const QString& description);

protected:
    void closeEvent(QCloseEvent* event) override;
    void dragEnterEvent(QDragEnterEvent* event) override;
    void dropEvent(QDropEvent* event) override;
    bool eventFilter(QObject* watched, QEvent* event) override;

private:
    QWidget* buildCentral();
    QWidget* buildStartPage();
    void buildDocks();
    void buildMenus();
    void showSettings();
    void restoreLayout();
    void openFiles();
    void goToPage();
    void exportBook();
    // File > Browse.
    [[nodiscard]] BrowseWindow* browse();
    void browseChosen();
    void browseFolder();
    void browseWatchedFolders();
    [[nodiscard]] QString suggestedFolder() const;
    [[nodiscard]] QWidget* buildWatchedFolders(QWidget* parent);
    // Follows a reading book's OCR reader once it has one.
    void watchOcr(BookViewModel* tab);
    // Shows a message in the notice strip, with an action button when `action` is given.
    void showNotice(const QString& title, const QString& text, const QString& actionText = {},
        std::function<void()> action = {});
    void toggleFullScreen();
    void showShortcuts();
    // Whether the current book's pages run right to left, where Left turns forward.
    [[nodiscard]] bool readingRightToLeft() const;
    void fillRecentMenu();

    void insertTab(int index);
    void removeTab(int index);
    void currentChanged(int index);
    void updateTab(int index);
    void updateTitle();
    void updateActions();
    void updatePlace();

    [[nodiscard]] BookViewModel* book() const;
    [[nodiscard]] PageView* pages() const;
    [[nodiscard]] QWidget* buildReflowableSettings(QWidget* parent);
    // The view of the current book, paged or reflowable.
    [[nodiscard]] ReaderPane* reader() const;
    [[nodiscard]] QWidget* readerWidget() const;

    MainViewModel& viewModel_;
    ads::CDockManager* docks_ = nullptr;
    ads::CDockWidget* contentsDock_ = nullptr;
    ads::CDockWidget* searchDock_ = nullptr;
    ContentsPane* contents_ = nullptr;
    SearchPane* search_ = nullptr;
    MessageStrip* problem_ = nullptr;
    MessageStrip* notice_ = nullptr;
    QTabBar* tabs_ = nullptr;
    QStackedWidget* stack_ = nullptr;
    QWidget* startPage_ = nullptr;
    QListView* recentList_ = nullptr;
    QLabel* recentEmpty_ = nullptr;
    QPushButton* clearRecent_ = nullptr;
    std::vector<BookPane*> panes_;
    bool syncingTabs_ = false;

    QLabel* status_ = nullptr;
    QLabel* location_ = nullptr;
    QLabel* zoom_ = nullptr;

    QMenu* recentMenu_ = nullptr;
    QAction* closeBook_ = nullptr;
    QAction* closeOthers_ = nullptr;
    QAction* closeAll_ = nullptr;
    QAction* copy_ = nullptr;
    QAction* find_ = nullptr;
    QAction* findNext_ = nullptr;
    QAction* findPrevious_ = nullptr;
    QAction* zoomIn_ = nullptr;
    QAction* zoomOut_ = nullptr;
    QAction* actualSize_ = nullptr;
    QAction* fitWidth_ = nullptr;
    QAction* fitPage_ = nullptr;
    QAction* twoPages_ = nullptr;
    QAction* rightToLeft_ = nullptr;
    QAction* nextTab_ = nullptr;
    QAction* previousTab_ = nullptr;
    QAction* fullScreen_ = nullptr;
    std::vector<QAction*> bookActions_; // the Book menu: need an open book
    QAction* goToPage_ = nullptr;
    QAction* export_ = nullptr;
    QAction* browseType_ = nullptr;
    QAction* browseName_ = nullptr;
    QPointer<BrowseWindow> browse_;
    QAction* readAll_ = nullptr;
    std::function<void()> noticeAction_;
    bool ocrProblemShown_ = false;
    bool wasMaximized_ = false;
    QShortcut* leaveFullScreen_ = nullptr;
    std::function<void()> problemAction_;

    QPointer<titania::SettingsWindow> settings_;
};

}
