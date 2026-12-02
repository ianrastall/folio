using System.Collections.ObjectModel;
using System.ComponentModel;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;
using System.Runtime.InteropServices.WindowsRuntime;
using Jupiter.Folio.Interop;
using Jupiter.Folio.Interop.Messages;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Microsoft.Windows.Storage.Pickers;
using Windows.Graphics;

namespace Jupiter.Folio.App;

/// <summary>One book in Browse: its sample page or text, and what it is.</summary>
public sealed partial class BrowseCard(string path) : INotifyPropertyChanged
{
    public string Path { get; } = path;

    public string Name { get; } = System.IO.Path.GetFileName(path);

    public event PropertyChangedEventHandler? PropertyChanged;

    private ImageSource? _picture;
    private string _excerpt = "", _problem = "", _detail = "", _shown = "";
    private bool _loading = true;

    public ImageSource? Picture { get => _picture; set => Set(ref _picture, value); }

    private double _pictureWidth, _pictureHeight;

    /// <summary>The page's size on screen, in view pixels: its size at the chosen zoom.</summary>
    public double PictureWidth { get => _pictureWidth; set => Set(ref _pictureWidth, value); }

    public double PictureHeight { get => _pictureHeight; set => Set(ref _pictureHeight, value); }

    /// <summary>Books laid out from text have no pages to draw: a sample of their text instead.</summary>
    public string Excerpt { get => _excerpt; set => Set(ref _excerpt, value); }

    public string Problem { get => _problem; set => Set(ref _problem, value); }

    /// <summary>"PDF · 473 pages · 12.4 MB".</summary>
    public string Detail { get => _detail; set => Set(ref _detail, value); }

    /// <summary>"Page 10 of 473", or the book's title and authors.</summary>
    public string Shown { get => _shown; set => Set(ref _shown, value); }

    public bool Loading { get => _loading; set => Set(ref _loading, value); }

    private void Set<T>(ref T field, T value, [CallerMemberName] string name = "")
    {
        if (!EqualityComparer<T>.Default.Equals(field, value))
        {
            field = value;
            PropertyChanged?.Invoke(this, new PropertyChangedEventArgs(name));
        }
    }
}

/// <summary>
/// Browse - Folio: one page from each of several books side by side, to
/// help choose between candidates (several scans or editions of one title,
/// or one title in several formats). Page 3, page 10 or a random page of
/// each; books laid out from text show a sample of their text. Books are
/// opened only to look at, so the recent list and saved places are not
/// touched. Clicking a book opens it in a tab of the main window.
/// </summary>
public sealed partial class BrowseWindow : Window
{
    /// <summary>The most books one Browse shows.</summary>
    public const int MaxBooks = 300;

    /// <summary>View pixels per point at 100%, as in the reader.</summary>
    private const double PointsToDips = 96.0 / 72.0;

    /// <summary>The most pixels a sample page is drawn with; larger pages are drawn smaller.</summary>
    private const double MaxPixels = 48.0 * 1024 * 1024;

