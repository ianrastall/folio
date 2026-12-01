using Jupiter.Folio.Interop;
using Jupiter.Folio.Interop.Messages;
using Microsoft.UI.Dispatching;

namespace Jupiter.Folio.App;

/// <summary>
/// Reads the text of a paged book's pages by OCR in the background, one page
/// at a time: the page being read and the ones around it once the reader
/// settles on a place, or every page when asked to read them all. The core
/// skips pages with text of their own and keeps what it reads, so a page is
/// read once whatever opens it.
/// </summary>
internal sealed class OcrReader
{
    /// <summary>How long the reader must stay on a page before reading starts, so turning pages quickly reads nothing.</summary>
    private static readonly TimeSpan SettleTime = TimeSpan.FromMilliseconds(800);

    private readonly FolioCore _core;
    private readonly BookInfo _book;
    private readonly DispatcherQueueTimer _settle;
    private readonly HashSet<int> _done = [];
    private int _near = -1;
    private bool _running, _closed;
    private int? _reading;

    public OcrReader(FolioCore core, BookInfo book, DispatcherQueue dispatcher)
    {
        _core = core;
        _book = book;
        _settle = dispatcher.CreateTimer();
        _settle.Interval = SettleTime;
        _settle.IsRepeating = false;
        _settle.Tick += (_, _) => _ = RunAsync();
    }

    /// <summary>Raised when reading starts or ends on a page, or all pages have been read.</summary>
    public event Action? Changed;

    /// <summary>Raised once when no OCR engine can run, with the reason.</summary>
    public event Action<string>? Unavailable;

    /// <summary>Pages with text that were read, as they are read.</summary>
    public event Action<int>? PageRead;

    /// <summary>Read the pages around the reader as they settle (Settings).</summary>
    public bool Automatic { get; set; } = true;

    /// <summary>Every page is being read, from the reader's place on.</summary>
    public bool ReadingAll { get; private set; }

    public bool Stopped { get; private set; }

    public int PageCount => _book.Pages.Count;

    /// <summary>Pages done: read, or found to have text of their own.</summary>
    public int Done => _done.Count;

    /// <summary>What the status bar says while pages are read, or empty.</summary>
    public string Status => _reading is not { } page ? ""
        : ReadingAll ? $"Reading text: {Done} of {PageCount} pages"
        : $"Reading text on page {page + 1}…";

    /// <summary>The reader is at <paramref name="page"/>: read it and the pages around it once it settles there.</summary>
    public void Near(int page)
    {
        _near = page;
        if (_closed || Stopped || !_book.OcrAvailable)
        {
            return;
        }
        _settle.Stop();
        _settle.Start();
    }

    /// <summary>Starts or stops reading every page.</summary>
    public void ReadAll(bool on)
    {
        ReadingAll = on && !Stopped && _book.OcrAvailable;
        Changed?.Invoke();
        if (ReadingAll)
        {
            _ = RunAsync();
        }
    }

    public void Close()
    {
        _closed = true;
        _settle.Stop();
    }

    private int? NextPage()
    {
        int count = PageCount;
        if (count == 0)
        {
            return null;
        }
        int from = Math.Clamp(_near, 0, count - 1);
        if (Automatic)
        {
            // The page being read, the next two, then the one before.
            foreach (int page in new[] { from, from + 1, from + 2, from - 1 })
            {
                if (page >= 0 && page < count && !_done.Contains(page))
                {
                    return page;
                }
            }
        }
        if (ReadingAll)
        {
            for (int i = 0; i < count; i++)
            {
                int page = (from + i) % count;
                if (!_done.Contains(page))
                {
                    return page;
                }
            }
            ReadingAll = false;
        }
        return null;
    }

    private async Task RunAsync()
    {
        if (_running)
        {
            return;
        }
        _running = true;
        try
        {
            while (!_closed && !Stopped && NextPage() is { } page)
            {
                _reading = page;
                Changed?.Invoke();
                OcrResult? result = null;
                try
                {
                    result = await Task.Run(() => _core.OcrPage(_book.BookId, (uint)page));
                }
                catch (FolioBookException e) when (e.Kind == ErrorKind.Engine)
                {
                    Stopped = true;
                    ReadingAll = false;
                    AppLog.Write($"OCR stopped for {_book.Path}: {e.Message}");
                    Unavailable?.Invoke(e.Message);
                }
                catch (FolioCoreException e)
                {
                    // One page that cannot be read does not stop the others.
                    AppLog.Write($"Page {page + 1} of {_book.Path} could not be read by OCR: {e.Message}");
                }
                _done.Add(page);
                if (result is { OwnText: false, Words: > 0 } && !_closed)
                {
                    PageRead?.Invoke(page);
                }
            }
        }
        finally
        {
            _running = false;
            _reading = null;
            if (!_closed)
            {
                Changed?.Invoke();
            }
        }
    }
}
