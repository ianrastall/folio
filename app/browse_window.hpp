#pragma once

#include <folio/browse_view_model.hpp>

#include <QWidget>

#include <memory>
#include <vector>

class QCheckBox;
class QComboBox;
class QGridLayout;
class QLabel;
class QLineEdit;
class QPushButton;
class QScrollArea;
class QStatusBar;

namespace folio {
class MainViewModel;
}

namespace folio::ui {

struct CardActions;
class CardGrid;
class MessageStrip;

// File > Browse: candidate copies of a book side by side, each with a sample page or a sample of
// its text, the facts that tell them apart, and Open, Best copy, Move, Recycle Bin and Remove.
class BrowseWindow final : public QWidget {
    Q_OBJECT

public:
    explicit BrowseWindow(MainViewModel& main, QWidget* parent = nullptr);
    ~BrowseWindow() override;

    [[nodiscard]] BrowseViewModel& viewModel() noexcept { return *browse_; }
    void showBooks(const QStringList& paths, const QString& description);
    void showFolder(const QString& folder);
    void showWatchedFolders(const QStringList& folders);
    // Shows the window, or brings it forward.
    void present();
    // Cards with their snapshot drawn, for the smoke test.
    [[nodiscard]] int drawnCards() const;

signals:
    // A card's Open: the main window opens the book in a tab.
    void openRequested(const QString& path);

protected:
    void closeEvent(QCloseEvent* event) override;
    bool event(QEvent* event) override;
    bool eventFilter(QObject* watched, QEvent* event) override;

private:
    void updateControls();
    void showNotice(BrowseViewModel::NoticeKind kind, const QString& title, const QString& message);
    void addBooks();
    void changeFolder();
    void moveCard(std::uint64_t id);
    void recycleCard(std::uint64_t id);
    void openCard(std::uint64_t id);

    MainViewModel& main_;
    std::unique_ptr<BrowseViewModel> browse_;
    std::unique_ptr<CardActions> actions_;
    QComboBox* sample_ = nullptr;
    QComboBox* zoom_ = nullptr;
    QCheckBox* linked_ = nullptr;
    QPushButton* reroll_ = nullptr;
    QPushButton* add_ = nullptr;
    QWidget* folderPanel_ = nullptr;
    QLabel* folderLabel_ = nullptr;
    QCheckBox* subfolders_ = nullptr;
    QPushButton* changeFolder_ = nullptr;
    QComboBox* fileType_ = nullptr;
    QLineEdit* words_ = nullptr;
    QLineEdit* specific_ = nullptr;
    QLabel* catalogLabel_ = nullptr;
    QComboBox* catalog_ = nullptr;
    QCheckBox* copies_ = nullptr;
    QWidget* copyNavigation_ = nullptr;
    QPushButton* previousGroup_ = nullptr;
    QComboBox* copyGroup_ = nullptr;
    QPushButton* nextGroup_ = nullptr;
    MessageStrip* error_ = nullptr;
    MessageStrip* warning_ = nullptr;
    MessageStrip* info_ = nullptr;
    QScrollArea* scroll_ = nullptr;
    CardGrid* grid_ = nullptr;
    QStatusBar* statusBar_ = nullptr;
    QLabel* status_ = nullptr;
    bool updating_ = false;
};

}
