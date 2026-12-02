using System.Runtime.InteropServices.WindowsRuntime;
using Jupiter.Folio.Interop;
using Jupiter.Folio.Interop.Messages;
using Jupiter.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Input;
using Microsoft.UI.Xaml.Media.Imaging;
using Microsoft.UI.Xaml.Shapes;
using Windows.ApplicationModel.DataTransfer;
using Windows.Foundation;
using Windows.System;

namespace Jupiter.Folio.App;

/// <summary>
/// A paged book (PDF and the other fixed-page formats) as one continuous
/// column of pages. Only the pages near the view have elements and bitmaps;
/// they are drawn by the core off the UI thread, nearest first, at the
/// display's pixel density.
/// </summary>
public sealed partial class PageView : UserControl, IReaderView
{
    private const double PointsToDips = 96.0 / 72.0;
    private const double PageMargin = 24;   // around the column of pages
    private const double Gap = 16;      // between pages
    private const double MinScale = 0.1, MaxScale = 8;
    private const long MaxPixels = 48L * 1024 * 1024;
    public static readonly double[] ZoomSteps = [0.25, 0.33, 0.5, 0.67, 0.75, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3, 4, 5, 6, 8];

    private sealed class Slot
    {
        public required Border Frame { get; init; }
        public required Image Image { get; init; }
        /// <summary>Search matches and the selection, drawn over the page.</summary>
        public required Canvas Marks { get; init; }
        public int PixelWidth;
        public bool Failed;
    }

    /// <summary>A search match: its page and its rectangles as fractions of the page.</summary>
    public sealed record Hit(int Page, IReadOnlyList<TextRect> Rects);

    private readonly FolioCore _core;
    private readonly BookInfo _book;
    private readonly ScrollViewer _scroll;
    private readonly Canvas _canvas;
    private readonly Dictionary<int, Slot> _slots = [];
    private readonly int[] _targets;    // pages the outline points to, ascending
    // Pages are laid out in rows: one page each, or two side by side. For
    // each page: its row's top and height, the first and last page of its
    // row, and where the page itself sits.
    private double[] _tops = [], _rowHeights = [], _pageTops = [], _lefts = [], _widths = [], _heights = [];
    private int[] _rowStart = [], _rowEnd = [];
    /// <summary>Each page's scale: its own in the fit modes, so a landscape spread and a portrait page both fill the view.</summary>
    private double[] _scales = [];
    private bool _twoPages, _rightToLeft;
    private double _zoom;               // 0 fit width, -1 fit page, otherwise a scale
    private Position? _restore;
    private double? _target;            // a vertical offset asked for but not yet reached
    private bool _laidOut, _rendering, _closed, _problemShown;
    private IReadOnlyList<Hit> _hits = [];
    private int _currentHit = -1;
    private int _selectionPage = -1;
    private Selection? _selection;
    private (int Page, Point From)? _anchor;      // where a drag selection started
    private Point _dragTo;
    private bool _dragged, _selecting, _selectAgain;

