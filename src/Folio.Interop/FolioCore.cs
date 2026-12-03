using Google.Protobuf;
using Jupiter.Folio.Interop.Messages;

namespace Jupiter.Folio.Interop;

/// <summary>A failure of the boundary itself: the core could not be loaded or stopped answering.</summary>
public class FolioCoreException(string message) : Exception(message);

/// <summary>An expected failure reported by the core, such as a damaged or unsupported book.</summary>
public sealed class FolioBookException(string message, ErrorKind kind) : FolioCoreException(message)
{
    public ErrorKind Kind { get; } = kind;
}

/// <summary>A rendered PDF page: BGRA, premultiplied and opaque, rows packed top to bottom.</summary>
public sealed record RenderedPage(int Width, int Height, byte[] Pixels);

/// <summary>
/// Typed access to the Rust core. Every method may be called from any thread
/// and does its work on the calling thread, so the UI calls them through Task.Run.
/// </summary>
public sealed class FolioCore : IDisposable
{
    private readonly CoreSafeHandle _handle;
    private long _nextRequestId;

    private FolioCore(CoreSafeHandle handle) => _handle = handle;

    /// <summary>Loads the native core and checks its ABI version.</summary>
    /// <param name="dataDirectory">Where library.json lives; null selects %LOCALAPPDATA%\folio.</param>
    /// <param name="pdfiumPath">pdfium.dll; null selects the copy beside the application.</param>
    public static unsafe FolioCore Create(string? dataDirectory, string? pdfiumPath)
    {
        uint version;
        try
        {
            version = NativeMethods.folio_abi_version();
        }
        catch (Exception e) when (e is DllNotFoundException or BadImageFormatException or EntryPointNotFoundException)
        {
            throw new FolioCoreException($"The Folio core (folio_ffi.dll) could not be loaded: {e.Message}");
        }
        if (version != NativeMethods.AbiVersion)
        {
            throw new FolioCoreException($"The Folio core has ABI version {version}; this app needs {NativeMethods.AbiVersion}.");
        }
        byte[] config = new CoreConfig { DataDir = dataDirectory ?? "", PdfiumPath = pdfiumPath ?? "" }.ToByteArray();
        NativeStatus status;
        CoreSafeHandle core;
        ResultSafeHandle error;
        fixed (byte* ptr = config)
        {
            status = NativeMethods.folio_create(ptr, (nuint)config.Length, out core, out error);
        }
        using (error)
        {
            if (status == NativeStatus.Ok && !core.IsInvalid)
            {
                return new FolioCore(core);
            }
            core.Dispose();
            if (!error.IsInvalid && Response.Parser.ParseFrom(error.CopyBytes()).Error is { } e)
            {
                throw new FolioBookException(e.Message, e.Kind);
            }
            throw new FolioCoreException($"The Folio core could not start ({status}).");
        }
    }

    public BookInfo OpenBook(string path) => Call(new Request { OpenBook = new OpenBook { Path = path } }).Book;

    /// <summary>Opens a book only to look at: the library is not touched (Browse).</summary>
    public BookInfo PreviewBook(string path) => Call(new Request { OpenBook = new OpenBook { Path = path, Preview = true } }).Book;

    /// <summary>Reflowable books: a sample of the text from document <paramref name="from"/> on.</summary>
    public Sample SampleText(ulong bookId, uint from) =>
        Call(new Request { SampleText = new SampleText { BookId = bookId, From = from } }).Sample;

    public BookFacts InspectBook(ulong bookId, uint page, bool sampleOnly = false) =>
        Call(new Request { InspectBook = new InspectBook { BookId = bookId, Page = page, SampleOnly = sampleOnly } }).Inspection;

    public IReadOnlyList<CatalogMatch> MatchCatalog(IEnumerable<string> paths)
    {
        var query = new MatchCatalog();
        query.Paths.AddRange(paths);
        return Call(new Request { MatchCatalog = query }).CatalogMatches.Books;
    }

    public void CloseBook(ulong bookId) => Call(new Request { CloseBook = new CloseBook { BookId = bookId } });

    public Resource ReadResource(ulong bookId, string path) =>
        Call(new Request { ReadResource = new ReadResource { BookId = bookId, Path = path } }).Resource;

    public void SavePosition(ulong bookId, Position position) =>
        Call(new Request { SavePosition = new SavePosition { BookId = bookId, Position = position } });

    public RecentList RecentBooks(uint limit = 0) => Call(new Request { RecentBooks = new RecentBooks { Limit = limit } }).Recent;

    public void ClearRecent() => Call(new Request { ClearRecent = new ClearRecent() });

    /// <summary>Paged books: the matches for a query on one page.</summary>
    public IReadOnlyList<PageHit> SearchPage(ulong bookId, uint page, string query, bool matchCase, bool wholeWord) =>
        Call(new Request
        {
            SearchPage = new SearchPage { BookId = bookId, Page = page, Query = query, MatchCase = matchCase, WholeWord = wholeWord },
        }).PageHits.Hits;

    /// <summary>Paged books: remembers whether two pages are shown side by side and whether they progress right to left.</summary>
    public void SavePageLayout(ulong bookId, bool twoPages, bool rightToLeft) =>
        Call(new Request { SavePageLayout = new SavePageLayout { BookId = bookId, TwoPages = twoPages, RightToLeft = rightToLeft } });