    private readonly MainWindow _main;
    private readonly FolioCore _core;
    private readonly ObservableCollection<BrowseCard> _cards = [];
    private string _description = "";
    private int _generation;
    private bool _closed, _loading = true;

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
            App.Current.Accent.Detach(Root);
            App.Current.Theme.Detach(this);
        };
        Cards.ItemsSource = _cards;
        string sample = App.Current.Settings.BrowseSample;
        SampleBox.SelectedIndex = Math.Max(0, SampleBox.Items.OfType<ComboBoxItem>().ToList().FindIndex(i => (string)i.Tag == sample));
        RerollButton.Visibility = sample == "random" ? Visibility.Visible : Visibility.Collapsed;
        string zoom = App.Current.Settings.BrowseZoom;
        ZoomBox.SelectedIndex = Math.Max(0, ZoomBox.Items.OfType<ComboBoxItem>().ToList().FindIndex(i => (string)i.Tag == zoom));
        _loading = false;

        // Room for two or three cards side by side: 1600 × 1000, minimum 720 × 480, centred on the main window's display.
        bool sized = false;
        Root.Loaded += (_, _) =>
        {
            if (sized)
            {
                return;
            }
            sized = true;
            double scale = Root.XamlRoot.RasterizationScale;
            var area = DisplayArea.GetFromWindowId(_main.AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
            int width = Math.Min((int)(1600 * scale), area.Width);
            int height = Math.Min((int)(1000 * scale), area.Height);
            AppWindow.MoveAndResize(new RectInt32(area.X + (area.Width - width) / 2, area.Y + (area.Height - height) / 2, width, height));
            if (AppWindow.Presenter is OverlappedPresenter presenter)
            {
                presenter.PreferredMinimumWidth = (int)(720 * scale);
                presenter.PreferredMinimumHeight = (int)(480 * scale);
            }
            _ = LoadAsync();
        };
    }

    /// <summary>Shows these books in place of any shown before, in natural order ("2" before "10").</summary>
    public void Show(IEnumerable<string> paths, string description)
    {
        _description = description;
        _cards.Clear();
        AddBooks(paths);
    }

    private void AddBooks(IEnumerable<string> paths)
    {
        var known = new HashSet<string>(_cards.Select(c => c.Path), StringComparer.OrdinalIgnoreCase);
        var added = paths.Where(known.Add).ToList();
        added.Sort(StrCmpLogicalW);
        foreach (string path in added.Take(Math.Max(0, MaxBooks - _cards.Count)))
        {
            _cards.Add(new BrowseCard(path));
        }
        if (Root.XamlRoot is not null)
        {
            _ = LoadAsync();
        }
    }

    private string SampleSetting => (SampleBox.SelectedItem as ComboBoxItem)?.Tag as string ?? "10";

    private double ZoomSetting =>
        double.TryParse((ZoomBox.SelectedItem as ComboBoxItem)?.Tag as string, System.Globalization.CultureInfo.InvariantCulture, out double zoom) ? zoom : 1;

    private void ShowStatus(int done)
    {
        string what = SampleSetting switch { "3" => "page 3 of each", "random" => "a random page of each", _ => "page 10 of each" };
        what += $" at {ZoomSetting * 100:0}%";
        string count = _cards.Count == 1 ? "1 book" : $"{_cards.Count} books";
        string progress = done < _cards.Count ? $" · Loading {done + 1} of {_cards.Count}…" : "";
        string limit = _cards.Count >= MaxBooks ? $" (the first {MaxBooks})" : "";
        StatusText.Text = $"{count}{limit} · {_description} · {what}{progress}";
    }

    /// <summary>Draws each card's sample, one book at a time; a newer load stops an older one.</summary>
    private async Task LoadAsync()
    {
        int generation = ++_generation;
        string setting = SampleSetting;
        double zoom = ZoomSetting;
        double scale = Root.XamlRoot?.RasterizationScale ?? 1;
        var cards = _cards.ToList();
        foreach (var card in cards)
        {
            card.Loading = true;
            card.Picture = null;
            card.Excerpt = card.Problem = "";
        }
        for (int i = 0; i < cards.Count; i++)
        {
            if (_closed || generation != _generation)
            {
                return;
            }
            ShowStatus(i);
            var card = cards[i];
            try
            {
                var sample = await Task.Run(() => Sample(card.Path, setting, zoom, scale));
                if (_closed || generation != _generation)
                {
                    return;
                }
                card.Detail = sample.Detail;
                card.Shown = sample.Shown;
                if (sample.Pixels is { } pixels)
                {
                    var bitmap = new WriteableBitmap(sample.Width, sample.Height);
                    using (var stream = bitmap.PixelBuffer.AsStream())
                    {
                        stream.Write(pixels);
                    }
                    bitmap.Invalidate();
                    card.PictureWidth = sample.Width / scale;
                    card.PictureHeight = sample.Height / scale;
                    card.Picture = bitmap;
                }
                card.Excerpt = sample.Text ?? "";
                if (sample.Pixels is null && string.IsNullOrWhiteSpace(sample.Text))
                {
                    card.Problem = "This book has no text to show.";
                }
            }
            catch (FolioCoreException e)
            {
                card.Problem = e.Message;
                card.Detail = FileDetail(card.Path, null);
                AppLog.Write($"Browse could not show {card.Path}: {e.Message}");
            }
            card.Loading = false;
        }
        if (!_closed && generation == _generation)
        {
            ShowStatus(cards.Count);
        }
    }

    private sealed record SampleResult(string Detail, string Shown, byte[]? Pixels, int Width, int Height, string? Text);

    /// <summary>On a worker thread: opens the book only to look at, takes its sample and closes it.</summary>
    private SampleResult Sample(string path, string setting, double zoom, double scale)
    {
        var book = _core.PreviewBook(path);
        try
        {
            string named = string.Join(" · ", new[] { book.Title, book.Authors }.Where(s => s.Length > 0));
            if (book.Layout == BookLayout.Paged)
            {
                int count = book.Pages.Count;
                int page = setting switch
                {
                    "3" => Math.Min(2, count - 1),
                    "random" => Random.Shared.Next(count),
                    _ => Math.Min(9, count - 1),
                };
                var size = book.Pages[page];
                // The page at the chosen zoom and the display's pixel density, so it looks as it does in the reader at that size.
                double pixels = PointsToDips * zoom * scale;
                double area = size.Width * pixels * size.Height * pixels;
                if (area > MaxPixels)
                {
                    pixels *= Math.Sqrt(MaxPixels / area);
                }
                uint width = (uint)Math.Max(1, Math.Round(size.Width * pixels)), height = (uint)Math.Max(1, Math.Round(size.Height * pixels));
                var rendered = _core.RenderPage(book.BookId, (uint)page, width, height);
                string shown = $"Page {page + 1} of {count} at {zoom * 100:0}%" + (named.Length > 0 ? $" · {named}" : "");
                return new SampleResult(FileDetail(path, book), shown, rendered.Pixels, rendered.Width, rendered.Height, null);
            }
            int sections = book.Spine.Count;
            uint from = setting switch
            {
                "3" => (uint)Math.Min(2, Math.Max(0, sections - 1)),
                "random" => (uint)Random.Shared.Next(Math.Max(1, sections)),
                _ => (uint)Math.Min(9, Math.Max(0, sections - 1)),
            };
            var sample = _core.SampleText(book.BookId, from);
            string where = $"Section {sample.Index + 1} of {sections}" + (named.Length > 0 ? $" · {named}" : "");
            return new SampleResult(FileDetail(path, book), where, null, 0, 0, sample.Text);
        }
        finally
        {
            try
            {
                _core.CloseBook(book.BookId);
            }
            catch (FolioCoreException)
            {
            }
        }
    }

    /// <summary>"PDF · 473 pages · 12.4 MB".</summary>
    private static string FileDetail(string path, BookInfo? book)
    {
        var parts = new List<string>();
        if (book is not null)
        {
            parts.Add(book.FormatName);
            parts.Add(book.Layout == BookLayout.Paged
                ? (book.Pages.Count == 1 ? "1 page" : $"{book.Pages.Count} pages")
                : (book.Spine.Count == 1 ? "1 section" : $"{book.Spine.Count} sections"));
        }
        try
        {
            double bytes = new FileInfo(path).Length;
            parts.Add(bytes >= 1024 * 1024 ? $"{bytes / (1024 * 1024):0.0} MB" : $"{Math.Max(1, bytes / 1024):0} KB");
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
        }
        return string.Join(" · ", parts);
    }

    private void OnSampleChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_loading)
        {
            return;
        }
        App.Current.Settings.BrowseSample = SampleSetting;
        App.Current.Settings.Save();
        RerollButton.Visibility = SampleSetting == "random" ? Visibility.Visible : Visibility.Collapsed;
        _ = LoadAsync();
    }

    private void OnReroll(object sender, RoutedEventArgs e) => _ = LoadAsync();

    private void OnZoomChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_loading)
        {
            return;
        }
        App.Current.Settings.BrowseZoom = (ZoomBox.SelectedItem as ComboBoxItem)?.Tag as string ?? "1";
        App.Current.Settings.Save();
        _ = LoadAsync();
    }

    private async void OnAdd(object sender, RoutedEventArgs e)
    {
        var paths = await _main.PickBooksAsync(AppWindow.Id);
        if (!_closed && paths.Count > 0)
        {
            AddBooks(paths);
        }
    }

    private void OnCardClick(object sender, ItemClickEventArgs e)
    {
        if (e.ClickedItem is BrowseCard card)
        {
            _main.OpenFromBrowse(card.Path);
        }
    }

    [LibraryImport("shlwapi.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial int StrCmpLogicalW(string a, string b);
}