    public PageView(FolioCore core, BookInfo book)
    {
        _core = core;
        _book = book;
        _zoom = book.HasPosition ? book.Position.Zoom : 0;
        // Before 0.15.1, 100% was a fixed scale; it is now Actual size, which fits the window when it must.
        if (_zoom == 1)
        {
            _zoom = ActualSizeZoom;
        }
        _twoPages = book.TwoPages;
        _rightToLeft = book.RightToLeft;
        _restore = book.HasPosition ? book.Position : null;
        _targets = [.. book.Toc.Where(e => e.HasTarget && e.Index < book.Pages.Count).Select(e => (int)e.Index).Distinct().Order()];
        _canvas = new Canvas();
        _scroll = new ScrollViewer
        {
            Content = _canvas,
            HorizontalScrollBarVisibility = ScrollBarVisibility.Auto,
            HorizontalScrollMode = ScrollMode.Auto,
            VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
            ZoomMode = ZoomMode.Disabled,
            IsTabStop = true,
            UseSystemFocusVisuals = true,
        };
        AutomationProperties.SetName(_scroll, $"Pages of {book.Title}");
        Content = _scroll;
        _scroll.ViewChanged += (_, e) =>
        {
            if (_target is { } target && !e.IsIntermediate && Math.Abs(_scroll.VerticalOffset - target) <= 1)
            {
                _target = null;
            }
            Update();
        };
        // A scroll asked for before the extent has grown to fit it is dropped; ask again once it has.
        _scroll.LayoutUpdated += (_, _) =>
        {
            if (_target is { } target && _scroll.ScrollableHeight + 1 >= target && Math.Abs(_scroll.VerticalOffset - target) > 1)
            {
                _scroll.ChangeView(null, target, null, disableAnimation: true);
            }
        };
        _scroll.SizeChanged += (_, e) =>
        {
            if (e.NewSize.Width > 0 && e.NewSize.Height > 0)
            {
                Relayout();
            }
        };
        _scroll.AddHandler(PointerWheelChangedEvent, new PointerEventHandler(OnWheel), handledEventsToo: true);
        _canvas.PointerPressed += OnPointerPressed;
        _canvas.PointerMoved += OnPointerMoved;
        _canvas.PointerReleased += OnPointerReleased;
        _canvas.PointerCaptureLost += (_, _) => _anchor = null;
        _canvas.DoubleTapped += OnDoubleTapped;
        _canvas.ContextFlyout = CopyMenu();
        App.Current.Theme.Changed += OnThemeChanged;
        App.Current.Accent.Changed += DrawAllMarks;
    }

    public event Action? PlaceChanged;

    public event Action<string>? Problem;

    public int PageCount => _book.Pages.Count;

    public double ZoomSetting => _zoom;

    /// <summary>The scale of the page being read, 1 being its printed size.</summary>
    public double EffectiveScale => _scales.Length == 0 ? 1 : _scales[Math.Clamp(CurrentIndex, 0, _scales.Length - 1)];

    public Position? Position
    {
        get
        {
            if (!_laidOut)
            {
                return _restore;
            }
            int page = TopPage();
            double fraction = Math.Clamp((Offset - (_tops[page] - Gap / 2)) / _rowHeights[page], 0, 1);
            return new Position { Index = (uint)page, Fraction = fraction, Progress = (CurrentIndex + 1.0) / PageCount, Zoom = _zoom };
        }
    }

    public string Location
    {
        get
        {
            int page = CurrentIndex;
            return _laidOut && _rowEnd[page] != page
                ? $"Pages {page + 1}\u2013{_rowEnd[page] + 1} of {PageCount}"
                : $"Page {page + 1} of {PageCount}";
        }
    }

    /// <summary>Two pages side by side in rows; a book's cover, and landscape pages (spreads), stand alone.</summary>
    public bool TwoPages => _twoPages;

    /// <summary>Pages progress right to left (manga): the first page of a pair is on the right.</summary>
    public bool RightToLeft => _rightToLeft;

    public void SetPageLayout(bool twoPages, bool rightToLeft)
    {
        _twoPages = twoPages;
        _rightToLeft = rightToLeft;
        Relayout();
    }

    public int CurrentIndex => _laidOut ? PageAt(Offset + _scroll.ViewportHeight * 0.4) : (int)(_restore?.Index ?? 0);

    /// <summary>Where the view is, or is about to be.</summary>
    private double Offset => _target ?? _scroll.VerticalOffset;

    public bool CanZoomIn => EffectiveScale < MaxScale - 1e-9;

    public bool CanZoomOut => EffectiveScale > ZoomSteps[0] + 1e-9;

    // ------------------------------------------------------------------
    // Layout

