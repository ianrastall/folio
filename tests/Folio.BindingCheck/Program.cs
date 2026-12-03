// Folio binding check: drives the Rust core through the same managed
// interop the app uses. Usage: Folio.BindingCheck <folder of test books>
// (written by `folio fixtures <folder>`). Exits non-zero on the first failure.
using Jupiter.Folio.Interop;
using Jupiter.Folio.Interop.Messages;
using Jupiter.Folio.App;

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

void CheckFolderSearch(FolioCore core)
{
    string folder = Path.Combine(data, "browse");
    string child = Path.Combine(folder, "Shelves");
    string grandchild = Path.Combine(child, "Archive");
    Directory.CreateDirectory(grandchild);
    foreach (string file in new[]
    {
        "Dragon Guide 2.PDF", "Dragon Guide 10.pdf", "Ocean Tales.EPUB", "ignored.png",
        Path.Combine(child, "Dragon Guide 3.epub"), Path.Combine(child, "Spell Guide 4.pdf"),
        Path.Combine(grandchild, "Dragon Quiet Guide.txt"),
    })
    {
        File.WriteAllText(Path.Combine(folder, file), "");
    }
    var supported = new HashSet<string>([".pdf", ".epub", ".txt"], StringComparer.OrdinalIgnoreCase);
    var shallow = BrowseFolderIndex.Scan(folder, false, supported, CancellationToken.None);
    var recursive = BrowseFolderIndex.Scan(folder, true, supported, CancellationToken.None);
    Check(shallow.Count == 3 && shallow.Extensions.SequenceEqual([".epub", ".pdf"]), "a folder-only scan discovers the available readable types");
    Check(recursive.Count == 6 && recursive.Extensions.SequenceEqual([".epub", ".pdf", ".txt"]), "a recursive scan discovers files and types in nested folders");
    var combined = recursive.Find(new(".PDF", "missing SPELL dragon", "guide"), 10, CancellationToken.None);
    Check(combined.Count == 3 && combined.Paths.Any(p => p.EndsWith("Spell Guide 4.pdf")), "extension, any word and the specific string combine case-insensitively");
    var phrase = recursive.Find(new(null, "", "Dragon Guide"), 10, CancellationToken.None);
    Check(phrase.Count == 3 && phrase.Paths.All(p => !p.EndsWith(".txt")), "a specific string is matched as a contiguous phrase");
    var wildcard = recursive.Find(new(".pdf", "", "*GUIDE ?.PDF"), 10, CancellationToken.None);
    Check(wildcard.Count == 2 && wildcard.Paths.All(p => !p.EndsWith("10.pdf")), "wildcards still match a full filename");
    var limited = shallow.Find(new(".pdf", "", ""), 1, CancellationToken.None);
    Check(limited.Count == 2 && Path.GetFileName(limited.Paths.Single()) == "Dragon Guide 2.PDF", "the result cap preserves natural order and the full count");
    var omitted = recursive.Find(new(null, "", "Dragon Guide"), 2, CancellationToken.None,
        new HashSet<string>([Path.Combine(folder, "dragon guide 2.pdf")], StringComparer.OrdinalIgnoreCase));
    Check(omitted.Count == 2 && omitted.Paths.Count == 2 && omitted.Paths.All(File.Exists), "hidden cards are left out before the result cap without changing files");
    File.WriteAllText(Path.Combine(grandchild, "Later.txt"), "");
    Check(recursive.Find(new(".txt", "", ""), 10, CancellationToken.None).Count == 1
        && BrowseFolderIndex.Scan(folder, true, supported, CancellationToken.None).Count == 7, "filters reuse the listing and a new scan sees added files");
    try
    {
        BrowseFolderIndex.Scan(folder, true, supported, new CancellationToken(canceled: true));
        Check(false, "canceled folder scans stop");
    }
    catch (OperationCanceledException)
    {
        Check(true, "canceled folder scans stop");
    }
    if (OperatingSystem.IsWindows())
    {
        string source = Path.Combine(folder, "Dragon Guide 2.PDF");
        string moved = Path.Combine(grandchild, Path.GetFileName(source));
        File.WriteAllText(source, "original");
        File.WriteAllText(moved, "existing");
        try
        {
            BrowseFileOperations.Move(source, moved);
            Check(false, "a move must not overwrite a file");
        }
        catch (IOException)
        {
            Check(File.ReadAllText(source) == "original" && File.ReadAllText(moved) == "existing", "a move must not overwrite a file");
        }
        File.Delete(moved);
        BrowseFileOperations.Move(source, moved);
        Check(!File.Exists(source) && File.ReadAllText(moved) == "original", "a move preserves the bytes and the filename at its destination");
        var updated = recursive.WithFileChange(source, moved, CancellationToken.None);
        var fresh = updated.Find(new(".pdf", "", "Dragon Guide"), 10, CancellationToken.None);
        Check(fresh.Count == 2 && fresh.Paths.Contains(moved) && !fresh.Paths.Contains(source), "a move updates the cached search at the new path");
        var pruned = updated.WithFileChange(moved, null, CancellationToken.None);
        Check(pruned.Count == 5 && BrowseFolderIndex.InScope(folder, moved, true) && !BrowseFolderIndex.InScope(folder, moved, false),
            "a removal updates the cached folder scope");
    }
    var anotherRoot = Directory.CreateDirectory(Path.Combine(data, "second-watch")).FullName;
    string guide = Path.Combine(anotherRoot, "D&D 5e - Dungeon Master Guide 2024.pdf");
    File.WriteAllText(guide, "");
    File.WriteAllText(Path.Combine(anotherRoot, "Monster Manual.pdf"), "");
    var watched = BrowseFolderIndex.ScanWatched([folder, child, anotherRoot, Path.Combine(data, "missing-watch")],
        true, supported, CancellationToken.None);
    Check(watched.Count == BrowseFolderIndex.Scan(folder, true, supported, CancellationToken.None).Count + 2
        && watched.UnreadableFolders == 1, "watched scopes deduplicate overlap and skip a missing root");
    watched.MatchCatalog(core, CancellationToken.None);
    Check(watched.CatalogEditions.SequenceEqual(["5e (2024)"])
        && watched.CatalogMatch(guide)?.BookType == "Core Rulebook"
        && watched.Find(new(".pdf", "", "", "5e (2024)"), 10, CancellationToken.None).Paths.SequenceEqual([guide]),
        "catalog metadata and edition filters combine over watched folders while ambiguous works remain unclassified");
}

