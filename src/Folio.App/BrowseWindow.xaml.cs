using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Globalization;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.WindowsRuntime;
using Jupiter.Folio.Interop;
using Jupiter.Folio.Interop.Messages;
using Microsoft.UI.Input;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.Foundation;
using Windows.Graphics;
using Windows.System;

namespace Jupiter.Folio.App;

public sealed record BrowseFact(string Label, string Value);

internal sealed record BrowsePage(uint Index, int Count, double Width, double Height, BookFacts Inspection)
{
    public Point Center => Inspection.Center is { } center ? new Point(center.X, center.Y) : new Point(0.5, 0.5);

    public bool HasNativePixels => Inspection.NativeWidth > 0 && Inspection.NativeHeight > 0;
}

public sealed partial class BrowseCard(string path) : INotifyPropertyChanged
{
    public string Path { get; private set; } = path;
    public string Name { get; } = System.IO.Path.GetFileName(path);

    public event PropertyChangedEventHandler? PropertyChanged;

    private ImageSource? _picture;
    private string _excerpt = "", _problem = "", _shown = "";
    private bool _loading = true;
    private bool _best, _canChangeFile = true, _previewFailed, _detailsAvailable;
    private string _catalogLabel = "";
    private double _pictureWidth, _pictureHeight;
    private Thickness _pictureMargin;
    private IReadOnlyList<BrowseFact> _facts = [];

    public ImageSource? Picture { get => _picture; set => Set(ref _picture, value); }

    public double PictureWidth { get => _pictureWidth; set => Set(ref _pictureWidth, value); }

    public double PictureHeight { get => _pictureHeight; set => Set(ref _pictureHeight, value); }

    public Thickness PictureMargin { get => _pictureMargin; set => Set(ref _pictureMargin, value); }

    public string Excerpt { get => _excerpt; set => Set(ref _excerpt, value); }

    public string Problem { get => _problem; set => Set(ref _problem, value); }

    public string Shown { get => _shown; set => Set(ref _shown, value); }

    public IReadOnlyList<BrowseFact> Facts { get => _facts; set => Set(ref _facts, value); }

    public bool Loading { get => _loading; set => Set(ref _loading, value); }

    public bool CanChangeFile { get => _canChangeFile; set => Set(ref _canChangeFile, value); }
    public bool PreviewFailed
    {
        get => _previewFailed;
        set
        {
            Set(ref _previewFailed, value);
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(nameof(RetryVisibility)));
        }
    }
    public bool DetailsAvailable
    {
        get => _detailsAvailable;
        set
        {
            Set(ref _detailsAvailable, value);
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(nameof(DetailsVisibility)));
        }
    }
    public Visibility RetryVisibility => PreviewFailed ? Visibility.Visible : Visibility.Collapsed;
    public Visibility DetailsVisibility => DetailsAvailable ? Visibility.Visible : Visibility.Collapsed;
    public string CatalogLabel
    {
        get => _catalogLabel;
        set
        {
            Set(ref _catalogLabel, value);
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(nameof(CatalogVisibility)));
        }
    }
    public Visibility CatalogVisibility => CatalogLabel.Length == 0 ? Visibility.Collapsed : Visibility.Visible;

    public Visibility BestVisibility => _best ? Visibility.Visible : Visibility.Collapsed;
    public string BestGlyph => _best ? "\uE735" : "\uE734";
    public string BestAction => _best ? "Unmark best copy" : "Mark as best copy";

    internal void MarkBest(bool best)
    {
        if (_best != best)
        {
            _best = best;
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(nameof(BestVisibility)));
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(nameof(BestGlyph)));
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(nameof(BestAction)));
        }
    }

    internal void Relocate(string destination)
    {
        Path = destination;
        Facts = Facts.Select(fact => fact.Label == "Folder"
            ? new BrowseFact(fact.Label, System.IO.Path.GetDirectoryName(destination) ?? "")
            : fact).ToArray();
    }

    internal BrowsePage? Page { get; set; }
    internal bool Inspected { get; set; }
    internal Point Center { get; set; } = new(0.5, 0.5);
    internal string? Zoom { get; set; }
    internal long Frame { get; set; }
    internal long DrawnFrame { get; set; }
    internal long LastDraw { get; set; }

    private void Set<T>(ref T field, T value, [CallerMemberName] string name = "")
    {
        if (!EqualityComparer<T>.Default.Equals(field, value))
        {
            field = value;
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
        }
    }
}

public sealed partial class BrowseWindow : Window
{
    public const int MaxBooks = 300;
    private const double SnapshotSize = 600;
    private const double PointsToDips = 96.0 / 72.0;
    private const string AllFileTypes = "All file types";
    private const string AllBooks = "All books";
    private const string AllDndBooks = "All D&D books";
    private static readonly string[] ZoomSteps = ["1", "1.5", "2", "3", "4"];

    private readonly MainWindow _main;
    private readonly FolioCore _core;
    private readonly ObservableCollection<BrowseCard> _cards = [];
    private readonly HashSet<FrameworkElement> _visible = [];
    private readonly HashSet<string> _hiddenPaths = new(StringComparer.OrdinalIgnoreCase);
    private readonly SemaphoreSlim _previewAccess = new(1);
    private string? _bestPath, _fileActionPath;
    private bool _searchRequestedDuringScan;
    private string _description = "";
    private string? _folder;
    private string[]? _watchedFolders;
    private readonly List<FileSystemWatcher> _watchers = [];
    private Microsoft.UI.Dispatching.DispatcherQueueTimer? _watchTimer;
    private int _watchDirty;
    private bool _updatingCatalog;
    private IReadOnlyList<BrowseCopyGroup> _copyGroups = [];
    private bool _updatingCopyGroups;
    private BrowseFolderIndex? _folderIndex;
    private CancellationTokenSource? _folderScan, _folderSearch;
    private bool _hasSearchedFolder;
    private int? _folderMatchCount;
    private int _sampleGeneration;
    private long _drawOrder;
    private bool _closed, _ready, _working, _updatingZoom;
    private Point? _linkedCenter;
    private BrowseCard? _active;
    private double _scale = 1;
    private XamlRoot? _xamlRoot;
    private UIElement? _dragSurface;
    private uint _dragPointer;
    private Point _lastPointer;