    private void Relayout()
    {
        if (_closed || _scroll.ViewportWidth <= 0 || _scroll.ViewportHeight <= 0)
        {
            return;
        }
        // Keep the reader's place across a change of size or zoom.
        Position? keep = _laidOut ? Position : _restore;
        var pages = _book.Pages;
        // Fit width and fit page size every page on its own, so books that
        // mix sizes (a comic's landscape spreads among portrait pages) show
        // each page at the width, or whole, in the view. A set zoom is the same for all.
        double width = Math.Max(1, _scroll.ViewportWidth - 2 * PageMargin);
        double height = Math.Max(1, _scroll.ViewportHeight - 2 * Gap);

        int count = pages.Count;
        _tops = new double[count];
        _rowHeights = new double[count];
        _pageTops = new double[count];
        _lefts = new double[count];
        _widths = new double[count];
        _heights = new double[count];
        _scales = new double[count];
        _rowStart = new int[count];
        _rowEnd = new int[count];
        double W(int i) => Math.Max(1e-3, pages[i].Width * PointsToDips);
        double H(int i) => Math.Max(1e-3, pages[i].Height * PointsToDips);
        bool Landscape(int i) => pages[i].Width > pages[i].Height;

        // Rows: with two pages, the cover stands alone, then portrait pages
        // pair up; a landscape page (a spread already) has a row of its own.
        var rows = new List<(int First, int Last)>();
        for (int i = 0; i < count;)
        {
            bool pair = _twoPages && i > 0 && i + 1 < count && !Landscape(i) && !Landscape(i + 1);
            rows.Add((i, pair ? i + 1 : i));
            i += pair ? 2 : 1;
        }
        var rowWidths = new double[rows.Count];
        // Actual size shows one row per screen: each row has a slot the height
        // of the view, centred in it, and the view moves a slot at a time.
        bool snapped = Snapped;
        double y = snapped ? 0 : PageMargin, maxWidth = 0;
        for (int r = 0; r < rows.Count; r++)
        {
            var (a, b) = rows[r];
            if (a == b)
            {
                // A lone portrait page among pairs takes half the width, like its neighbours.
                double available = _twoPages && !Landscape(a) ? width / 2 : width;
                double whole = Math.Min(available / W(a), height / H(a));
                _scales[a] = _zoom switch { 0 => available / W(a), ActualSizeZoom => Math.Min(1, whole), < 0 => whole, _ => _zoom };
            }
            else
            {
                // A pair shares one height and, fitted, the width (and, fitting the page, the height).
                double shared = width / (W(a) / H(a) + W(b) / H(b));
                if (_zoom < 0)
                {
                    shared = Math.Min(shared, height);
                }
                _scales[a] = _zoom <= 0 ? shared / H(a) : _zoom;
                _scales[b] = _zoom <= 0 ? shared / H(b) : _zoom;
                // Actual size: both at 100% when the pair fits whole, otherwise the pair fitted.
                if (_zoom == ActualSizeZoom && _scales[a] >= 1 && _scales[b] >= 1)
                {
                    _scales[a] = _scales[b] = 1;
                }
            }
            double rowHeight = 0;
            for (int i = a; i <= b; i++)
            {
                _scales[i] = Math.Clamp(_scales[i], MinScale, MaxScale);
                _widths[i] = Math.Max(1, Math.Round(W(i) * _scales[i]));
                _heights[i] = Math.Max(1, Math.Round(H(i) * _scales[i]));
                rowHeight = Math.Max(rowHeight, _heights[i]);
                rowWidths[r] += _widths[i];
            }
            // A row's region runs from _tops - Gap / 2 for _rowHeights + Gap.
            double slot = snapped ? Math.Max(_scroll.ViewportHeight, rowHeight + Gap) : rowHeight + Gap;
            double rowTop = snapped ? y + Math.Round((slot - rowHeight) / 2) : y;
            for (int i = a; i <= b; i++)
            {
                _tops[i] = snapped ? y + Gap / 2 : y;
                _rowHeights[i] = snapped ? slot - Gap : rowHeight;
                _pageTops[i] = rowTop + Math.Round((rowHeight - _heights[i]) / 2);
                _rowStart[i] = a;
                _rowEnd[i] = b;
            }
            y += slot;
            maxWidth = Math.Max(maxWidth, rowWidths[r]);
        }
        _canvas.Width = Math.Max(_scroll.ViewportWidth, maxWidth + 2 * PageMargin);
        _canvas.Height = snapped ? y : y - Gap + PageMargin;
        // Snapped, the view moves only a whole row at a time, never by free scrolling.
        _scroll.VerticalScrollMode = snapped ? ScrollMode.Disabled : ScrollMode.Auto;
        _scroll.VerticalScrollBarVisibility = snapped ? ScrollBarVisibility.Hidden : ScrollBarVisibility.Auto;
        // A fitted row is never wider than the view, though rounding can make it a pixel over.
        _scroll.HorizontalScrollMode = snapped ? ScrollMode.Disabled : ScrollMode.Auto;
        _scroll.HorizontalScrollBarVisibility = snapped ? ScrollBarVisibility.Hidden : ScrollBarVisibility.Auto;
        // Each row centred; in a pair the first page is on the left, or on the right when pages progress right to left.
        for (int r = 0; r < rows.Count; r++)
        {
            var (a, b) = rows[r];
            double left = Math.Round((_canvas.Width - rowWidths[r]) / 2);
            var (first, second) = _rightToLeft ? (b, a) : (a, b);
            _lefts[first] = left;
            _lefts[second] = left + (first == second ? 0 : _widths[first]);
        }
        foreach (var (index, slot) in _slots)
        {
            Place(index, slot);
        }
        _laidOut = true;
        _scroll.UpdateLayout();
        double? vertical = null;
        if (keep is { } place)
        {
            int page = (int)Math.Min(place.Index, (uint)(count - 1));
            page = _rowStart[page];
            double into = snapped ? 0 : place.Fraction * _rowHeights[page];
            vertical = Math.Clamp(_tops[page] - Gap / 2 + into, 0, Math.Max(0, _canvas.Height - _scroll.ViewportHeight));
            _target = vertical;
        }
        // One call for both axes: a second call before the first applies would undo it.
        double horizontal = Math.Max(0, (_canvas.Width - _scroll.ViewportWidth) / 2);
        _scroll.ChangeView(horizontal, vertical, null, disableAnimation: true);
        _restore = null;
        Update();
    }

