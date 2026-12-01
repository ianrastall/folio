using System.Collections.ObjectModel;
using Jupiter.Folio.Interop.Messages;
using Microsoft.UI.Xaml.Controls;

namespace Jupiter.Folio.App;

/// <summary>
/// An open book in its tab: the book, its view, and its search. A tab exists
/// from the moment a book is asked for; Book and View are set once it opens.
/// </summary>
internal sealed class BookTab(string path, TabViewItem item)
{
    public string Path { get; } = path;

    public TabViewItem Item { get; } = item;

    /// <summary>Null while the book is opening.</summary>
    public BookInfo? Book { get; set; }

    /// <summary>Null while the book is opening.</summary>
    public IReaderView? View { get; set; }

    /// <summary>Set when the tab is closed; an open that finishes later closes its book again.</summary>
    public bool Closed { get; set; }

    /// <summary>Reads the text of a paged book's pages by OCR; null for other books.</summary>
    public OcrReader? Ocr { get; set; }

    /// <summary>An export of this tab's book is being written.</summary>
    public bool Exporting { get; set; }

    // Search, kept with the book so each tab has its own matches.

    public List<PageView.Hit> Hits { get; } = [];

    /// <summary>Reflowable books: each match's section and its ordinal there.</summary>
    public List<(int Index, int Ordinal)> Matches { get; } = [];

    /// <summary>Reflowable books: how many matches the core found in each section searched so far.</summary>
    public Dictionary<int, int> SectionCounts { get; } = [];

    public ObservableCollection<SearchRow> Rows { get; } = [];

    public CancellationTokenSource? SearchCancel { get; set; }

    public int CurrentHit { get; set; } = -1;

    public string Query { get; set; } = "";

    public bool MatchCase { get; set; }

    public bool WholeWord { get; set; }

    /// <summary>From 0 to 1 while a search runs; below 0 when none does.</summary>
    public double SearchProgress { get; set; } = -1;

    public string SearchSummary { get; set; } = "";

    public string SearchStatus { get; set; } = "";

    public int HitCount => View is ReflowableView ? Matches.Count : Hits.Count;
}
