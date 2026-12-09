#include <folio/item_models.hpp>

#include <QFileInfo>

#include <algorithm>

struct folio::TocModel::Node {
    QString title;
    int target = -1;
    QString anchor;
    Node* parent = nullptr;
    int row = 0;
    std::vector<std::unique_ptr<Node>> children;
};

folio::TocModel::TocModel(QObject* parent)
    : QAbstractItemModel(parent)
    , root_(std::make_unique<Node>())
{
}

folio::TocModel::~TocModel() = default;

void folio::TocModel::setEntries(const std::vector<core::TocEntry>& entries)
{
    beginResetModel();
    root_ = std::make_unique<Node>();
    order_.clear();
    // The open ancestors of the next entry, by depth.
    std::vector<Node*> stack{root_.get()};
    for (const auto& entry : entries) {
        const std::size_t depth = std::min<std::size_t>(entry.depth, stack.size() - 1);
        stack.resize(depth + 1);
        Node* parent = stack.back();
        auto node = std::make_unique<Node>();
        node->title = qt(entry.title).simplified();
        node->target = entry.targetIndex ? static_cast<int>(*entry.targetIndex) : -1;
        node->anchor = qt(entry.targetAnchor);
        node->parent = parent;
        node->row = static_cast<int>(parent->children.size());
        order_.push_back(node.get());
        stack.push_back(node.get());
        parent->children.push_back(std::move(node));
    }
    endResetModel();
}

QModelIndex folio::TocModel::entryFor(int index) const
{
    const Node* best = nullptr;
    for (const Node* node : order_) {
        if (node->target >= 0 && node->target <= index && (!best || node->target >= best->target)) {
            best = node;
        }
    }
    return best ? indexOf(best) : QModelIndex();
}

const folio::TocModel::Node* folio::TocModel::node(const QModelIndex& index) const
{
    return index.isValid() ? static_cast<const Node*>(index.internalPointer()) : root_.get();
}

QModelIndex folio::TocModel::indexOf(const Node* node) const
{
    return node == root_.get() ? QModelIndex() : createIndex(node->row, 0, const_cast<Node*>(node));
}

QModelIndex folio::TocModel::index(int row, int column, const QModelIndex& parent) const
{
    const Node* owner = node(parent);
    if (column != 0 || row < 0 || row >= static_cast<int>(owner->children.size())) {
        return {};
    }
    return createIndex(row, 0, owner->children[row].get());
}

QModelIndex folio::TocModel::parent(const QModelIndex& child) const
{
    const Node* item = node(child);
    return item == root_.get() || !item->parent ? QModelIndex() : indexOf(item->parent);
}

int folio::TocModel::rowCount(const QModelIndex& parent) const
{
    return parent.column() > 0 ? 0 : static_cast<int>(node(parent)->children.size());
}

int folio::TocModel::columnCount(const QModelIndex&) const
{
    return 1;
}

QVariant folio::TocModel::data(const QModelIndex& index, int role) const
{
    if (!index.isValid()) {
        return {};
    }
    const Node* item = node(index);
    switch (role) {
    case Qt::DisplayRole:
    case Qt::ToolTipRole:
        return item->title;
    case TargetRole:
        return item->target;
    case AnchorRole:
        return item->anchor;
    default:
        return {};
    }
}

folio::SearchResultsModel::SearchResultsModel(QObject* parent)
    : QAbstractListModel(parent)
{
}

void folio::SearchResultsModel::clear()
{
    beginResetModel();
    hits_.clear();
    endResetModel();
}

void folio::SearchResultsModel::append(std::vector<Hit> hits)
{
    if (hits.empty()) {
        return;
    }
    const int first = static_cast<int>(hits_.size());
    beginInsertRows({}, first, first + static_cast<int>(hits.size()) - 1);
    std::ranges::move(hits, std::back_inserter(hits_));
    endInsertRows();
}

int folio::SearchResultsModel::rowCount(const QModelIndex& parent) const
{
    return parent.isValid() ? 0 : static_cast<int>(hits_.size());
}

QVariant folio::SearchResultsModel::data(const QModelIndex& index, int role) const
{
    if (!index.isValid() || index.row() >= static_cast<int>(hits_.size())) {
        return {};
    }
    const Hit& hit = hits_[static_cast<std::size_t>(index.row())];
    switch (role) {
    case LocationRole:
        return hit.location.isEmpty() ? QStringLiteral("Page %1").arg(hit.page + 1) : hit.location;
    case ContextRole:
        return hit.context;
    case Qt::DisplayRole:
    case Qt::AccessibleTextRole:
        return QStringLiteral("%1: %2")
            .arg(hit.location.isEmpty() ? QStringLiteral("Page %1").arg(hit.page + 1) : hit.location, hit.context);
    case PageRole:
        return hit.page;
    default:
        return {};
    }
}

folio::RecentBooksModel::RecentBooksModel(QObject* parent)
    : QAbstractListModel(parent)
{
}

void folio::RecentBooksModel::setBooks(const std::vector<core::RecentBook>& books)
{
    beginResetModel();
    books_.clear();
    for (const auto& book : books) {
        books_.push_back({qt(book.path), qt(book.title), qt(book.authors), qt(book.formatName), book.progress,
            book.exists});
    }
    endResetModel();
}

QString folio::RecentBooksModel::path(int row) const
{
    return row >= 0 && row < static_cast<int>(books_.size()) ? books_[static_cast<std::size_t>(row)].path : QString();
}

int folio::RecentBooksModel::rowCount(const QModelIndex& parent) const
{
    return parent.isValid() ? 0 : static_cast<int>(books_.size());
}

QVariant folio::RecentBooksModel::data(const QModelIndex& index, int role) const
{
    if (!index.isValid() || index.row() >= static_cast<int>(books_.size())) {
        return {};
    }
    const Book& book = books_[static_cast<std::size_t>(index.row())];
    const QString title = book.title.isEmpty() ? QFileInfo(book.path).completeBaseName() : book.title;
    switch (role) {
    case Qt::DisplayRole:
        return title;
    case DetailRole: {
        QStringList parts;
        if (!book.authors.isEmpty()) {
            parts << book.authors;
        }
        parts << book.format << QStringLiteral("%1% read").arg(static_cast<int>(book.progress * 100 + 0.5));
        if (!book.exists) {
            parts << QStringLiteral("File not found");
        }
        return parts.join(QStringLiteral(" · "));
    }
    case Qt::ToolTipRole:
    case PathRole:
        return book.path;
    case ExistsRole:
        return book.exists;
    default:
        return {};
    }
}