    private void Place(int index, Slot slot)
    {
        slot.Frame.Width = _widths[index];
        slot.Frame.Height = _heights[index];
        Canvas.SetLeft(slot.Frame, _lefts[index]);
        Canvas.SetTop(slot.Frame, _pageTops[index]);
        DrawMarks(index, slot);
    }

    /// <summary>The first page of the last row whose top is at or above <paramref name="y"/>.</summary>
    private int PageAt(double y) => _rowStart[LastPageAbove(y)];

    private int LastPageAbove(double y)
    {
        int lo = 0, hi = _tops.Length - 1;
        while (lo < hi)
        {
            int mid = (lo + hi + 1) / 2;
            if (_tops[mid] - Gap / 2 <= y)
            {
                lo = mid;
            }
            else
            {
                hi = mid - 1;
            }
        }
        return lo;
    }

    private int TopPage() => PageAt(Offset + 1);

    private void ScrollTo(double y)
    {
        _target = Math.Clamp(y, 0, Math.Max(0, _canvas.Height - _scroll.ViewportHeight));
        _scroll.ChangeView(null, _target, null, disableAnimation: true);
    }

    // ------------------------------------------------------------------
    // Visible pages and rendering

    private void Update()
    {
        if (!_laidOut || _closed)
        {
            return;
        }
        double top = Offset, bottom = top + _scroll.ViewportHeight;
        int first = PageAt(top), last = LastPageAbove(bottom);
        int keepFirst = Math.Max(0, first - 2), keepLast = Math.Min(PageCount - 1, last + 2);
        foreach (int index in _slots.Keys.Where(i => i < keepFirst || i > keepLast).ToList())
        {
            _canvas.Children.Remove(_slots[index].Frame);
            _slots.Remove(index);
        }
        for (int i = Math.Max(0, first - 1); i <= Math.Min(PageCount - 1, last + 1); i++)
        {
            if (!_slots.ContainsKey(i))
            {
                var image = new Image { Stretch = Stretch.Fill };
                var marks = new Canvas { IsHitTestVisible = false };
                var frame = new Border
                {
                    Child = new Grid { Children = { image, marks } },
                    Background = JupiterTheme.Brush("JupiterSurfaceBrush", App.Current.Theme.Resolved),
                    BorderBrush = JupiterTheme.Brush("JupiterSeparatorBrush", App.Current.Theme.Resolved),
                    BorderThickness = new Thickness(1),
                };
                AutomationProperties.SetName(frame, $"Page {i + 1}");
                var slot = new Slot { Frame = frame, Image = image, Marks = marks };
                _slots[i] = slot;
                _canvas.Children.Add(frame);
                Place(i, slot);
            }
        }
        _ = PumpRendersAsync();
        PlaceChanged?.Invoke();
    }

