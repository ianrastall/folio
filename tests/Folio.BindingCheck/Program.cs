// Folio binding check: drives the Rust core through the same managed
// interop the app uses. Usage: Folio.BindingCheck <folder of test books>
// (written by `folio fixtures <folder>`). Exits non-zero on the first failure.
using Jupiter.Folio.Interop;
using Jupiter.Folio.Interop.Messages;

if (args.Length != 1)
{
    Console.Error.WriteLine("Usage: Folio.BindingCheck <folder written by 'folio fixtures'>");
    return 2;
}
string books = args[0];
string data = Path.Combine(Path.GetTempPath(), $"folio-binding-{Environment.ProcessId}");
int checks = 0;

void Check(bool condition, string what)
{
    checks++;
    if (!condition)
    {
        throw new InvalidOperationException($"Failed: {what}");
    }
}

try
{
    using var core = FolioCore.Create(data, Path.Combine(AppContext.BaseDirectory, "pdfium.dll"));

    var epub = core.OpenBook(Path.Combine(books, "sample.epub"));
    Check(epub.Format == BookFormat.Epub && epub.Layout == BookLayout.Reflowable && epub.FormatName == "EPUB" && epub.Title == "A Sample Book", "EPUB opens as a reflowable book with its title");
    Check(epub.Spine.Count == 3 && epub.Toc.Count == 3 && epub.Toc[1].Fragment == "section", "EPUB spine and contents");
    var css = core.ReadResource(epub.BookId, "OEBPS/styles/book.css");
    Check(css.MediaType == "text/css" && css.Data.Length > 0, "EPUB resource read");
    try
    {
        core.ReadResource(epub.BookId, "OEBPS/absent.png");
        Check(false, "a missing resource is an error");
    }
    catch (FolioBookException e)
    {
        Check(e.Kind == ErrorKind.NotFound, "a missing resource is NotFound");
    }
    Check(epub.Searchable, "a reflowable book is searchable");
    int sectionHits = Enumerable.Range(0, epub.Spine.Count)
        .Sum(i => core.SearchText(epub.BookId, (uint)i, "a section", matchCase: false, wholeWord: false).Count);
    Check(sectionHits == 1, "reflowable search finds a match in the book's documents");
    string exported = Path.Combine(books, "exported.md");
    core.ExportBook(epub.BookId, ExportFormat.Markdown, exported);
    Check(File.ReadAllText(exported).Contains("title: \"A Sample Book\""), "a book exports to Markdown");
    try
    {
        core.ExportBook(epub.BookId, ExportFormat.Unspecified, exported);
        Check(false, "an export without a format is refused");
    }
    catch (FolioBookException e)
    {
        Check(e.Kind == ErrorKind.InvalidArgument, "an export without a format is InvalidArgument");
    }
    var preview = core.PreviewBook(Path.Combine(books, "sample.epub"));
    Check(core.SampleText(preview.BookId, 0).Text.Length > 0, "a previewed EPUB gives a text sample");
    core.CloseBook(preview.BookId);
    core.SavePosition(epub.BookId, new Position { Index = 1, Fraction = 0.5, Progress = 0.6 });
    core.CloseBook(epub.BookId);

    var pdf = core.OpenBook(Path.Combine(books, "sample.pdf"));
    Check(pdf.Layout == BookLayout.Paged && pdf.Pages.Count == 3 && pdf.Toc.Count == 2, "PDF opens as a paged book with pages and outline");
    var page = core.RenderPage(pdf.BookId, 0, 306, 396);
    Check(page.Width == 306 && page.Height == 396 && page.Pixels.Length == 306 * 396 * 4, "PDF page renders at the asked size");
    Check(page.Pixels[0] == 255 && page.Pixels[3] == 255, "PDF page is opaque white paper");
    var hits = core.SearchPage(pdf.BookId, 0, "lamp", matchCase: false, wholeWord: true);
    Check(hits.Count == 3 && hits[0].Rects.Count == 1 && hits[0].Context.Contains("lamp on the desk"), "PDF search finds matches with places and context");
    Check(core.OcrPage(pdf.BookId, 0).OwnText, "a PDF page with text is not read by OCR");
    core.SavePageLayout(pdf.BookId, twoPages: true, rightToLeft: true);
    core.CloseBook(pdf.BookId);
    pdf = core.OpenBook(Path.Combine(books, "sample.pdf"));
    Check(pdf.TwoPages && pdf.RightToLeft, "a book's page layout is remembered");
    core.SavePageLayout(pdf.BookId, twoPages: false, rightToLeft: false);
    var r = hits[0].Rects[0];
    var word = core.SelectText(pdf.BookId, 0, r.Left + 0.01f, (r.Top + r.Bottom) / 2, r.Left + 0.01f, (r.Top + r.Bottom) / 2, byWord: true);
    Check(word.Text == "lamp", "a double-click selects the word");
    try
    {
        core.RenderPage(pdf.BookId, 9, 10, 10);
        Check(false, "an absent page is an error");
    }
    catch (FolioBookException e)
    {
        Check(e.Kind == ErrorKind.InvalidArgument, "an absent page is InvalidArgument");
    }
    core.CloseBook(pdf.BookId);

    try
    {
        core.OpenBook(Path.Combine(books, "drm.epub"));
        Check(false, "a DRM book is refused");
    }
    catch (FolioBookException e)
    {
        Check(e.Kind == ErrorKind.Drm && e.Message.Contains("Adobe Digital Editions"), "a DRM book is refused with the scheme named");
    }
    try
    {
        core.OpenBook(Path.Combine(books, "adept.pdf"));
        Check(false, "an Adobe DRM PDF is refused");
    }
    catch (FolioBookException e)
    {
        Check(e.Kind == ErrorKind.Drm, "an Adobe DRM PDF is refused as DRM");
    }
    var formats = core.ListFormats();
    Check(formats.Any(f => f.Name == "EPUB" && f.Layout == BookLayout.Reflowable)
        && formats.Any(f => f.Name == "PDF" && f.Layout == BookLayout.Paged), "the format list names both layouts");

    var again = core.OpenBook(Path.Combine(books, "sample.epub"));
    Check(again.HasPosition && again.Position.Index == 1, "the saved position comes back");
    var recent = core.RecentBooks();
    Check(recent.Books.Count == 2 && recent.Problem.Length == 0, "recent list holds both books");
    core.ClearRecent();
    Check(core.RecentBooks().Books.Count == 0, "the recent list clears");

    // Many threads at once, as the app's renderer and resource handler do.
    var work = Enumerable.Range(0, 32).Select(i => Task.Run(() =>
    {
        if (i % 2 == 0)
        {
            core.ReadResource(again.BookId, "OEBPS/images/figure.svg");
        }
        else
        {
            core.RecentBooks();
        }
    }));
    Task.WaitAll([.. work]);
    Check(true, "concurrent calls complete");
    Console.WriteLine($"Binding check passed: {checks} checks.");
    return 0;
}
catch (Exception e)
{
    Console.Error.WriteLine(e.Message);
    return 1;
}
finally
{
    try
    {
        Directory.Delete(data, recursive: true);
    }
    catch (IOException)
    {
    }
}
