#pragma once

#include <QPointer>
#include <QWidget>

class QCheckBox;
class QLabel;
class QLineEdit;
class QListView;
class QStackedWidget;
class QToolButton;
class QTreeView;

namespace folio {
class BookViewModel;
}

namespace folio::ui {

// The table of contents of the book in the selected tab.
class ContentsPane final : public QWidget {
    Q_OBJECT

public:
    explicit ContentsPane(QWidget* parent = nullptr);

    void setBook(BookViewModel* book);

signals:
    // An entry was chosen: a page (paged books) or spine index, and an anchor.
    void entryActivated(int target, const QString& anchor);

private:
    void refresh();
    void followPlace();

    QPointer<BookViewModel> book_;
    QStackedWidget* stack_;
    QTreeView* tree_;
    QLabel* empty_;
};

// Search in the book in the selected tab.
class SearchPane final : public QWidget {
    Q_OBJECT

public:
    explicit SearchPane(QWidget* parent = nullptr);

    void setBook(BookViewModel* book);
    // Focuses the query with its text selected.
    void focusQuery();

private:
    void search();
    void refresh();
    void followHit();

    QPointer<BookViewModel> book_;
    QLineEdit* query_;
    QToolButton* stop_;
    QCheckBox* matchCase_;
    QCheckBox* wholeWord_;
    QLabel* status_;
    QListView* results_;
    QList<QMetaObject::Connection> connections_;
};

}