    private (int Page, int Width, int Height)? NextRender()
    {
        double scale = XamlRoot?.RasterizationScale ?? 1;
        int center = CurrentIndex;
        foreach (var (index, slot) in _slots.OrderBy(s => Math.Abs(s.Key - center)))
        {
            double w = _widths[index] * scale, h = _heights[index] * scale;
            double shrink = Math.Min(1, Math.Sqrt(MaxPixels / (w * h)));
            int width = Math.Max(1, (int)Math.Round(w * shrink)), height = Math.Max(1, (int)Math.Round(h * shrink));
            if (!slot.Failed && slot.PixelWidth != width)
            {
                return (index, width, height);
            }
        }
        return null;
    }

    private async Task PumpRendersAsync()
    {
        if (_rendering)
        {
            return;
        }
        _rendering = true;
        try
        {
            while (!_closed && NextRender() is { } job)
            {
                RenderedPage? rendered = null;
                string? failure = null;
                try
                {
                    rendered = await Task.Run(() => _core.RenderPage(_book.BookId, (uint)job.Page, (uint)job.Width, (uint)job.Height));
                }
                catch (FolioCoreException e)
                {
                    failure = e.Message;
                }
                if (_closed)
                {
                    return;
                }
                if (!_slots.TryGetValue(job.Page, out var slot))
                {
                    continue;
                }
                if (rendered is null)
                {
                    slot.Failed = true;
                    AppLog.Write($"Page {job.Page + 1} of {_book.Path} could not be drawn: {failure}");
                    if (!_problemShown)
                    {
                        _problemShown = true;
                        Problem?.Invoke($"Page {job.Page + 1} could not be drawn. {failure}");
                    }
                    continue;
                }
                var bitmap = new WriteableBitmap(rendered.Width, rendered.Height);
                using (var stream = bitmap.PixelBuffer.AsStream())
                {
                    stream.Write(rendered.Pixels);
                }
                bitmap.Invalidate();
                slot.Image.Source = bitmap;
                // The size asked for, which the next pass compares against.
                slot.PixelWidth = job.Width;
            }
        }
        finally
        {
            _rendering = false;
        }
    }

    private void OnThemeChanged()
    {
        foreach (var slot in _slots.Values)
        {
            slot.Frame.Background = JupiterTheme.Brush("JupiterSurfaceBrush", App.Current.Theme.Resolved);
            slot.Frame.BorderBrush = JupiterTheme.Brush("JupiterSeparatorBrush", App.Current.Theme.Resolved);
        }
    }

    // ------------------------------------------------------------------
    // Search matches and the selection

    /// <summary>Raised when the selection changes; the main window enables Copy from it.</summary>
    public event Action? SelectionChanged;

    public bool HasSelection => _selection is { Text.Length: > 0 };

    /// <summary>Shows search matches on their pages; <paramref name="current"/> is drawn stronger.</summary>
    public void SetHits(IReadOnlyList<Hit> hits, int current)
    {
        _hits = hits;
        _currentHit = current;
        DrawAllMarks();
    }

    /// <summary>Scrolls a match into view, a third of the way down the window.</summary>
    public void ShowHit(int index)
    {
        if (!_laidOut || index < 0 || index >= _hits.Count)
        {
            return;
        }
        _currentHit = index;
        var hit = _hits[index];
        if (hit.Page >= PageCount)
        {
            return;
        }
        if (Snapped)
        {
            GoToPage(hit.Page);
            DrawAllMarks();
            return;
        }
        double top = hit.Rects.Count > 0 ? hit.Rects.Min(r => r.Top) : 0;
        double left = hit.Rects.Count > 0 ? hit.Rects.Min(r => r.Left) : 0;
        double y = _pageTops[hit.Page] + top * _heights[hit.Page] - _scroll.ViewportHeight / 3;
        double x = _lefts[hit.Page] + left * _widths[hit.Page] - _scroll.ViewportWidth / 3;
        _target = Math.Clamp(y, 0, Math.Max(0, _canvas.Height - _scroll.ViewportHeight));
        _scroll.ChangeView(_canvas.Width > _scroll.ViewportWidth ? Math.Max(0, x) : null, _target, null, disableAnimation: true);
        DrawAllMarks();
    }