void CheckCopyGroups(FolioCore core)
{
    var folder = Directory.CreateDirectory(Path.Combine(data, "copy-groups")).FullName;
    string[] filenames =
    [
        "A Tale.epub", "A_Tale [OCR].pdf", "A Tale - Copy (2).pdf", "A Tale II.pdf", "A Tale (1997).pdf",
        "D&D 5e - Dungeon Master Guide 2024.pdf", "Dungeon Master's Guide (5.5e) [600 dpi].epub",
        "D&D 5e - Dungeon Master Guide 2014.pdf", "Solo Guide.pdf",
    ];
    foreach (string file in filenames)
    {
        File.WriteAllText(Path.Combine(folder, file), "");
    }
    var supported = new HashSet<string>([".pdf", ".epub"], StringComparer.OrdinalIgnoreCase);
    var index = BrowseFolderIndex.Scan(folder, true, supported, CancellationToken.None);
    index.MatchCatalog(core, CancellationToken.None);
    var groups = index.FindCopyGroups(new(null, "", ""), CancellationToken.None);
    Check(groups.Count == 2 && groups[0].Title == "A Tale" && groups[0].Paths.Count == 3
        && groups[1].Paths.Count == 2 && groups[1].Title == "Dungeon Master's Guide · 5e (2024)",
        "copy groups pair different formats, use catalog editions, and skip singleton volumes and years");
    var hidden = new HashSet<string>([Path.Combine(folder, "A_Tale [OCR].pdf")], StringComparer.OrdinalIgnoreCase);
    Check(index.FindCopyGroups(new(".pdf", "", ""), CancellationToken.None).Single().Paths.Count == 2
        && index.FindCopyGroups(new(".pdf", "", "", null), CancellationToken.None, hidden).Count == 0,
        "file type filters and hidden cards apply before deciding whether there are multiple copies");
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
    var epubFacts = core.InspectBook(preview.BookId, 0);
    Check(epubFacts.Facts.Any(f => f.Label == "EPUB version" && f.Value == "3.0")
        && epubFacts.Facts.Any(f => f.Label == "Contents" && f.Value == "Yes"), "EPUB facts cross the binding");
    var epubSample = core.InspectBook(preview.BookId, 0, sampleOnly: true);
    Check(epubSample.Facts.Any(f => f.Label == "Sections") && !epubSample.Facts.Any(f => f.Label == "Words")
        && epubFacts.Facts.Any(f => f.Label == "Words"), "initial EPUB inspection skips the whole-book word count");
    core.CloseBook(preview.BookId);
    core.SavePosition(epub.BookId, new Position { Index = 1, Fraction = 0.5, Progress = 0.6 });
    core.CloseBook(epub.BookId);

    var pdf = core.OpenBook(Path.Combine(books, "sample.pdf"));
    Check(pdf.Layout == BookLayout.Paged && pdf.Pages.Count == 3 && pdf.Toc.Count == 2, "PDF opens as a paged book with pages and outline");
    var page = core.RenderPage(pdf.BookId, 0, 306, 396);
    Check(page.Width == 306 && page.Height == 396 && page.Pixels.Length == 306 * 396 * 4, "PDF page renders at the asked size");
    Check(page.Pixels[0] == 255 && page.Pixels[3] == 255, "PDF page is opaque white paper");
    var pdfFacts = core.InspectBook(pdf.BookId, 0);
    Check(pdfFacts.NativeWidth == 0 && pdfFacts.Center is { X: > 0 and < 1, Y: > 0 and < 1 }
        && pdfFacts.Facts.Any(f => f.Label == "Page kind" && f.Value == "Made digitally"), "PDF inspection returns facts and its text centre");
    var pdfSample = core.InspectBook(pdf.BookId, 0, sampleOnly: true);
    Check(pdfSample.Center?.Equals(pdfFacts.Center) == true && pdfSample.Facts.Any(f => f.Label == "Page kind")
        && !pdfSample.Facts.Any(f => f.Label.EndsWith("pages checked"))
        && pdfFacts.Facts.Any(f => f.Label == "3 pages checked"),
        "initial PDF inspection keeps sample facts and geometry while whole-book inspection checks other pages");
    var whole = core.RenderPage(pdf.BookId, 0, 300, 400);
    var crop = core.RenderRegion(pdf.BookId, 0, 0.25f, 0.25f, 0.75f, 0.75f, 150, 200);
    // PDFium's antialiasing can differ for characters clipped by the bitmap edge.
    const int edge = 4;
    Check(crop.Width == 150 && crop.Height == 200 && Enumerable.Range(edge, crop.Height - 2 * edge).All(y =>
        crop.Pixels.AsSpan((y * crop.Width + edge) * 4, (crop.Width - 2 * edge) * 4)
            .SequenceEqual(whole.Pixels.AsSpan(((y + 100) * whole.Width + 75 + edge) * 4, (crop.Width - 2 * edge) * 4))),
        "an offset PDF region matches the interior of the corresponding whole-page crop");
    try
    {
        core.RenderRegion(pdf.BookId, 0, 0, float.NaN, 1, 1, 600, 600);
        Check(false, "invalid region bounds are refused");
    }
    catch (FolioBookException e)
    {
        Check(e.Kind == ErrorKind.InvalidArgument, "invalid region bounds cross the binding as InvalidArgument");
    }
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
    CheckFolderSearch(core);
    CheckCopyGroups(core);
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
