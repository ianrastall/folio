using System.Runtime.InteropServices.WindowsRuntime;
using Jupiter.Folio.Interop;
using Jupiter.Folio.Interop.Messages;
using Jupiter.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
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
        public int PixelWidth;
        public bool Failed;
    }

    private readonly FolioCore _core;
    private readonly BookInfo _book;
    private readonly ScrollViewer _scroll;
    private readonly Canvas _canvas;
    private readonly Dictionary<int, Slot> _slots = [];
    private readonly int[] _targets;    // pages the outline points to, ascending
    private double[] _tops = [], _widths = [], _heights = [];
    private double _scale = 1;
    private double _zoom;               // 0 fit width, -1 fit page, otherwise a scale
    private Position? _restore;
    private double? _target;            // a vertical offset asked for but not yet reached
    private bool _laidOut, _rendering, _closed, _problemShown;

    public PageView(FolioCore core, BookInfo book)
    {
        _core = core;
        _book = book;
        _zoom = book.HasPosition ? book.Position.Zoom : 0;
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
        App.Current.Theme.Changed += OnThemeChanged;
    }

    public event Action? PlaceChanged;

    public event Action<string>? Problem;

    public int PageCount => _book.Pages.Count;

    public double ZoomSetting => _zoom;

    /// <summary>The scale in effect, 1 being the page's printed size.</summary>
    public double EffectiveScale => _scale;

    public Position? Position
    {
        get
        {
            if (!_laidOut)
            {
                return _restore;
            }
            int page = TopPage();
            double fraction = Math.Clamp((Offset - (_tops[page] - Gap / 2)) / _heights[page], 0, 1);
            return new Position { Index = (uint)page, Fraction = fraction, Progress = (CurrentIndex + 1.0) / PageCount, Zoom = _zoom };
        }
    }

    public string Location => $"Page {CurrentIndex + 1} of {PageCount}";

    public int CurrentIndex => _laidOut ? PageAt(Offset + _scroll.ViewportHeight * 0.4) : (int)(_restore?.Index ?? 0);

    /// <summary>Where the view is, or is about to be.</summary>
    private double Offset => _target ?? _scroll.VerticalOffset;

    public bool CanZoomIn => _scale < MaxScale - 1e-9;

    public bool CanZoomOut => _scale > ZoomSteps[0] + 1e-9;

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
        double widest = pages.Max(p => p.Width) * PointsToDips;
        double fitWidth = Math.Max(1, _scroll.ViewportWidth - 2 * PageMargin) / widest;
        int current = (int)Math.Min(keep?.Index ?? 0, (uint)(pages.Count - 1));
        double fitPage = Math.Min(fitWidth, Math.Max(1, _scroll.ViewportHeight - 2 * Gap) / (pages[current].Height * PointsToDips));
        _scale = Math.Clamp(_zoom switch { 0 => fitWidth, < 0 => fitPage, _ => _zoom }, MinScale, MaxScale);

        int count = pages.Count;
        _tops = new double[count];
        _widths = new double[count];
        _heights = new double[count];
        double y = PageMargin, maxWidth = 0;
        for (int i = 0; i < count; i++)
        {
            _widths[i] = Math.Max(1, Math.Round(pages[i].Width * PointsToDips * _scale));
            _heights[i] = Math.Max(1, Math.Round(pages[i].Height * PointsToDips * _scale));
            _tops[i] = y;
            y += _heights[i] + Gap;
            maxWidth = Math.Max(maxWidth, _widths[i]);
        }
        _canvas.Width = Math.Max(_scroll.ViewportWidth, maxWidth + 2 * PageMargin);
        _canvas.Height = y - Gap + PageMargin;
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
            vertical = Math.Clamp(_tops[page] - Gap / 2 + place.Fraction * _heights[page], 0, Math.Max(0, _canvas.Height - _scroll.ViewportHeight));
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
        Canvas.SetLeft(slot.Frame, Math.Round((_canvas.Width - _widths[index]) / 2));
        Canvas.SetTop(slot.Frame, _tops[index]);
    }

    /// <summary>The last page whose top is at or above <paramref name="y"/>.</summary>
    private int PageAt(double y)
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
        int first = PageAt(top), last = PageAt(bottom);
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
                var frame = new Border
                {
                    Child = image,
                    Background = JupiterTheme.Brush("JupiterSurfaceBrush", App.Current.Theme.Resolved),
                    BorderBrush = JupiterTheme.Brush("JupiterSeparatorBrush", App.Current.Theme.Resolved),
                    BorderThickness = new Thickness(1),
                };
                AutomationProperties.SetName(frame, $"Page {i + 1}");
                var slot = new Slot { Frame = frame, Image = image };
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
    // Commands

    public void Navigate(Navigation navigation)
    {
        if (!_laidOut)
        {
            return;
        }
        double offset = Offset, screen = _scroll.ViewportHeight;
        int top = TopPage();
        switch (navigation)
        {
            case Navigation.NextPage:
                GoToPage(Math.Min(PageCount - 1, top + 1));
                break;
            case Navigation.PreviousPage:
                GoToPage(offset > _tops[top] - Gap / 2 + 2 ? top : Math.Max(0, top - 1));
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

    public void GoToPage(int page)
    {
        if (_laidOut && page >= 0 && page < PageCount)
        {
            ScrollTo(_tops[page] - Gap / 2);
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
            ? ZoomSteps.FirstOrDefault(z => z > _scale + 1e-3, MaxScale)
            : ZoomSteps.LastOrDefault(z => z < _scale - 1e-3, ZoomSteps[0]);
        SetZoom(next);
    }

    public void ResetZoom() => SetZoom(1);

    /// <summary>0 fits the width, -1 fits the page, otherwise a scale.</summary>
    public void SetZoom(double zoom)
    {
        _zoom = zoom;
        Relayout();
    }

    private void OnWheel(object sender, PointerRoutedEventArgs e)
    {
        if (e.KeyModifiers.HasFlag(VirtualKeyModifiers.Control))
        {
            int delta = e.GetCurrentPoint(_scroll).Properties.MouseWheelDelta;
            if (delta != 0)
            {
                Zoom(Math.Sign(delta));
                e.Handled = true;
            }
        }
    }

    public void FocusReader() => _scroll.Focus(FocusState.Programmatic);

    public void Close()
    {
        _closed = true;
        App.Current.Theme.Changed -= OnThemeChanged;
        _slots.Clear();
        _canvas.Children.Clear();
    }
}