    private void DrawAllMarks()
    {
        foreach (var (index, slot) in _slots)
        {
            DrawMarks(index, slot);
        }
    }

    private void DrawMarks(int index, Slot slot)
    {
        slot.Marks.Children.Clear();
        // The page inside its 1-pixel outline.
        double width = Math.Max(1, _widths[index] - 2), height = Math.Max(1, _heights[index] - 2);
        var accent = App.Current.Accent.Current;
        for (int i = 0; i < _hits.Count; i++)
        {
            if (_hits[i].Page == index)
            {
                AddRects(slot.Marks, _hits[i].Rects, width, height, accent, i == _currentHit ? 0.45 : 0.25, outline: i == _currentHit);
            }
        }
        if (_selectionPage == index && _selection is { } selection)
        {
            AddRects(slot.Marks, selection.Rects, width, height, accent, 0.35);
        }
    }

    private static void AddRects(Canvas canvas, IEnumerable<TextRect> rects, double width, double height, Windows.UI.Color accent, double opacity, bool outline = false)
    {
        foreach (var r in rects)
        {
            // The accent marks matches and selection (standard 3.3), translucent so the text shows through.
            var mark = new Rectangle
            {
                Width = Math.Max(1, (r.Right - r.Left) * width),
                Height = Math.Max(1, (r.Bottom - r.Top) * height),
                Fill = new SolidColorBrush(accent) { Opacity = opacity },
                // The current match also has a solid outline, so it stands out among the others.
                Stroke = outline ? new SolidColorBrush(accent) : null,
                StrokeThickness = outline ? 2 : 0,
            };
            Canvas.SetLeft(mark, r.Left * width);
            Canvas.SetTop(mark, r.Top * height);
            canvas.Children.Add(mark);
        }
    }

    /// <summary>The page under a point on the canvas, and the point as fractions of that page.</summary>
    private (int Page, Point Fraction)? PagePointAt(Point point, int? onlyPage = null)
    {
        if (!_laidOut)
        {
            return null;
        }
        int page = onlyPage ?? PageAt(point.Y);
        if (onlyPage is null)
        {
            // Of the row's pages, the one under the point.
            for (int i = _rowStart[page]; i <= _rowEnd[page]; i++)
            {
                if (point.X >= _lefts[i] && point.X <= _lefts[i] + _widths[i])
                {
                    page = i;
                }
            }
        }
        double left = _lefts[page] + 1, top = _pageTops[page] + 1;
        double width = Math.Max(1, _widths[page] - 2), height = Math.Max(1, _heights[page] - 2);
        double fx = (point.X - left) / width, fy = (point.Y - top) / height;
        if (onlyPage is null && (fx < 0 || fx > 1 || fy < 0 || fy > 1))
        {
            return null;
        }
        return (page, new Point(Math.Clamp(fx, 0, 1), Math.Clamp(fy, 0, 1)));
    }

    private void OnPointerPressed(object sender, PointerRoutedEventArgs e)
    {
        var point = e.GetCurrentPoint(_canvas);
        if (e.Pointer.PointerDeviceType == PointerDeviceType.Touch || !point.Properties.IsLeftButtonPressed)
        {
            return;
        }
        if (PagePointAt(point.Position) is { } at)
        {
            _anchor = (at.Page, at.Fraction);
            _dragTo = at.Fraction;
            _dragged = false;
            _canvas.CapturePointer(e.Pointer);
            _scroll.Focus(FocusState.Pointer);
        }
    }

    private void OnPointerMoved(object sender, PointerRoutedEventArgs e)
    {
        var position = e.GetCurrentPoint(_canvas).Position;
        if (_anchor is not { } anchor)
        {
            // An I-beam over pages, where text can be selected.
            ProtectedCursor = InputSystemCursor.Create(PagePointAt(position) is null ? InputSystemCursorShape.Arrow : InputSystemCursorShape.IBeam);
            return;
        }
        // A selection stays on the page it started on.
        if (PagePointAt(position, anchor.Page) is not { } at)
        {
            return;
        }
        if (!_dragged && Math.Abs(at.Fraction.X - anchor.From.X) * _widths[anchor.Page] < 3
            && Math.Abs(at.Fraction.Y - anchor.From.Y) * _heights[anchor.Page] < 3)
        {
            return;
        }
        _dragged = true;
        _dragTo = at.Fraction;
        _ = SelectAsync(anchor.Page, anchor.From, _dragTo, byWord: false);
    }