    /// <summary>Reflowable books: the matches in one document of the reading order, each with its ordinal there.</summary>
    public IReadOnlyList<TextHit> SearchText(ulong bookId, uint index, string query, bool matchCase, bool wholeWord) =>
        Call(new Request
        {
            SearchText = new SearchText { BookId = bookId, Index = index, Query = query, MatchCase = matchCase, WholeWord = wholeWord },
        }).TextHits.Hits;

    /// <summary>Paged books: the text between two points on a page (fractions of its size from the top left).</summary>
    public Selection SelectText(ulong bookId, uint page, float fromX, float fromY, float toX, float toY, bool byWord) =>
        Call(new Request
        {
            SelectText = new SelectText
            {
                BookId = bookId, Page = page, FromX = fromX, FromY = fromY, ToX = toX, ToY = toY, ByWord = byWord,
            },
        }).Selection;

    /// <summary>The formats this core opens, with their extensions and layout.</summary>
    /// <summary>Writes the book's text to a file; see ExportBook in folio.proto.</summary>
    public void ExportBook(ulong bookId, ExportFormat format, string path) =>
        Call(new Request { ExportBook = new ExportBook { BookId = bookId, Format = format, Path = path } });

    /// <summary>Reads a page's text by OCR when it has none of its own; see OcrPage in folio.proto.</summary>
    public OcrResult OcrPage(ulong bookId, uint page) =>
        Call(new Request { OcrPage = new OcrPage { BookId = bookId, Page = page } }).Ocr;

    public IReadOnlyList<FormatInfo> ListFormats() => Call(new Request { ListFormats = new ListFormats() }).Formats.Formats;

    public RenderedPage RenderPage(ulong bookId, uint page, uint width, uint height) =>
        Draw((out BitmapSafeHandle bitmap, out ResultSafeHandle error) =>
            NativeMethods.folio_render_page(_handle, bookId, page, width, height, out bitmap, out error));

    public RenderedPage RenderRegion(ulong bookId, uint page, float left, float top, float right, float bottom, uint width, uint height) =>
        Draw((out BitmapSafeHandle bitmap, out ResultSafeHandle error) =>
            NativeMethods.folio_render_region(_handle, bookId, page, left, top, right, bottom, width, height, out bitmap, out error));

    private delegate NativeStatus DrawBitmap(out BitmapSafeHandle bitmap, out ResultSafeHandle error);

    private static unsafe RenderedPage Draw(DrawBitmap draw)
    {
        NativeStatus status;
        BitmapSafeHandle bitmap;
        ResultSafeHandle error;
        try
        {
            status = draw(out bitmap, out error);
        }
        catch (ObjectDisposedException)
        {
            throw new FolioCoreException("The Folio core has been closed.");
        }
        using (bitmap)
        using (error)
        {
            ThrowIfFailed(status);
            if (bitmap.IsInvalid)
            {
                var response = error.IsInvalid ? null : Response.Parser.ParseFrom(error.CopyBytes());
                throw new FolioBookException(response?.Error?.Message ?? "The page could not be drawn.", response?.Error?.Kind ?? ErrorKind.Internal);
            }
            ThrowIfFailed(NativeMethods.folio_bitmap_data(bitmap, out byte* pixels, out nuint length, out uint w, out uint h, out uint stride));
            if (stride != w * 4 || length != (nuint)stride * h || length > int.MaxValue)
            {
                throw new FolioCoreException("The Folio core returned a page in an unexpected layout.");
            }
            return new RenderedPage((int)w, (int)h, new ReadOnlySpan<byte>(pixels, (int)length).ToArray());
        }
    }

    private unsafe Response Call(Request request)
    {
        request.RequestId = (ulong)Interlocked.Increment(ref _nextRequestId);
        byte[] bytes = request.ToByteArray();
        NativeStatus status;
        ResultSafeHandle result;
        try
        {
            fixed (byte* ptr = bytes)
            {
                status = NativeMethods.folio_call(_handle, ptr, (nuint)bytes.Length, out result);
            }
        }
        catch (ObjectDisposedException)
        {
            throw new FolioCoreException("The Folio core has been closed.");
        }
        using (result)
        {
            ThrowIfFailed(status);
            var response = Response.Parser.ParseFrom(result.CopyBytes());
            if (response.RequestId != request.RequestId)
            {
                throw new FolioCoreException("The Folio core answered a different request.");
            }
            if (response.ResultCase == Response.ResultOneofCase.Error)
            {
                throw new FolioBookException(response.Error.Message, response.Error.Kind);
            }
            return response;
        }
    }

    private static void ThrowIfFailed(NativeStatus status)
    {
        switch (status)
        {
            case NativeStatus.Ok:
                return;
            case NativeStatus.Panic:
            case NativeStatus.Unusable:
                throw new FolioCoreException("The Folio core stopped after an internal error. Restart Folio to keep reading.");
            default:
                throw new FolioCoreException($"The Folio core refused a request ({status}).");
        }
    }

    public void Dispose() => _handle.Dispose();
}