    public BrowseWindow(MainWindow main, FolioCore core)
    {
        _main = main;
        _core = core;
        InitializeComponent();
        Title = $"Browse - {MainWindow.AppTitle}";
        AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "Assets", "AppIcon.ico"));
        App.Current.Accent.Attach(Root);
        App.Current.Theme.Attach(this);
        Closed += (_, _) =>
        {
            _closed = true;
            StopWatching();
            CancelFolderWork();
            if (_xamlRoot is not null)
            {
                _xamlRoot.Changed -= OnXamlRootChanged;
            }
            App.Current.Accent.Detach(Root);
            App.Current.Theme.Detach(this);
        };
        Cards.ItemsSource = _cards;
        SelectTag(SampleBox, App.Current.Settings.BrowseSample, fallback: 1);
        SelectTag(ZoomBox, App.Current.Settings.BrowseZoom, fallback: 0);
        RerollButton.Visibility = SampleSetting == "random" ? Visibility.Visible : Visibility.Collapsed;

        Root.Loaded += (_, _) =>
        {
            if (_ready)
            {
                return;
            }
            _xamlRoot = Root.XamlRoot;
            _scale = _xamlRoot.RasterizationScale;
            _xamlRoot.Changed += OnXamlRootChanged;
            var area = DisplayArea.GetFromWindowId(_main.AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
            int width = Math.Min((int)(1600 * _scale), area.Width);
            int height = Math.Min((int)(1000 * _scale), area.Height);
            AppWindow.MoveAndResize(new RectInt32(area.X + (area.Width - width) / 2, area.Y + (area.Height - height) / 2, width, height));
            if (AppWindow.Presenter is OverlappedPresenter presenter)
            {
                presenter.PreferredMinimumWidth = (int)(720 * _scale);
                presenter.PreferredMinimumHeight = (int)(480 * _scale);
            }
            _ready = true;
            if (HasFolderScope)
            {
                SpecificBox.Focus(FocusState.Programmatic);
            }
            QueueWork();
        };
    }

    private static void SelectTag(ComboBox box, string tag, int fallback)
    {
        int index = box.Items.OfType<ComboBoxItem>().ToList().FindIndex(i => i.Tag as string == tag);
        box.SelectedIndex = index < 0 ? fallback : index;
    }

    private static string Tag(ComboBox box, string fallback) => (box.SelectedItem as ComboBoxItem)?.Tag as string ?? fallback;

    private string SampleSetting => Tag(SampleBox, "10");
    private bool Linked => LinkedBox.IsChecked == true;
    private string CommonZoom => App.Current.Settings.BrowseZoom;

    public void Show(IEnumerable<string> paths, string description)
    {
        StopWatching();
        CancelFolderWork();
        _folder = null;
        _watchedFolders = null;
        FolderSearch.Visibility = Visibility.Collapsed;
        ResetCopyNavigation();
        ResetCardActions();
        ReplaceBooks(paths, description);
    }

    internal void ShowFolder(string folder)
    {
        StopWatching();
        _folder = folder;
        _watchedFolders = null;
        BeginFolderView(folder, showResults: false);
    }

    internal void ShowWatchedFolders(IReadOnlyList<string> folders)
    {
        _folder = null;
        _watchedFolders = folders.ToArray();
        BeginFolderView(WatchedFolderLabel, showResults: true);
        WatchCurrentFolders();
    }

    internal void UpdateWatchedFolders(IReadOnlyList<string> folders)
    {
        if (_watchedFolders is not null)
        {
            _watchedFolders = folders.ToArray();
            FolderText.Text = WatchedFolderLabel;
            WatchCurrentFolders();
            _ = ScanFolderAsync();
        }
    }

    private string WatchedFolderLabel => _watchedFolders switch
    {
        [string folder] => folder,
        { Length: > 1 } folders => $"{folders.Length:N0} watched folders",
        _ => "Add a folder in Settings to watch it here.",
    };

    private bool HasFolderScope => _folder is not null || _watchedFolders is not null;

    private void BeginFolderView(string label, bool showResults)
    {
        CancelFolderWork();
        _hasSearchedFolder = showResults || MultipleCopies;
        ResetCardActions();
        ResetCopyNavigation();
        FolderSearch.Visibility = Visibility.Visible;
        AddBooksButton.IsEnabled = !MultipleCopies;
        ChangeFolderButton.Visibility = _watchedFolders is null ? Visibility.Visible : Visibility.Collapsed;
        FolderText.Text = label;
        FileTypeBox.ItemsSource = new[] { AllFileTypes };
        FileTypeBox.SelectedIndex = 0;
        UpdateCatalogOptions([]);
        ReplaceBooks([], "");
        if (_ready)
        {
            SpecificBox.Focus(FocusState.Programmatic);
            SpecificBox.SelectAll();
        }
        _ = ScanFolderAsync();
    }

    private void WatchCurrentFolders()
    {
        StopWatching();
        if (_watchedFolders is not { Length: > 0 } folders)
        {
            return;
        }
        foreach (string folder in folders)
        {
            if (!Directory.Exists(folder))
            {
                continue;
            }
            try
            {
                var watcher = new FileSystemWatcher(folder)
                {
                    IncludeSubdirectories = SubfoldersBox.IsChecked == true,
                    NotifyFilter = NotifyFilters.FileName | NotifyFilters.DirectoryName,
                };
                _watchers.Add(watcher);
                watcher.Created += MarkWatchDirty;
                watcher.Deleted += MarkWatchDirty;
                watcher.Renamed += MarkWatchDirty;
                watcher.Error += (_, _) => Interlocked.Exchange(ref _watchDirty, 1);
                watcher.EnableRaisingEvents = true;
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException or ArgumentException)
            {
                AppLog.Write($"Browse could not watch {folder}: {e.Message}");
            }
        }
        var timer = DispatcherQueue.CreateTimer();
        timer.Interval = TimeSpan.FromMilliseconds(900);
        timer.Tick += (_, _) =>
        {
            if (_folderScan is null && _fileActionPath is null && Interlocked.Exchange(ref _watchDirty, 0) != 0)
            {
                _ = ScanFolderAsync();
            }
        };
        _watchTimer = timer;
        timer.Start();
    }

    private void MarkWatchDirty(object sender, FileSystemEventArgs e) =>
        Interlocked.Exchange(ref _watchDirty, 1);

    private void StopWatching()
    {
        _watchTimer?.Stop();
        _watchTimer = null;
        foreach (var watcher in _watchers)
        {
            watcher.Dispose();
        }
        _watchers.Clear();
        Interlocked.Exchange(ref _watchDirty, 0);
    }

    private bool ReplaceBooks(IEnumerable<string> paths, string description, int? folderMatchCount = null, bool keepExisting = false)
    {
        _description = description;
        _folderMatchCount = folderMatchCount;
        if (keepExisting && _cards.Select(card => card.Path).SequenceEqual(paths.Take(MaxBooks), StringComparer.OrdinalIgnoreCase))
        {
            foreach (var card in _cards)
            {
                card.CatalogLabel = CatalogLabel(card.Path);
            }
            ShowStatus();
            QueueWork();
            return false;
        }
        _sampleGeneration++;
        _cards.Clear();
        _linkedCenter = null;
        _active = null;
        UpdateZoomBox(CommonZoom);
        AddBooks(paths);
        return true;
    }

    private void AddBooks(IEnumerable<string> paths, bool restoreHidden = false)
    {
        var known = new HashSet<string>(_cards.Select(c => c.Path), StringComparer.OrdinalIgnoreCase);
        var added = paths.Where(path => (restoreHidden || !_hiddenPaths.Contains(path)) && known.Add(path)).ToList();
        added.Sort(BrowseFolderIndex.ComparePaths);
        foreach (string path in added.Take(Math.Max(0, MaxBooks - _cards.Count)))
        {
            _hiddenPaths.Remove(path);
            _cards.Add(NewCard(path));
        }
        ShowStatus();
        QueueWork();
    }

    private static bool SamePath(string? a, string? b) => string.Equals(a, b, StringComparison.OrdinalIgnoreCase);

    private BrowseCard NewCard(string path)
    {
        var card = new BrowseCard(path)
        {
            CanChangeFile = !SamePath(path, _fileActionPath),
            CatalogLabel = CatalogLabel(path),
        };
        card.MarkBest(SamePath(path, _bestPath));
        return card;
    }

    private string CatalogLabel(string path) => _folderIndex?.CatalogMatch(path) is { } book
        ? $"{book.Title} · {book.Edition} · {book.BookType}" : "";

    private void ResetCardActions()
    {
        _hiddenPaths.Clear();
        _bestPath = null;
        FileNotice.IsOpen = false;
    }

    private void ShowStatus()
    {
        if (_cards.Count == 0)
        {
            StatusText.Text = _description;
            return;
        }
        string count = _folderMatchCount > MaxBooks ? $"{_cards.Count:N0} of {_folderMatchCount:N0} matching books"
            : _cards.Count == 1 ? "1 book" : $"{_cards.Count} books";
        string limit = _folderMatchCount is null && _cards.Count >= MaxBooks ? $" (up to {MaxBooks} shown)" : "";
        StatusText.Text = $"{count}{limit} · {_description}";
    }

    private void OnCardLoaded(object sender, RoutedEventArgs e) => Track((FrameworkElement)sender, true);

    private void OnCardUnloaded(object sender, RoutedEventArgs e) => Track((FrameworkElement)sender, false);

    private void OnCardDataContextChanged(FrameworkElement sender, DataContextChangedEventArgs e)
    {
        // A recycled tile can change books without moving in the viewport.
        if (_visible.Contains(sender))
        {
            QueueWork();
        }
    }

    private void OnCardViewportChanged(FrameworkElement sender, EffectiveViewportChangedEventArgs e)
    {
        var view = e.EffectiveViewport;
        bool visible = view.Width > 0 && view.Height > 0
            && view.X < sender.ActualWidth && view.Right > 0
            && view.Y < sender.ActualHeight && view.Bottom > 0;
        Track(sender, visible);
    }

    private void Track(FrameworkElement element, bool visible)
    {
        if (visible)
        {
            _visible.Add(element);
            QueueWork();
        }
        else
        {
            _visible.Remove(element);
        }
    }

    private bool IsVisible(BrowseCard card) => _visible.Any(tile => ReferenceEquals(tile.DataContext, card));

    private void QueueWork()
    {
        if (_ready && !_closed && !_working)
        {
            _working = DispatcherQueue.TryEnqueue(async () => await WorkAsync());
        }
    }

    /// <summary>Render visible cards before updating existing snapshots. One worker takes the latest requested frame.</summary>
    private async Task WorkAsync()
    {
        try
        {
            while (!_closed)
            {
                var visible = _visible.Select(tile => tile.DataContext).OfType<BrowseCard>()
                    .Where(c => c.CanChangeFile && _cards.Contains(c)).ToHashSet();
                var card = _cards.FirstOrDefault(c => visible.Contains(c)
                    && (!c.Inspected || (c.Page is not null && c.Picture is null && c.DrawnFrame != c.Frame)))
                    ?? visible.Where(c => c.Page is not null && c.DrawnFrame != c.Frame).MinBy(c => c.LastDraw);
                // A small comparison can finish even if a virtualized tile has
                // not reported its viewport yet. Large folders stay on demand.
                if (card is null && _cards.Count <= 6)
                {
                    card = _cards.FirstOrDefault(c => c.CanChangeFile && !c.Inspected);
                }
                if (card is null)
                {
                    return;
                }
                int generation = _sampleGeneration;
                string path = card.Path;
                long frame = card.Frame;
                var pose = new PreviewPose(Linked ? CommonZoom : card.Zoom ?? CommonZoom, _scale,
                    Linked ? _linkedCenter : card.Inspected ? card.Center : null);
                try
                {
                    if (!card.Inspected)
                    {
                        string sampleSetting = SampleSetting;
                        var result = await PreviewAsync(() => Inspect(path, sampleSetting, pose));
                        if (!CurrentPreview(card, path, generation))
                        {
                            continue;
                        }
                        card.Facts = result.Facts;
                        card.Shown = result.Shown;
                        card.Excerpt = result.Text;
                        card.Problem = result.Problem;
                        card.DetailsAvailable = result.HasDetails;
                        card.Page = result.Page;
                        card.Inspected = true;
                        if (result.Page is { } page)
                        {
                            card.Center = page.Center;
                            if (page.Inspection.Center is not null && _linkedCenter is null)
                            {
                                _linkedCenter = page.Center;
                                if (Linked)
                                {
                                    foreach (var other in _cards.Where(other => other != card))
                                    {
                                        other.Frame++;
                                    }
                                }
                            }
                            ApplyPicture(card, page, result.Picture!.Value, pose);
                        }
                    }
                    else
                    {
                        var sampled = card.Page!;
                        var picture = await PreviewAsync(() => WithPreview(path, book => Draw(book.BookId, sampled, pose)));
                        if (!CurrentPreview(card, path, generation))
                        {
                            continue;
                        }
                        ApplyPicture(card, sampled, picture, pose);
                    }
                    card.PreviewFailed = false;
                }
                catch (Exception e) when (IsPreviewError(e))
                {
                    if (!CurrentPreview(card, path, generation))
                    {
                        continue;
                    }
                    card.Problem = e is FolioCoreException ? e.Message : "The preview could not be displayed.";
                    card.PreviewFailed = true;
                    card.Inspected = true;
                    AppLog.Write($"Browse could not preview {path}: {e.Message}");
                }
                card.Loading = false;
                card.LastDraw = ++_drawOrder;
                card.DrawnFrame = frame;
                TrimOffscreenPictures();
            }
        }
        finally
        {
            _working = false;
        }
    }

    private bool CurrentPreview(BrowseCard card, string path, int generation) =>
        !_closed && generation == _sampleGeneration && card.CanChangeFile
        && SamePath(card.Path, path) && _cards.Contains(card);

    private static bool IsPreviewError(Exception e) => e is FolioCoreException or COMException or IOException
        or UnauthorizedAccessException or ArgumentException or InvalidOperationException or OverflowException;

    private void TrimOffscreenPictures()
    {
        // Keep recent frames around when scrolling back, with a pixel budget independent of display scaling.
        const long budget = 24L * 1024 * 1024;
        long bytes = 0;
        foreach (var card in _cards.Where(c => c.Picture is not null && !IsVisible(c)).OrderByDescending(c => c.LastDraw))
        {
            var bitmap = (WriteableBitmap)card.Picture!;
            long size = (long)bitmap.PixelWidth * bitmap.PixelHeight * 4;
            if (bytes + size <= budget)
            {
                bytes += size;
            }
            else
            {
                card.Picture = null;
                if (!card.PreviewFailed)
                {
                    card.DrawnFrame = -1;
                    card.Loading = true;
                }
            }
        }
    }

    private async Task<T> PreviewAsync<T>(Func<T> draw)
    {
        await _previewAccess.WaitAsync();
        try
        {
            return await Task.Run(draw);
        }
        finally
        {
            _previewAccess.Release();
        }
    }

    private readonly record struct PreviewPose(string Zoom, double Scale, Point? Center);
    private readonly record struct PreviewPicture(RenderedPage Image, int Left, int Top);
    private sealed record InspectionResult(IReadOnlyList<BrowseFact> Facts, string Shown, string Text, string Problem,
        BrowsePage? Page, PreviewPicture? Picture, bool HasDetails);

    private InspectionResult Inspect(string path, string sampleSetting, PreviewPose pose)
    {
        var facts = new List<BrowseFact> { new("Folder", Path.GetDirectoryName(path) ?? "") };
        try
        {
            var file = new FileInfo(path);
            double bytes = file.Length;
            string size = bytes >= 1024 * 1024 ? $"{bytes / (1024 * 1024):0.0} MB" : $"{bytes / 1024:0.0} KB";
            facts.Add(new BrowseFact("File size", size));
            facts.Add(new BrowseFact("Last modified", file.LastWriteTime.ToString("g", CultureInfo.CurrentCulture)));
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            AppLog.Write($"Browse could not read file details for {path}: {e.Message}");
        }
        return WithPreview(path, book =>
        {
            facts.Add(new BrowseFact("Format", book.FormatName));
            bool paged = book.Layout == BookLayout.Paged;
            int count = paged ? book.Pages.Count : book.Spine.Count;
            uint index = (uint)(sampleSetting switch
            {
                "3" => Math.Min(2, Math.Max(0, count - 1)),
                "random" => Random.Shared.Next(Math.Max(1, count)),
                _ => Math.Min(9, Math.Max(0, count - 1)),
            });
            var inspection = _core.InspectBook(book.BookId, index, sampleOnly: true);
            facts.AddRange(inspection.Facts.Select(f => new BrowseFact(f.Label, f.Value)));
            if (paged)
            {
                var size = book.Pages[(int)index];
                var sampled = new BrowsePage(index, count, size.Width, size.Height, inspection);
                var picture = Draw(book.BookId, sampled, pose);
                return new InspectionResult(facts, "", "", "", sampled, picture, book.Format == BookFormat.Pdf);
            }
            var excerpt = _core.SampleText(book.BookId, index);
            string section = $"Section {excerpt.Index + 1} of {count}";
            return new InspectionResult(facts, section, excerpt.Text,
                string.IsNullOrWhiteSpace(excerpt.Text) ? "This book has no text to show." : "", null, null, true);
        });
    }

    private T WithPreview<T>(string path, Func<BookInfo, T> use)
    {
        var book = _core.PreviewBook(path);
        try
        {
            return use(book);
        }
        finally
        {
            try
            {
                _core.CloseBook(book.BookId);
            }
            catch (FolioCoreException e)
            {
                AppLog.Write($"Browse could not close {path}: {e.Message}");
            }
        }
    }

    private readonly record struct Axis(float Start, float End, uint Length, int Offset);

    private static Axis CropAxis(double center, int extent, int viewport)
    {
        int start = (int)Math.Round(center * extent - viewport / 2.0);
        int from = Math.Max(0, start);
        int to = Math.Min(extent, start + viewport);
        return new Axis((float)from / extent, (float)to / extent, (uint)(to - from), from - start);
    }

    private static (double Width, double Height) PixelExtent(BrowsePage page, string zoom, double scale)
    {
        if (zoom == "native" && page.HasNativePixels)
        {
            return (page.Inspection.NativeWidth, page.Inspection.NativeHeight);
        }
        double factor = ZoomFactor(zoom);
        return (page.Width * PointsToDips * factor * scale, page.Height * PointsToDips * factor * scale);
    }

    private static double ZoomFactor(string zoom) =>
        ZoomSteps.Contains(zoom) ? double.Parse(zoom, CultureInfo.InvariantCulture) : 1;

    private static (Axis X, Axis Y) Plan(BrowsePage page, string zoom, double scale, Point center)
    {
        var extent = PixelExtent(page, zoom, scale);
        int side = (int)Math.Round(SnapshotSize * scale);
        int w = (int)Math.Clamp(Math.Round(extent.Width), 1, 500_000);
        int h = (int)Math.Clamp(Math.Round(extent.Height), 1, 500_000);
        return (CropAxis(center.X, w, side), CropAxis(center.Y, h, side));
    }

    private PreviewPicture Draw(ulong bookId, BrowsePage page, PreviewPose pose)
    {
        var region = Plan(page, pose.Zoom, pose.Scale, pose.Center ?? page.Center);
        var image = _core.RenderRegion(bookId, page.Index,
            region.X.Start, region.Y.Start, region.X.End, region.Y.End, region.X.Length, region.Y.Length);
        return new PreviewPicture(image, region.X.Offset, region.Y.Offset);
    }

    private static void ApplyPicture(BrowseCard card, BrowsePage sampled, PreviewPicture picture, PreviewPose pose)
    {
        var image = picture.Image;
        var bitmap = new WriteableBitmap(image.Width, image.Height);
        using (var stream = bitmap.PixelBuffer.AsStream())
        {
            stream.Write(image.Pixels);
        }
        bitmap.Invalidate();
        card.PictureWidth = image.Width / pose.Scale;
        card.PictureHeight = image.Height / pose.Scale;
        card.PictureMargin = new Thickness(picture.Left / pose.Scale, picture.Top / pose.Scale, 0, 0);
        card.Picture = bitmap;
        card.Problem = "";
        string zoomLabel = pose.Zoom == "native"
            ? sampled.HasNativePixels ? "Native pixels" : "100% (no native pixels)"
            : $"{ZoomFactor(pose.Zoom) * 100:0}%";
        card.Shown = $"Page {sampled.Index + 1} of {sampled.Count} · {zoomLabel}";
    }

    private void OnSampleChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_ready)
        {
            return;
        }
        App.Current.Settings.BrowseSample = SampleSetting;
        App.Current.Settings.Save();
        RerollButton.Visibility = SampleSetting == "random" ? Visibility.Visible : Visibility.Collapsed;
        Resample();
    }

    private void OnReroll(object sender, RoutedEventArgs e) => Resample();

    private void Resample()
    {
        _sampleGeneration++;
        _linkedCenter = null;
        foreach (var card in _cards)
        {
            ResetPreview(card);
        }
        QueueWork();
    }

    private static void ResetPreview(BrowseCard card)
    {
        card.Inspected = false;
        card.Loading = true;
        card.PreviewFailed = false;
        card.DetailsAvailable = false;
        card.Page = null;
        card.Picture = null;
        card.Excerpt = card.Problem = card.Shown = "";
    }

    private void OnRetryPreview(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { DataContext: BrowseCard card } && _cards.Contains(card) && card.PreviewFailed)
        {
            ResetPreview(card);
            QueueWork();
        }
    }

    private async void OnBookDetails(object sender, RoutedEventArgs e)
    {
        if (sender is not FrameworkElement { DataContext: BrowseCard card } || !card.DetailsAvailable
            || !card.CanChangeFile || !_cards.Contains(card))
        {
            return;
        }

        int generation = _sampleGeneration;
        string path = card.Path;
        uint page = card.Page?.Index ?? 0;
        card.DetailsAvailable = false;
        try
        {
            var inspection = await PreviewAsync(() => WithPreview(path, book => _core.InspectBook(book.BookId, page)));
            if (CurrentPreview(card, path, generation))
            {
                var fileFacts = card.Facts.TakeWhile(fact => fact.Label != "Format");
                var format = card.Facts.FirstOrDefault(fact => fact.Label == "Format");
                card.Facts = fileFacts.Concat(format is null ? [] : [format])
                    .Concat(inspection.Facts.Select(f => new BrowseFact(f.Label, f.Value))).ToArray();
            }
        }
        catch (Exception error) when (IsPreviewError(error))
        {
            AppLog.Write($"Browse could not inspect {path}: {error.Message}");
            if (CurrentPreview(card, path, generation))
            {
                card.DetailsAvailable = true;
                ShowFileNotice(InfoBarSeverity.Warning, "Book details unavailable", error.Message);
            }
        }
    }

    private void OnZoomChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_ready || _updatingZoom)
        {
            return;
        }
        string zoom = Tag(ZoomBox, "1");
        if (!Linked)
        {
            var active = _active?.Page is not null ? _active
                : _cards.FirstOrDefault(c => c.Page is not null && IsVisible(c));
            if (active is not null)
            {
                _active = active;
                active.Zoom = zoom;
                Redraw(active);
                return;
            }
        }
        SetCommonZoom(zoom);
    }

    private void SetCommonZoom(string zoom)
    {
        App.Current.Settings.BrowseZoom = zoom;
        App.Current.Settings.Save();
        RedrawAll();
    }

    private void UpdateZoomBox(string zoom)
    {
        _updatingZoom = true;
        SelectTag(ZoomBox, zoom, fallback: 0);
        _updatingZoom = false;
    }

    private void OnLinkChanged(object sender, RoutedEventArgs e)
    {
        if (!_ready)
        {
            return;
        }
        if (Linked)
        {
            _linkedCenter = _active?.Center ?? _linkedCenter;
            string zoom = _active?.Zoom ?? CommonZoom;
            UpdateZoomBox(zoom);
            SetCommonZoom(zoom);
        }
        else
        {
            foreach (var card in _cards)
            {
                card.Center = _linkedCenter ?? card.Center;
                card.Zoom = null;
            }
        }
    }

    private void OnXamlRootChanged(XamlRoot sender, XamlRootChangedEventArgs e)
    {
        if (_scale != sender.RasterizationScale)
        {
            _scale = sender.RasterizationScale;
            RedrawAll();
        }
    }

    private void Redraw(BrowseCard card)
    {
        card.Frame++;
        QueueWork();
    }

    private void RedrawAll()
    {
        foreach (var card in _cards)
        {
            card.Frame++;
        }
        QueueWork();
    }

    private void ActivateCard(BrowseCard card)
    {
        _active = card;
        if (!Linked)
        {
            UpdateZoomBox(card.Zoom ?? CommonZoom);
        }
    }

    private void OnSnapshotPressed(object sender, PointerRoutedEventArgs e)
    {
        if (sender is not FrameworkElement surface || surface.DataContext is not BrowseCard { Page: not null } card)
        {
            return;
        }
        var pointer = e.GetCurrentPoint(surface);
        if (e.Pointer.PointerDeviceType == PointerDeviceType.Mouse && !pointer.Properties.IsLeftButtonPressed)
        {
            return;
        }
        ActivateCard(card);
        if (_dragSurface is null && surface.CapturePointer(e.Pointer))
        {
            _dragSurface = surface;
            _dragPointer = e.Pointer.PointerId;
            _lastPointer = pointer.Position;
            e.Handled = true;
        }
    }

    private void OnSnapshotMoved(object sender, PointerRoutedEventArgs e)
    {
        if (sender is not FrameworkElement surface || surface != _dragSurface || e.Pointer.PointerId != _dragPointer
            || surface.DataContext is not BrowseCard { Page: { } page } card)
        {
            return;
        }
        var point = e.GetCurrentPoint(surface).Position;
        var center = Linked ? _linkedCenter ?? new Point(0.5, 0.5) : card.Center;
        var extent = PixelExtent(page, Linked ? CommonZoom : card.Zoom ?? CommonZoom, _scale);
        var moved = new Point(Math.Clamp(center.X - (point.X - _lastPointer.X) * _scale / extent.Width, 0, 1),
            Math.Clamp(center.Y - (point.Y - _lastPointer.Y) * _scale / extent.Height, 0, 1));
        _lastPointer = point;
        if (moved == center)
        {
            return;
        }
        if (Linked)
        {
            _linkedCenter = moved;
            RedrawAll();
        }
        else
        {
            card.Center = moved;
            Redraw(card);
        }
        e.Handled = true;
    }

    private void OnSnapshotReleased(object sender, PointerRoutedEventArgs e)
    {
        if (sender is UIElement surface && surface == _dragSurface && e.Pointer.PointerId == _dragPointer)
        {
            _dragSurface = null;
            surface.ReleasePointerCapture(e.Pointer);
            e.Handled = true;
        }
    }

    private void OnSnapshotWheel(object sender, PointerRoutedEventArgs e)
    {
        // Ordinary wheel input scrolls through the candidate list.
        if ((e.KeyModifiers & VirtualKeyModifiers.Control) == 0
            || sender is not FrameworkElement surface || surface.DataContext is not BrowseCard { Page: not null } card)
        {
            return;
        }
        int delta = e.GetCurrentPoint(surface).Properties.MouseWheelDelta;
        if (delta == 0)
        {
            return;
        }
        ActivateCard(card);
        int step = Math.Max(0, Array.IndexOf(ZoomSteps, Linked ? CommonZoom : card.Zoom ?? CommonZoom));
        string zoom = ZoomSteps[Math.Clamp(step + Math.Sign(delta), 0, ZoomSteps.Length - 1)];
        SelectTag(ZoomBox, zoom, fallback: 0);
        e.Handled = true;
    }

    private async void OnAdd(object sender, RoutedEventArgs e)
    {
        var paths = await _main.PickBooksAsync(AppWindow.Id);
        if (!_closed && paths.Count > 0 && (!HasFolderScope || !MultipleCopies))
        {
            AddBooks(paths, restoreHidden: true);
        }
    }

    private void OnCardFocus(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { DataContext: BrowseCard { Page: not null } card })
        {
            ActivateCard(card);
        }
    }

    private void OnOpenCard(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { DataContext: BrowseCard { CanChangeFile: true } card })
        {
            _main.OpenFromBrowse(card.Path);
        }
    }

    private void OnCardClick(object sender, ItemClickEventArgs e)
    {
        if (e.ClickedItem is BrowseCard { CanChangeFile: true } card)
        {
            _main.OpenFromBrowse(card.Path);
        }
    }

    private void OnBestCard(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { DataContext: BrowseCard card } && _cards.Contains(card))
        {
            _bestPath = SamePath(card.Path, _bestPath) ? null : card.Path;
            UpdateBestCards();
        }
    }

    private void UpdateBestCards()
    {
        foreach (var candidate in _cards)
        {
            candidate.MarkBest(SamePath(candidate.Path, _bestPath));
        }
    }

    private void OnHideCard(object sender, RoutedEventArgs e)
    {
        if (sender is FrameworkElement { DataContext: BrowseCard card } && _cards.Contains(card))
        {
            _hiddenPaths.Add(card.Path);
            if (SamePath(_bestPath, card.Path))
            {
                _bestPath = null;
            }
            ReplaceCard(card, null);
            if (HasFolderScope && MultipleCopies)
            {
                _ = SearchFolderAsync();
            }
        }
    }

    private void ReplaceCard(BrowseCard card, string? destination)
    {
        if (destination is not null && !_cards.Any(other => SamePath(other.Path, destination)))
        {
            // The file's bytes and name are the same. Keep the preview and its place in the comparison.
            card.Relocate(destination);
            return;
        }
        if (ReferenceEquals(_active, card))
        {
            _active = null;
            UpdateZoomBox(CommonZoom);
        }
        card.Picture = null;
        _cards.Remove(card);
        _folderMatchCount = null;
        ShowStatus();
        if (_cards.Count == 0)
        {
            StatusText.Text = "No books to compare";
        }
        QueueWork();
    }

    private async void OnMoveCard(object sender, RoutedEventArgs e) => await ChangeFileAsync(sender, recycle: false);

    private async void OnRecycleCard(object sender, RoutedEventArgs e) => await ChangeFileAsync(sender, recycle: true);

    private async Task ChangeFileAsync(object sender, bool recycle)
    {
        if (_fileActionPath is not null || sender is not FrameworkElement { DataContext: BrowseCard card } || !_cards.Contains(card))
        {
            return;
        }
        string source = card.Path;
        string? destination = null;
        _fileActionPath = source;
        card.CanChangeFile = false;
        FileNotice.IsOpen = false;
        try
        {
            if (recycle)
            {
                if (!await ConfirmRecycleAsync(source))
                {
                    return;
                }
            }
            else
            {
                var folder = await _main.PickBrowseFolderAsync(AppWindow.Id, Path.GetDirectoryName(source));
                if (folder is null || _closed)
                {
                    return;
                }
                destination = Path.Combine(folder, card.Name);
                if (SamePath(source, destination))
                {
                    ShowFileNotice(InfoBarSeverity.Informational, "Already in this folder", source);
                    return;
                }
            }

            nint owner = WinRT.Interop.WindowNative.GetWindowHandle(this);
            await _previewAccess.WaitAsync();
            try
            {
                if (_closed || !_cards.Contains(card))
                {
                    return;
                }
                if (destination is null)
                {
                    await BrowseFileOperations.RecycleAsync(source, owner);
                }
                else
                {
                    await Task.Run(() => BrowseFileOperations.Move(source, destination));
                }
            }
            finally
            {
                _previewAccess.Release();
            }
            _main.BrowseFileChanged(source, destination);
            if (_closed)
            {
                return;
            }
            if (SamePath(_bestPath, source))
            {
                _bestPath = destination;
            }
            if (destination is not null)
            {
                _hiddenPaths.Remove(destination);
            }
            if (_cards.FirstOrDefault(current => SamePath(current.Path, source)) is { } changed)
            {
                bool inScope = destination is not null && (!HasFolderScope
                    || (_watchedFolders ?? [_folder!]).Any(folder =>
                        BrowseFolderIndex.InScope(folder, destination, SubfoldersBox.IsChecked == true)));
                ReplaceCard(changed, inScope ? destination : null);
            }
            UpdateBestCards();
            ShowFileNotice(InfoBarSeverity.Success, recycle ? "Sent to Recycle Bin" : "File moved", destination ?? source);
            if (HasFolderScope)
            {
                _ = ScanFolderAsync(source, destination);
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or COMException or InvalidOperationException)
        {
            AppLog.Write($"Browse could not change {source}: {e.Message}");
            string message = e is IOException { HResult: unchecked((int)0x80070050) or unchecked((int)0x800700B7) } && destination is not null
                ? $"A file is already present at {destination}. The original is still in its folder."
                : e.Message;
            ShowFileNotice(InfoBarSeverity.Error, recycle ? "File could not be sent to the Recycle Bin" : "File could not be moved", message);
        }
        finally
        {
            _fileActionPath = null;
            card.CanChangeFile = true;
            foreach (var candidate in _cards.Where(current => SamePath(current.Path, source)))
            {
                candidate.CanChangeFile = true;
            }
            QueueWork();
        }
    }

    private async Task<bool> ConfirmRecycleAsync(string path)
    {
        var message = new TextBlock
        {
            Text = $"Send this file to the Recycle Bin?\n\n{path}"
                + (_main.IsBookOpen(path) ? "\n\nIts reader tab will close." : ""),
            TextWrapping = TextWrapping.Wrap,
            Style = (Style)Application.Current.Resources["JupiterBodyTextStyle"],
        };
        var dialog = new ContentDialog
        {
            Title = "Send file to Recycle Bin",
            Content = message,
            PrimaryButtonText = "Send to Recycle Bin",
            CloseButtonText = "Cancel",
            DefaultButton = ContentDialogButton.Close,
            XamlRoot = Root.XamlRoot,
            RequestedTheme = Root.ActualTheme,
        };
        App.Current.Accent.Attach(dialog);
        try
        {
            return await dialog.ShowAsync() == ContentDialogResult.Primary;
        }
        finally
        {
            App.Current.Accent.Detach(dialog);
        }
    }

    private void ShowFileNotice(InfoBarSeverity severity, string title, string message)
    {
        if (!_closed)
        {
            FileNotice.Severity = severity;
            FileNotice.Title = title;
            FileNotice.Message = message;
            FileNotice.IsOpen = true;
        }
    }

    private async void OnChangeFolder(object sender, RoutedEventArgs e)
    {
        var folder = await _main.PickBrowseFolderAsync(AppWindow.Id, _folder);
        if (!_closed && folder is not null)
        {
            ShowFolder(folder);
        }
    }

    private async void OnSearch(object sender, RoutedEventArgs e) => await SearchFolderAsync();

    private bool MultipleCopies => MultipleCopiesBox.IsChecked == true;

    private async void OnCopyModeChanged(object sender, RoutedEventArgs e)
    {
        if (!HasFolderScope)
        {
            return;
        }
        AddBooksButton.IsEnabled = !MultipleCopies;
        ResetCopyNavigation();
        await SearchFolderAsync();
    }

    private void ResetCopyNavigation()
    {
        _copyGroups = [];
        CopyGroupBox.ItemsSource = null;
        CopyNavigation.Visibility = Visibility.Collapsed;
        AddBooksButton.IsEnabled = !HasFolderScope || !MultipleCopies;
    }

    private void ApplyCopyGroups(IReadOnlyList<BrowseCopyGroup> groups, BrowseFolderIndex index)
    {
        int oldIndex = CopyGroupBox.SelectedIndex;
        string? oldKey = oldIndex >= 0 && oldIndex < _copyGroups.Count ? _copyGroups[oldIndex].Key : null;
        if (groups.Count == 0)
        {
            ResetCopyNavigation();
            ReplaceBooks([], "No likely copies match the current filters." + UnreadableFolders(index));
            return;
        }
        _copyGroups = groups;
        _updatingCopyGroups = true;
        CopyGroupBox.ItemsSource = groups.Select((group, i) => $"{i + 1}. {group.Title} ({group.Paths.Count})").ToArray();
        int match = Array.FindIndex(groups.ToArray(), group => StringComparer.OrdinalIgnoreCase.Equals(group.Key, oldKey));
        CopyGroupBox.SelectedIndex = match >= 0 ? match : Math.Clamp(oldIndex, 0, groups.Count - 1);
        _updatingCopyGroups = false;
        CopyNavigation.Visibility = Visibility.Visible;
        ShowCopyGroup(CopyGroupBox.SelectedIndex);
    }

    private void OnCopyGroupSelected(object sender, SelectionChangedEventArgs e)
    {
        if (!_updatingCopyGroups && CopyGroupBox.SelectedIndex >= 0)
        {
            ShowCopyGroup(CopyGroupBox.SelectedIndex);
        }
    }

    private void ShowCopyGroup(int selected)
    {
        var paths = _copyGroups[selected].Paths;
        PreviousCopyGroup.IsEnabled = selected > 0;
        NextCopyGroup.IsEnabled = selected + 1 < _copyGroups.Count;
        bool replaced = ReplaceBooks(paths, $"Group {selected + 1:N0} of {_copyGroups.Count:N0}", paths.Count, keepExisting: true);
        if (replaced && _cards.Count > 0)
        {
            Cards.ScrollIntoView(_cards[0], ScrollIntoViewAlignment.Leading);
        }
    }

    private void StepCopyGroup(int step)
    {
        int index = CopyGroupBox.SelectedIndex + step;
        if (index >= 0 && index < _copyGroups.Count)
        {
            CopyGroupBox.SelectedIndex = index;
        }
    }

    private void OnPreviousCopyGroup(object sender, RoutedEventArgs e) => StepCopyGroup(-1);

    private void OnNextCopyGroup(object sender, RoutedEventArgs e) => StepCopyGroup(1);

    private void OnCopyWheel(object sender, PointerRoutedEventArgs e)
    {
        int delta = e.GetCurrentPoint(CopyNavigation).Properties.MouseWheelDelta;
        if (delta != 0)
        {
            StepCopyGroup(-Math.Sign(delta));
            e.Handled = true;
        }
    }

    private async void OnFilterKeyDown(object sender, KeyRoutedEventArgs e)
    {
        if (e.Key == VirtualKey.Enter)
        {
            e.Handled = true;
            await SearchFolderAsync();
        }
    }

    private async void OnScopeChanged(object sender, RoutedEventArgs e)
    {
        if (HasFolderScope)
        {
            ReplaceBooks([], "");
            if (_watchedFolders is not null)
            {
                WatchCurrentFolders();
            }
            await ScanFolderAsync();
        }
    }

    private async void OnRefreshFolder(object sender, RoutedEventArgs e)
    {
        Resample();
        if (_watchedFolders is not null)
        {
            WatchCurrentFolders();
        }
        await ScanFolderAsync();
    }

    private string? SelectedExtension =>
        FileTypeBox.SelectedItem is string type && type != AllFileTypes ? type : null;

    private string? SelectedEdition => (CatalogBox.SelectedItem as string) switch
    {
        AllBooks or null => null,
        AllDndBooks => "",
        string edition => edition,
    };

    private void UpdateCatalogOptions(string[] editions)
    {
        _updatingCatalog = true;
        var previous = CatalogBox.SelectedItem as string;
        CatalogBox.Visibility = editions.Length == 0 ? Visibility.Collapsed : Visibility.Visible;
        string[] items = [AllBooks, AllDndBooks, .. editions];
        CatalogBox.ItemsSource = items;
        CatalogBox.SelectedIndex = editions.Length == 0 ? 0 : Math.Max(0, Array.IndexOf(items, previous));
        _updatingCatalog = false;
    }

    private async void OnCatalogChanged(object sender, SelectionChangedEventArgs e)
    {
        if (!_updatingCatalog && _folderIndex is not null)
        {
            await SearchFolderAsync();
        }
    }

    private string FolderScope => SubfoldersBox.IsChecked == true ? "Folder and subfolders" : "Selected folder only";

    private static string UnreadableFolders(BrowseFolderIndex index) => index.UnreadableFolders switch
    {
        0 => "",
        1 => " · 1 folder could not be read",
        _ => $" · {index.UnreadableFolders:N0} folders could not be read",
    };

    private void CancelFolderWork()
    {
        _folderScan?.Cancel();
        _folderSearch?.Cancel();
        _folderScan = _folderSearch = null;
        _folderIndex = null;
    }

    private async Task ScanFolderAsync(string? changedSource = null, string? destination = null)
    {
        if (!HasFolderScope)
        {
            return;
        }
        string? folder = _folder;
        var watched = _watchedFolders;
        var previous = _folderIndex;
        CancelFolderWork();
        _searchRequestedDuringScan = false;
        using var scan = new CancellationTokenSource();
        _folderScan = scan;
        bool recursive = SubfoldersBox.IsChecked == true;
        string? extension = SelectedExtension;
        var extensions = _main.ReadableExtensions();
        FileTypeBox.IsEnabled = false;
        if (changedSource is null || previous is null)
        {
            StatusText.Text = recursive ? "Scanning folder and subfolders…" : "Scanning folder…";
        }
        try
        {
            var index = await Task.Run(() =>
            {
                BrowseFolderIndex index;
                if (watched is not null)
                {
                    index = BrowseFolderIndex.ScanWatched(watched, recursive, extensions, scan.Token);
                }
                else if (changedSource is null || previous is null)
                {
                    index = BrowseFolderIndex.Scan(folder!, recursive, extensions, scan.Token);
                }
                else
                {
                    string? replacement = destination is not null && extensions.Contains(Path.GetExtension(destination))
                        && BrowseFolderIndex.InScope(folder!, destination, recursive) ? destination : null;
                    index = previous.WithFileChange(changedSource, replacement, scan.Token);
                }
                index.MatchCatalog(_core, scan.Token);
                return index;
            });
            if (_folderScan != scan)
            {
                return;
            }
            _folderIndex = index;
            UpdateCatalogOptions(index.CatalogEditions);
            string[] fileTypes = [AllFileTypes, .. index.Extensions];
            int selectedType = extension is null ? 0 : Array.IndexOf(fileTypes, extension);
            FileTypeBox.ItemsSource = fileTypes;
            FileTypeBox.SelectedIndex = Math.Max(0, selectedType);
            FileTypeBox.IsEnabled = index.Extensions.Count > 0;
            if (selectedType < 0 && (changedSource is null || MultipleCopies))
            {
                ResetCopyNavigation();
                ReplaceBooks([], $"No {extension} files found. Choose another file type{UnreadableFolders(index)}");
            }
            else if (_searchRequestedDuringScan || MultipleCopies || ((changedSource is null || watched is not null) && _hasSearchedFolder))
            {
                if (selectedType >= 0)
                {
                    await SearchFolderAsync();
                }
                else
                {
                    ShowStatus();
                }
            }
            else if (changedSource is not null)
            {
                foreach (var card in _cards)
                {
                    card.CatalogLabel = CatalogLabel(card.Path);
                }
                if (_cards.Count != 0)
                {
                    ShowStatus();
                }
            }
            else
            {
                string count = index.Count == 1 ? "1 readable book" : $"{index.Count:N0} readable books";
                StatusText.Text = $"{count} · {FolderScope}{UnreadableFolders(index)}";
            }
        }
        catch (OperationCanceledException) when (scan.IsCancellationRequested)
        {
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or FolioCoreException)
        {
            if (_folderScan == scan)
            {
                ResetCopyNavigation();
                ReplaceBooks([], "The folder could not be searched.");
                AppLog.Write($"Browse could not search {folder}: {e.Message}");
            }
        }
        finally
        {
            if (_folderScan == scan)
            {
                _folderScan = null;
            }
        }
    }

    private async Task SearchFolderAsync()
    {
        if (!HasFolderScope)
        {
            return;
        }
        _hasSearchedFolder = true;
        if (_folderIndex is not { } index)
        {
            if (_folderScan is null)
            {
                await ScanFolderAsync();
            }
            else
            {
                _searchRequestedDuringScan = true;
                StatusText.Text = "Scanning folders… Search will run when ready.";
            }
            return;
        }
        _folderSearch?.Cancel();
        using var search = new CancellationTokenSource();
        _folderSearch = search;
        var filter = new BrowseFolderFilter(SelectedExtension, WordsBox.Text, SpecificBox.Text, SelectedEdition);
        var hidden = new HashSet<string>(_hiddenPaths, StringComparer.OrdinalIgnoreCase);
        StatusText.Text = MultipleCopies ? "Finding likely copies…" : "Searching filenames…";
        try
        {
            if (MultipleCopies)
            {
                var groups = await Task.Run(() => index.FindCopyGroups(filter, search.Token, hidden));
                if (_folderSearch == search)
                {
                    ApplyCopyGroups(groups, index);
                }
                return;
            }
            var matches = await Task.Run(() => index.Find(filter, MaxBooks, search.Token, hidden));
            if (_folderSearch == search)
            {
                string description = matches.Count == 0 ? "No matching books" : FolderScope;
                ReplaceBooks(matches.Paths, description + UnreadableFolders(index), matches.Count, keepExisting: true);
            }
        }
        catch (OperationCanceledException) when (search.IsCancellationRequested)
        {
        }
        finally
        {
            if (_folderSearch == search)
            {
                _folderSearch = null;
            }
        }
    }
}