    private void OnPointerReleased(object sender, PointerRoutedEventArgs e)
    {
        if (_anchor is null)
        {
            return;
        }
        _canvas.ReleasePointerCapture(e.Pointer);
        if (!_dragged)
        {
            ClearSelection();
        }
        _anchor = null;
    }

    private void OnDoubleTapped(object sender, DoubleTappedRoutedEventArgs e)
    {
        if (PagePointAt(e.GetPosition(_canvas)) is { } at)
        {
            _ = SelectAsync(at.Page, at.Fraction, at.Fraction, byWord: true);
        }
    }

    /// <summary>Asks the core for the text between two points; while one request runs, only the latest drag position follows it.</summary>
    private async Task SelectAsync(int page, Point from, Point to, bool byWord)
    {
        if (_selecting)
        {
            _selectAgain = true;
            return;
        }
        _selecting = true;
        try
        {
            do
            {
                _selectAgain = false;
                var (f, t) = (from, _dragged && !byWord ? _dragTo : to);
                Selection selection;
                try
                {
                    selection = await Task.Run(() => _core.SelectText(_book.BookId, (uint)page, (float)f.X, (float)f.Y, (float)t.X, (float)t.Y, byWord));
                }
                catch (FolioCoreException ex)
                {
                    AppLog.Write($"Text could not be selected on page {page + 1} of {_book.Path}: {ex.Message}");
                    return;
                }
                if (_closed)
                {
                    return;
                }
                int previous = _selectionPage;
                _selectionPage = page;
                _selection = selection;
                Redraw(previous);
                Redraw(page);
                SelectionChanged?.Invoke();
            }
            while (_selectAgain);
        }
        finally
        {
            _selecting = false;
        }
    }

    private void Redraw(int page)
    {
        if (_slots.TryGetValue(page, out var slot))
        {
            DrawMarks(page, slot);
        }
    }

    public void ClearSelection()
    {
        if (_selection is null)
        {
            return;
        }
        int page = _selectionPage;
        _selection = null;
        _selectionPage = -1;
        Redraw(page);
        SelectionChanged?.Invoke();
    }

    /// <summary>Puts the selected text on the clipboard. False when nothing is selected.</summary>
    public bool CopySelection()
    {
        if (_selection is not { Text.Length: > 0 } selection)
        {
            return false;
        }
        var package = new DataPackage();
        package.SetText(selection.Text);
        Clipboard.SetContent(package);
        return true;
    }

    private MenuFlyout CopyMenu()
    {
        var copy = new MenuFlyoutItem { Text = "Copy", KeyboardAcceleratorTextOverride = "Ctrl+C" };
        copy.Click += (_, _) => CopySelection();
        var menu = new MenuFlyout { Items = { copy } };
        menu.Opening += (_, _) => copy.IsEnabled = HasSelection;
        return menu;
    }

    // ------------------------------------------------------------------
    // Commands

    public void Navigate(Navigation navigation)
    {
        if (!_laidOut)
        {
            return;
        }
        double offset = Offset, screen = _scroll.ViewportHeight;
        int top = TopPage();
        if (Snapped)
        {
            switch (navigation)
            {
                case Navigation.NextPage or Navigation.ScreenDown or Navigation.LineDown:
                    StepRow(1);
                    return;
                case Navigation.PreviousPage or Navigation.ScreenUp or Navigation.LineUp:
                    StepRow(-1);
                    return;
            }
        }
        switch (navigation)
        {
            case Navigation.NextPage:
                GoToPage(Math.Min(PageCount - 1, _rowEnd[top] + 1));
                break;
            case Navigation.PreviousPage:
                GoToPage(offset > _tops[top] - Gap / 2 + 2 ? top : _rowStart[Math.Max(0, top - 1)]);
                break;
            case Navigation.NextChapter:
                if (_targets.FirstOrDefault(p => p > CurrentIndex, -1) is int next and >= 0)
                {
                    GoToPage(next);
                }
                break;
            case Navigation.PreviousChapter:
                GoToPage(_targets.LastOrDefault(p => p < top, 0));
                break;
            case Navigation.Start:
                ScrollTo(0);
                break;
            case Navigation.End:
                ScrollTo(_canvas.Height);
                break;
            case Navigation.LineDown:
                ScrollTo(offset + 48);
                break;
            case Navigation.LineUp:
                ScrollTo(offset - 48);
                break;
            case Navigation.ScreenDown:
                ScrollTo(offset + screen * 0.9);
                break;
            case Navigation.ScreenUp:
                ScrollTo(offset - screen * 0.9);
                break;
        }
    }

