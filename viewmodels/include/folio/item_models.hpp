#pragma once

#include <folio/core.hpp>

#include <QAbstractItemModel>
#include <QAbstractListModel>
#include <QDateTime>

#include <memory>
#include <vector>

namespace folio {

// A book's table of contents as a tree. TargetRole gives the page or spine index, or -1.
class TocModel final : public QAbstractItemModel {
    Q_OBJECT

public:
    enum Role { TargetRole = Qt::UserRole + 1, AnchorRole };

    explicit TocModel(QObject* parent = nullptr);
    ~TocModel() override;

    void setEntries(const std::vector<core::TocEntry>& entries);
    // The deepest entry at or before `index` (page or spine index) in reading order, or invalid.
    [[nodiscard]] QModelIndex entryFor(int index) const;

    QModelIndex index(int row, int column, const QModelIndex& parent = {}) const override;
    QModelIndex parent(const QModelIndex& child) const override;
    int rowCount(const QModelIndex& parent = {}) const override;
    int columnCount(const QModelIndex& parent = {}) const override;
    QVariant data(const QModelIndex& index, int role = Qt::DisplayRole) const override;

private:
    struct Node;
    [[nodiscard]] const Node* node(const QModelIndex& index) const;
    [[nodiscard]] QModelIndex indexOf(const Node* node) const;

    std::unique_ptr<Node> root_;
    std::vector<const Node*> order_; // every node in reading order
};

// Search matches: "Page 12" and the text around the match.
class SearchResultsModel final : public QAbstractListModel {
    Q_OBJECT

public:
    enum Role { LocationRole = Qt::UserRole + 1, ContextRole, PageRole };

    struct Hit {
        int page = 0; // page, or the section of a reflowable book
        std::vector<core::Rect> rects;
        QString context;
        int ordinal = -1;   // reflowable books: which match of the section
        QString location;   // reflowable books: the section's name
    };

    explicit SearchResultsModel(QObject* parent = nullptr);

    void clear();
    void append(std::vector<Hit> hits);
    [[nodiscard]] const std::vector<Hit>& hits() const noexcept { return hits_; }

    int rowCount(const QModelIndex& parent = {}) const override;
    QVariant data(const QModelIndex& index, int role = Qt::DisplayRole) const override;

private:
    std::vector<Hit> hits_;
};

// The recent books, newest first.
class RecentBooksModel final : public QAbstractListModel {
    Q_OBJECT

public:
    enum Role { PathRole = Qt::UserRole + 1, DetailRole, ExistsRole };

    explicit RecentBooksModel(QObject* parent = nullptr);

    void setBooks(const std::vector<core::RecentBook>& books);
    [[nodiscard]] QString path(int row) const;

    int rowCount(const QModelIndex& parent = {}) const override;
    QVariant data(const QModelIndex& index, int role = Qt::DisplayRole) const override;

private:
    struct Book {
        QString path, title, authors, format;
        double progress = 0;
        bool exists = false;
    };
    std::vector<Book> books_;
};

// UTF-8 from the core to QString and back.
[[nodiscard]] inline QString qt(const std::string& text)
{
    return QString::fromUtf8(text.data(), static_cast<qsizetype>(text.size()));
}

[[nodiscard]] inline std::string utf8(const QString& text)
{
    const QByteArray bytes = text.toUtf8();
    return {bytes.constData(), static_cast<std::size_t>(bytes.size())};
}

}