    public bool HasChapters => _targets.Length > 0;

    /// <summary>Actual size: one row per screen, moved a whole row at a time.</summary>
    private bool Snapped => _zoom == ActualSizeZoom;

    /// <summary>Snapped: shows the next (1) or previous (-1) row whole.</summary>
    private void StepRow(int direction)
    {
        int top = PageAt(Offset + _scroll.ViewportHeight / 2);
        int page = direction > 0 ? _rowEnd[top] + 1 : top - 1;
        if (page >= 0 && page < PageCount)
        {
            GoToPage(_rowStart[page]);
        }
    }

    public void GoToPage(int page)
    {
        if (_laidOut && page >= 0 && page < PageCount)
        {
            ScrollTo(_tops[_rowStart[page]] - Gap / 2);
        }
    }

    public void GoTo(TocEntry entry)
    {
        if (entry.HasTarget)
        {
            GoToPage((int)entry.Index);
        }
    }

    public void Zoom(int direction)
    {
        double next = direction > 0
            ? ZoomSteps.FirstOrDefault(z => z > EffectiveScale + 1e-3, MaxScale)
            : ZoomSteps.LastOrDefault(z => z < EffectiveScale - 1e-3, ZoomSteps[0]);
        // The 100% step is Actual size.
        SetZoom(next == 1 ? ActualSizeZoom : next);
    }

    public void ResetZoom() => SetZoom(ActualSizeZoom);

    /// <summary>
    /// Actual size: pages at 100%, or smaller when they would not fit the
    /// view whole, so a window shows what full screen shows, only smaller.
    /// </summary>
    public const double ActualSizeZoom = -2;

    /// <summary>0 fits the width, -1 fits the page, <see cref="ActualSizeZoom"/>, otherwise a scale.</summary>
    public void SetZoom(double zoom)
    {
        _zoom = zoom;
        Relayout();
    }

    private int _wheel;
    private long _lastStep;

    private void OnWheel(object sender, PointerRoutedEventArgs e)
    {
        var properties = e.GetCurrentPoint(_scroll).Properties;
        int delta = properties.MouseWheelDelta;
        if (e.KeyModifiers.HasFlag(VirtualKeyModifiers.Control))
        {
            if (delta != 0)
            {
                Zoom(Math.Sign(delta));
                e.Handled = true;
            }
            return;
        }
        if (!Snapped || delta == 0)
        {
            return;
        }
        // Snapped: a wheel notch (120) down or right is the next row, up or
        // left the previous one; right and left follow the reading direction.
        // A touchpad's small steps add up to a notch, and a row is not
        // stepped twice within 120 ms, so one flick moves one row.
        int forward = properties.IsHorizontalMouseWheel ? (_rightToLeft ? -delta : delta) : -delta;
        _wheel += forward;
        e.Handled = true;
        if (Math.Abs(_wheel) < 120)
        {
            return;
        }
        int direction = Math.Sign(_wheel);
        _wheel = 0;
        long now = Environment.TickCount64;
        if (now - _lastStep < 120)
        {
            return;
        }
        _lastStep = now;
        StepRow(direction);
    }

    public void FocusReader() => _scroll.Focus(FocusState.Programmatic);

    public void Close()
    {
        _closed = true;
        App.Current.Theme.Changed -= OnThemeChanged;
        App.Current.Accent.Changed -= DrawAllMarks;
        _slots.Clear();
        _canvas.Children.Clear();
    }
}
