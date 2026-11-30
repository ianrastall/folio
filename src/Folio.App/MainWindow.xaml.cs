using System.Reflection;
using System.Runtime.InteropServices;
using Jupiter.Folio.Interop;
using Jupiter.Folio.Interop.Messages;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Input;
using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Controls.Primitives;
using Microsoft.UI.Xaml.Input;
using Microsoft.UI.Xaml.Media;
using Microsoft.Windows.Storage.Pickers;
using Windows.ApplicationModel.DataTransfer;
using Windows.Graphics;
using Windows.Storage;
using Windows.System;

namespace Jupiter.Folio.App;

public sealed record RecentRow(string Path, string Title, string Detail, bool Exists)
{
    public override string ToString() => $"{Title}, {Detail}";
}

/// <summary>A search match in the Search pane.</summary>
public sealed record SearchRow(int Index, int Page, string PageLabel, string Context)
{
    public override string ToString() => $"{PageLabel}: {Context}";
}

/// <summary>A Contents entry, shown by its title.</summary>
public sealed record TocRow(TocEntry Entry)
{
    public override string ToString() => Entry.Title.Length > 0 ? Entry.Title : "(untitled)";
}

public sealed partial class MainWindow : Window
{
    /// <summary>The formats the core opens, asked once at startup.</summary>
    private IReadOnlyList<FormatInfo> _formats = [];

    private readonly AppSettings _settings;
    private readonly FolioCore? _core;
    private readonly Microsoft.UI.Dispatching.DispatcherQueueTimer _saveTimer;
    private SettingsWindow? _settingsWindow;
    private BookInfo? _book;
    private IReaderView? _view;
    private List<(int Index, TreeViewNode Node)> _tocNodes = [];
    private int _openRequest;           // the newest open asked for; older answers are dropped
    private string? _recentProblem;
    private bool _closed, _saveFailed;
    private const int MaxSearchHits = 5000;
    private readonly List<PageView.Hit> _hits = [];
    /// <summary>Reflowable books: each match's section and its ordinal there.</summary>
    private readonly List<(int Index, int Ordinal)> _matches = [];
    /// <summary>Reflowable books: how many matches the core found in each section searched so far.</summary>
    private readonly Dictionary<int, int> _sectionCounts = [];
    private readonly System.Collections.ObjectModel.ObservableCollection<SearchRow> _searchRows = [];
    private CancellationTokenSource? _searchCancel;
    private int _currentHit = -1;
    private bool _searchVisible;

    public MainWindow(StartupOptions options)
    {
        _settings = App.Current.Settings;
        InitializeComponent();
        App.Current.Accent.Attach(Root);
        App.Current.Theme.Attach(this);
        AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "Assets", "AppIcon.ico"));
        Closed += OnClosed;
        _saveTimer = DispatcherQueue.CreateTimer();
        _saveTimer.Interval = TimeSpan.FromSeconds(1.5);
        _saveTimer.IsRepeating = false;
        _saveTimer.Tick += (_, _) => SavePosition();
        SearchResults.ItemsSource = _searchRows;
        // A closed InfoBar still takes its margin; collapse it so the book starts at the top.
        Notice.Closed += (_, _) => Notice.Visibility = Visibility.Collapsed;
        RestoreBounds();
        ShowBook();

        try
        {
            _core = FolioCore.Create(options.DataDirectory, null);
        }
        catch (FolioCoreException e)
        {
            AppLog.Write($"The Folio core could not start: {e.Message}");
            ShowNotice(InfoBarSeverity.Error, "Folio could not start", $"{e.Message} Reinstall Folio to repair it.");
            EmptyOpenButton.IsEnabled = false;
            return;
        }
        try
        {
            _formats = _core.ListFormats();
        }
        catch (FolioCoreException e)
        {
            AppLog.Write($"The format list could not be read: {e.Message}");
        }
        EmptyText.Text = $"Open a book, or drop one on this window. Folio opens {FormatNames()} files.";

        string? startup = options.OpenPath is { } path
            ? Path.GetFullPath(path)
            : _settings.ReopenLastBook && _settings.LastBook is { } last && File.Exists(last) ? last : null;
        if (startup is not null)
        {
            _ = OpenBookAsync(startup);
        }
        _ = RefreshRecentAsync();
    }

    /// <summary>A second launch: show the window, and open the book it was given.</summary>
    public void ShowAndOpen(string? path)
    {
        if (AppWindow.Presenter is OverlappedPresenter { State: OverlappedPresenterState.Minimized } presenter)
        {
            presenter.Restore();
        }
        AppWindow.Show();
        Activate();
        SetForegroundWindow(WinRT.Interop.WindowNative.GetWindowHandle(this));
        if (path is not null)
        {
            _ = OpenBookAsync(path);
        }
    }

    // ------------------------------------------------------------------
    // Opening and closing books

    private async Task OpenBookAsync(string path)
    {
        if (_core is null || _closed)
        {
            return;
        }
        if (_book is not null && string.Equals(_book.Path, path, StringComparison.OrdinalIgnoreCase))
        {
            _view?.FocusReader();
            return;
        }
        int request = ++_openRequest;
        StatusText.Text = $"Opening {Path.GetFileName(path)}…";
        BookInfo info;
        try
        {
            info = await Task.Run(() => _core.OpenBook(path));
        }
        catch (FolioCoreException e)
        {
            if (request == _openRequest && !_closed)
            {
                AppLog.Write($"{path} could not be opened: {e.Message}");
                if (e is FolioBookException { Kind: ErrorKind.Drm })
                {
                    // Folio does not remove DRM; it says which app can open the book and offers Open with.
                    var openWith = new Button { Content = "Open with another app…" };
                    openWith.Click += (_, _) => OpenWithAnotherApp(path);
                    ShowNotice(InfoBarSeverity.Warning, "This book is protected by DRM", $"{Path.GetFileName(path)}: {e.Message}", openWith);
                }
                else
                {
                    ShowNotice(InfoBarSeverity.Error, "The book could not be opened", $"{Path.GetFileName(path)}: {e.Message}");
                }
                ShowStatus();
            }
            return;
        }
        if (request != _openRequest || _closed)
        {
            _ = Task.Run(() => TryClose(info.BookId));
            return;
        }
        CloseCurrentBook(rememberLast: false);
        Notice.IsOpen = false;
        Notice.Visibility = Visibility.Collapsed;
        _book = info;
        IReaderView view;
        if (info.Layout == BookLayout.Paged)
        {
            var paged = new PageView(_core, info);
            paged.SelectionChanged += ShowEditCommands;
            view = paged;
        }
        else
        {
            var reflowable = new ReflowableView(_core, info);
            reflowable.KeyPressed += (key, control, shift, alt) => HandleKey(key, control, shift, alt, inReader: true);
            reflowable.MatchesCounted += OnMatchesCounted;
            view = reflowable;
        }
        view.PlaceChanged += OnPlaceChanged;
        view.Problem += message => ShowNotice(InfoBarSeverity.Warning, "Part of the book could not be shown", message);
        _view = view;
        ReaderHost.Content = view;
        _settings.LastBook = info.Path;
        _settings.Save();
        ShowContents();
        ShowBook();
        view.FocusReader();
        _ = RefreshRecentAsync();
    }

    private void TryClose(ulong bookId)
    {
        try
        {
            _core?.CloseBook(bookId);
        }
        catch (FolioCoreException)
        {
        }
    }

    /// <summary>Saves the place in the open book and closes it.</summary>
    private void CloseCurrentBook(bool rememberLast)
    {
        if (_book is null || _view is null)
        {
            return;
        }
        ClearSearch();
        _saveTimer.Stop();
        SavePosition();
        _view.PlaceChanged -= OnPlaceChanged;
        _view.Close();
        ReaderHost.Content = null;
        TryClose(_book.BookId);
        _book = null;
        _view = null;
        _tocNodes = [];
        ContentsTree.RootNodes.Clear();
        if (!rememberLast)
        {
            _settings.LastBook = null;
            _settings.Save();
        }
    }

    private void OnCloseBook(object sender, RoutedEventArgs e) => CloseBook();

    private void CloseBook()
    {
        if (_book is null)
        {
            return;
        }
        CloseCurrentBook(rememberLast: false);
        ShowBook();
        _ = RefreshRecentAsync();
        EmptyOpenButton.Focus(FocusState.Programmatic);
    }

    private async void OnOpenFile(object sender, RoutedEventArgs e) => await PickAndOpenAsync();

    private async Task PickAndOpenAsync()
    {
        if (_core is null)
        {
            return;
        }
        var picker = new FileOpenPicker(AppWindow.Id);
        foreach (string extension in _formats.SelectMany(f => f.Extensions).Distinct())
        {
            picker.FileTypeFilter.Add($".{extension}");
        }
        if (_book is not null && Path.GetDirectoryName(_book.Path) is { } folder)
        {
            picker.SuggestedFolder = folder;
        }
        PickFileResult? file = await picker.PickSingleFileAsync();
        if (file is not null && !_closed)
        {
            await OpenBookAsync(file.Path);
        }
    }

    private void OnRecentClicked(object sender, ItemClickEventArgs e)
    {
        if (e.ClickedItem is RecentRow row)
        {
            _ = OpenBookAsync(row.Path);
        }
    }

    private void OnDragOver(object sender, DragEventArgs e)
    {
        if (e.DataView.Contains(StandardDataFormats.StorageItems))
        {
            e.AcceptedOperation = DataPackageOperation.Link;
            e.DragUIOverride.Caption = "Open";
        }
    }

    private async void OnDrop(object sender, DragEventArgs e)
    {
        if (!e.DataView.Contains(StandardDataFormats.StorageItems))
        {
            return;
        }
        // The core recognises a book by its content and says so when it cannot open one.
        var items = await e.DataView.GetStorageItemsAsync();
        if (items.OfType<StorageFile>().FirstOrDefault() is { } file)
        {
            await OpenBookAsync(file.Path);
        }
        else if (items.Count > 0)
        {
            ShowNotice(InfoBarSeverity.Informational, "Nothing to open", $"Drop a file. Folio opens {FormatNames()} files.");
        }
    }

    // ------------------------------------------------------------------
    // Recent books

    private async Task RefreshRecentAsync()
    {
        if (_core is null)
        {
            return;
        }
        RecentList list;
        try
        {
            list = await Task.Run(() => _core.RecentBooks(20));
        }
        catch (FolioCoreException e)
        {
            AppLog.Write($"The recent list could not be read: {e.Message}");
            return;
        }
        if (_closed)
        {
            return;
        }
        _recentProblem = list.Problem.Length > 0 ? list.Problem : null;
        var rows = list.Books.Select(b => new RecentRow(b.Path, b.Title, RecentDetail(b), b.Exists)).ToList();
        RecentList.ItemsSource = rows;
        RecentList.Visibility = rows.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        RecentEmpty.Visibility = rows.Count > 0 ? Visibility.Collapsed : Visibility.Visible;

        RecentMenu.Items.Clear();
        foreach (var row in rows.Take(10))
        {
            var item = new MenuFlyoutItem { Text = row.Title, IsEnabled = row.Exists };
            ToolTipService.SetToolTip(item, row.Path);
            item.Click += (_, _) => _ = OpenBookAsync(row.Path);
            RecentMenu.Items.Add(item);
        }
        if (rows.Count > 0)
        {
            RecentMenu.Items.Add(new MenuFlyoutSeparator());
        }
        var clear = new MenuFlyoutItem { Text = "Clear recent books", IsEnabled = rows.Count > 0 };
        clear.Click += async (_, _) => await ClearRecentAsync();
        RecentMenu.Items.Add(clear);
        if (_recentProblem is { } problem && _book is null)
        {
            ShowNotice(InfoBarSeverity.Warning, "Reading positions are not being saved", problem);
        }
    }

    private static string RecentDetail(RecentBook b)
    {
        if (!b.Exists)
        {
            return $"File not found · {b.Path}";
        }
        string format = b.FormatName.Length > 0 ? b.FormatName : b.Format == BookFormat.Pdf ? "PDF" : "EPUB";
        string progress = b.Progress > 0 ? $" · {Percent(b.Progress)} read" : "";
        return b.Authors.Length > 0 ? $"{b.Authors} · {format}{progress}" : $"{format}{progress}";
    }

    private async Task ClearRecentAsync()
    {
        if (_core is null)
        {
            return;
        }
        try
        {
            await Task.Run(_core.ClearRecent);
            StatusText.Text = "Recent books cleared. Saved places in each book are kept.";
        }
        catch (FolioCoreException e)
        {
            ShowNotice(InfoBarSeverity.Error, "The recent list could not be cleared", e.Message);
        }
        await RefreshRecentAsync();
    }

    // ------------------------------------------------------------------
    // Showing the open book

    private void ShowBook()
    {
        bool open = _book is not null;
        Title = open ? $"{_book!.Title} - Folio" : "Folio";
        EmptyState.Visibility = open ? Visibility.Collapsed : Visibility.Visible;
        ReaderHost.Visibility = open ? Visibility.Visible : Visibility.Collapsed;
        CloseBookItem.IsEnabled = open;
        foreach (var item in new[] { NextPageItem, PreviousPageItem, StartItem, EndItem })
        {
            item.IsEnabled = open;
        }
        bool pdf = _view is PageView;
        GoToPageItem.IsEnabled = pdf;
        TwoPagesItem.IsEnabled = RightToLeftItem.IsEnabled = pdf;
        TwoPagesItem.IsChecked = (_view as PageView)?.TwoPages == true;
        RightToLeftItem.IsChecked = (_view as PageView)?.RightToLeft == true;
        FindItem.IsEnabled = SearchPaneItem.IsEnabled = Searchable;
        ApplySearchPane();
        ShowEditCommands();
        FitWidthItem.IsEnabled = FitPageItem.IsEnabled = pdf;
        bool chapters = _view is ReflowableView || (_view as PageView)?.HasChapters == true;
        NextChapterItem.IsEnabled = PreviousChapterItem.IsEnabled = open && chapters;
        NextChapterItem.Text = _view is ReflowableView ? "Next section" : "Next chapter";
        PreviousChapterItem.Text = _view is ReflowableView ? "Previous section" : "Previous chapter";
        ApplyContentsPane();
        ShowZoom();
        ShowStatus();
    }

    private void ShowContents()
    {
        ContentsTree.RootNodes.Clear();
        _tocNodes = [];
        var toc = _book?.Toc;
        if (toc is null || toc.Count == 0)
        {
            ContentsEmpty.Visibility = Visibility.Visible;
            ContentsTree.Visibility = Visibility.Collapsed;
            return;
        }
        ContentsEmpty.Visibility = Visibility.Collapsed;
        ContentsTree.Visibility = Visibility.Visible;
        // Entries arrive in reading order with a depth; build the tree from that.
        var parents = new List<TreeViewNode>();
        bool expand = toc.Count <= 400;
        foreach (var entry in toc)
        {
            var node = new TreeViewNode { Content = new TocRow(entry), IsExpanded = expand };
            int depth = (int)Math.Min(entry.Depth, (uint)parents.Count);
            if (depth == 0)
            {
                ContentsTree.RootNodes.Add(node);
            }
            else
            {
                parents[depth - 1].Children.Add(node);
            }
            parents.RemoveRange(depth, parents.Count - depth);
            parents.Add(node);
            if (entry.HasTarget)
            {
                _tocNodes.Add(((int)entry.Index, node));
            }
        }
    }

    private void OnContentsInvoked(TreeView sender, TreeViewItemInvokedEventArgs e)
    {
        if (e.InvokedItem is TreeViewNode { Content: TocRow row } && row.Entry.HasTarget)
        {
            _view?.GoTo(row.Entry);
        }
    }

    /// <summary>Selects the last Contents entry at or before the reader's place.</summary>
    private void SelectCurrentEntry()
    {
        if (_view is null || _tocNodes.Count == 0)
        {
            return;
        }
        // The first entry of the furthest chapter reached: a spine item can hold several entries.
        int index = _view.CurrentIndex, best = -1;
        TreeViewNode? current = null;
        foreach (var (entryIndex, node) in _tocNodes)
        {
            if (entryIndex <= index && entryIndex > best)
            {
                best = entryIndex;
                current = node;
            }
        }
        if (current is not null && !ReferenceEquals(ContentsTree.SelectedNode, current))
        {
            ContentsTree.SelectedNode = current;
        }
    }

    private void OnPlaceChanged()
    {
        ShowStatus();
        SelectCurrentEntry();
        _saveTimer.Stop();
        _saveTimer.Start();
    }

    private void SavePosition()
    {
        if (_core is null || _book is null || _view?.Position is not { } position)
        {
            return;
        }
        try
        {
            // A small JSON write; quick enough for the UI thread, and it keeps
            // the order of saves the same as the order of moves.
            _core.SavePosition(_book.BookId, position);
            _saveFailed = false;
        }
        catch (FolioCoreException e)
        {
            if (!_saveFailed)
            {
                _saveFailed = true;
                AppLog.Write($"The reading position could not be saved: {e.Message}");
                ShowNotice(InfoBarSeverity.Warning, "Reading positions are not being saved", e.Message);
            }
        }
    }

    private void ShowStatus()
    {
        if (_view is null || _book is null)
        {
            StatusText.Text = "No book open";
            DetailText.Text = "";
            return;
        }
        StatusText.Text = _view.Location.Length > 0 ? _view.Location : "Opening…";
        var progress = _view is ReflowableView epub ? epub.Progress : _view.Position?.Progress ?? 0;
        string zoom = _view switch
        {
            PageView pdf => $" · {Percent(pdf.EffectiveScale)} zoom",
            _ => $" · Text {_settings.TextSize} px",
        };
        DetailText.Text = $"{Percent(progress)} read{zoom}";
    }

    private static string Percent(double value) => $"{Math.Round(value * 100):0}%";

    /// <summary>"EPUB and PDF", from the core's format list.</summary>
    private string FormatNames()
    {
        var names = _formats.Select(f => f.Name).ToList();
        return names.Count switch
        {
            0 => "PDF and EPUB",
            1 => names[0],
            _ => $"{string.Join(", ", names[..^1])} and {names[^1]}",
        };
    }

    /// <summary>
    /// Shows Windows' Open with dialog for a file, without changing the default app.
    /// The dialog waits until it is closed, so it runs on its own thread, owned by
    /// this window, and the window keeps drawing meanwhile.
    /// </summary>
    private void OpenWithAnotherApp(string path)
    {
        nint owner = WinRT.Interop.WindowNative.GetWindowHandle(this);
        var thread = new Thread(() => ShowOpenWith(owner, path)) { IsBackground = true, Name = "open-with" };
        thread.SetApartmentState(ApartmentState.STA);
        thread.Start();
    }

    private static unsafe void ShowOpenWith(nint owner, string path)
    {
        const int OAIF_EXEC = 0x4, OAIF_HIDE_REGISTRATION = 0x20;
        const int Cancelled = unchecked((int)0x800704C7);
        fixed (char* file = path)
        {
            var info = new OpenAsInfo { File = file, Class = null, Flags = OAIF_EXEC | OAIF_HIDE_REGISTRATION };
            int result = SHOpenWithDialog(owner, &info);
            if (result < 0 && result != Cancelled)
            {
                AppLog.Write($"The Open with dialog failed for {path}: 0x{result:X8}");
            }
        }
    }

    private void ShowNotice(InfoBarSeverity severity, string title, string message, ButtonBase? action = null)
    {
        Notice.Severity = severity;
        Notice.Title = title;
        Notice.Message = message;
        Notice.ActionButton = action;
        Notice.Visibility = Visibility.Visible;
        Notice.IsOpen = true;
    }

    // ------------------------------------------------------------------
    // Keyboard

    private void OnPreviewKeyDown(object sender, KeyRoutedEventArgs e)
    {
        static bool Down(VirtualKey key) =>
            InputKeyboardSource.GetKeyStateForCurrentThread(key).HasFlag(Windows.UI.Core.CoreVirtualKeyStates.Down);
        var focused = FocusManager.GetFocusedElement(Root.XamlRoot) as DependencyObject;
        bool inReader = _view is not null && IsInReader(focused);
        if (HandleKey(e.Key, Down(VirtualKey.Control), Down(VirtualKey.Shift), Down(VirtualKey.Menu), inReader, typing: focused is TextBox))
        {
            e.Handled = true;
        }
    }

    /// <summary>True when keyboard focus is on the book rather than a list, menu or field.</summary>
    private bool IsInReader(DependencyObject? focused)
    {
        for (var node = focused; node is not null; node = VisualTreeHelper.GetParent(node))
        {
            if (ReferenceEquals(node, ReaderHost))
            {
                return true;
            }
            if (ReferenceEquals(node, ContentsPane) || ReferenceEquals(node, Notice) || ReferenceEquals(node, Menu))
            {
                return false;
            }
        }
        // Focus on the window itself (after closing a menu) counts as the book.
        return focused is null || ReferenceEquals(focused, Root);
    }

    /// <summary>Every shortcut, from XAML focus or from a key pressed inside the reflowable view.</summary>
    private bool HandleKey(VirtualKey key, bool control, bool shift, bool alt, bool inReader, bool typing = false)
    {
        if (alt)
        {
            return false;
        }
        // In a text field, editing and caret keys belong to the field.
        if (typing && control && key is VirtualKey.C or VirtualKey.X or VirtualKey.V or VirtualKey.A or VirtualKey.Z or VirtualKey.Y
            or VirtualKey.Left or VirtualKey.Right or VirtualKey.Home or VirtualKey.End or VirtualKey.Back or VirtualKey.Delete)
        {
            return false;
        }
        if (control)
        {
            switch (key)
            {
                case VirtualKey.C: _ = CopyAsync(); return _view is not null;
                case VirtualKey.F: OpenSearch(); return true;
                case VirtualKey.O: _ = PickAndOpenAsync(); return true;
                case VirtualKey.W: CloseBook(); return true;
                case (VirtualKey)188: OpenSettings(); return true;               // Ctrl+,
                case VirtualKey.B: ToggleContents(); return true;
                case VirtualKey.G: _ = GoToPageAsync(); return true;
                case VirtualKey.Add or (VirtualKey)187: _view?.Zoom(1); ShowZoom(); return true;       // Ctrl and +
                case VirtualKey.Subtract or (VirtualKey)189: _view?.Zoom(-1); ShowZoom(); return true; // Ctrl and -
                case VirtualKey.Number0 or VirtualKey.NumberPad0: _view?.ResetZoom(); ShowZoom(); return true;
                case VirtualKey.Number1 or VirtualKey.NumberPad1: SetPdfZoom(0); return true;
                case VirtualKey.Number2 or VirtualKey.NumberPad2: SetPdfZoom(-1); return true;
                case VirtualKey.Right: _view?.Navigate(Forward ? Navigation.NextChapter : Navigation.PreviousChapter); return _view is not null;
                case VirtualKey.Left: _view?.Navigate(Forward ? Navigation.PreviousChapter : Navigation.NextChapter); return _view is not null;
                case VirtualKey.Home: _view?.Navigate(Navigation.Start); return _view is not null;
                case VirtualKey.End: _view?.Navigate(Navigation.End); return _view is not null;
            }
            return false;
        }
        switch (key)
        {
            case VirtualKey.F11: ToggleFullScreen(); return true;
            case VirtualKey.F3: StepHit(shift ? -1 : 1); return true;
            case VirtualKey.F1: _ = ShowShortcutsAsync(); return true;
            case VirtualKey.Escape when AppWindow.Presenter.Kind == AppWindowPresenterKind.FullScreen:
                ToggleFullScreen();
                return true;
        }
        if (_view is null || !inReader)
        {
            return false;
        }
        Navigation? navigation = key switch
        {
            VirtualKey.Right => Forward ? Navigation.NextPage : Navigation.PreviousPage,
            VirtualKey.Left => Forward ? Navigation.PreviousPage : Navigation.NextPage,
            VirtualKey.Down => Navigation.LineDown,
            VirtualKey.Up => Navigation.LineUp,
            VirtualKey.PageDown => Navigation.ScreenDown,
            VirtualKey.PageUp => Navigation.ScreenUp,
            VirtualKey.Space => shift ? Navigation.ScreenUp : Navigation.ScreenDown,
            VirtualKey.Home => Navigation.Start,
            VirtualKey.End => Navigation.End,
            _ => null,
        };
        if (navigation is { } n)
        {
            _view.Navigate(n);
            return true;
        }
        return false;
    }

    // ------------------------------------------------------------------
    // Book and View menus

    private void OnNextPage(object sender, RoutedEventArgs e) => _view?.Navigate(Navigation.NextPage);

    private void OnPreviousPage(object sender, RoutedEventArgs e) => _view?.Navigate(Navigation.PreviousPage);

    private void OnNextChapter(object sender, RoutedEventArgs e) => _view?.Navigate(Navigation.NextChapter);

    private void OnPreviousChapter(object sender, RoutedEventArgs e) => _view?.Navigate(Navigation.PreviousChapter);

    private void OnStart(object sender, RoutedEventArgs e) => _view?.Navigate(Navigation.Start);

    private void OnEnd(object sender, RoutedEventArgs e) => _view?.Navigate(Navigation.End);

    private async void OnGoToPage(object sender, RoutedEventArgs e) => await GoToPageAsync();

    private async Task GoToPageAsync()
    {
        if (_view is not PageView pdf)
        {
            return;
        }
        var box = new TextBox
        {
            Header = $"Page number (1 to {pdf.PageCount})",
            Text = (pdf.CurrentIndex + 1).ToString(System.Globalization.CultureInfo.CurrentCulture),
            InputScope = new InputScope { Names = { new InputScopeName(InputScopeNameValue.Number) } },
            Width = 120,
            HorizontalAlignment = HorizontalAlignment.Left,
        };
        var error = new TextBlock { Style = Style("JupiterCaptionTextStyle"), Foreground = Brush("JupiterErrorBrush"), TextWrapping = TextWrapping.Wrap, Visibility = Visibility.Collapsed };
        var panel = new StackPanel { Spacing = 4, Children = { box, error } };
        var dialog = Dialog("Go to page", panel);
        dialog.PrimaryButtonText = "Go";
        dialog.CloseButtonText = "Cancel";
        dialog.DefaultButton = ContentDialogButton.Primary;
        int page = -1;
        dialog.PrimaryButtonClick += (_, args) =>
        {
            if (int.TryParse(box.Text.Trim(), System.Globalization.NumberStyles.None, System.Globalization.CultureInfo.CurrentCulture, out int n)
                && n >= 1 && n <= pdf.PageCount)
            {
                page = n - 1;
                return;
            }
            error.Text = $"Enter a whole number from 1 to {pdf.PageCount}.";
            error.Visibility = Visibility.Visible;
            args.Cancel = true;
        };
        box.Loaded += (_, _) =>
        {
            box.Focus(FocusState.Programmatic);
            box.SelectAll();
        };
        if (await dialog.ShowAsync() == ContentDialogResult.Primary && page >= 0 && ReferenceEquals(_view, pdf))
        {
            pdf.GoToPage(page);
            pdf.FocusReader();
        }
    }

    private void OnZoomIn(object sender, RoutedEventArgs e)
    {
        _view?.Zoom(1);
        ShowZoom();
    }

    private void OnZoomOut(object sender, RoutedEventArgs e)
    {
        _view?.Zoom(-1);
        ShowZoom();
    }

    private void OnActualSize(object sender, RoutedEventArgs e)
    {
        _view?.ResetZoom();
        ShowZoom();
    }

    private void OnFitWidth(object sender, RoutedEventArgs e) => SetPdfZoom(0);

    private void OnFitPage(object sender, RoutedEventArgs e) => SetPdfZoom(-1);

    /// <summary>False when pages progress right to left, where the Left arrow turns forward.</summary>
    private bool Forward => _view is not PageView { RightToLeft: true };

    private void OnTwoPages(object sender, RoutedEventArgs e) => SetPageLayout(TwoPagesItem.IsChecked, null);

    private void OnRightToLeft(object sender, RoutedEventArgs e) => SetPageLayout(null, RightToLeftItem.IsChecked);

    /// <summary>Shows pages side by side or not, and in which direction, and remembers it for this book.</summary>
    private void SetPageLayout(bool? twoPages, bool? rightToLeft)
    {
        if (_view is not PageView view || _core is null || _book is not { } book)
        {
            return;
        }
        bool two = twoPages ?? view.TwoPages, reversed = rightToLeft ?? view.RightToLeft;
        view.SetPageLayout(two, reversed);
        TwoPagesItem.IsChecked = two;
        RightToLeftItem.IsChecked = reversed;
        try
        {
            _core.SavePageLayout(book.BookId, two, reversed);
        }
        catch (FolioCoreException ex)
        {
            AppLog.Write($"The page layout of {book.Path} could not be saved: {ex.Message}");
        }
        ShowStatus();
    }

    private void SetPdfZoom(double zoom)
    {
        if (_view is PageView pdf)
        {
            pdf.SetZoom(zoom);
        }
        ShowZoom();
    }

    private void ShowZoom()
    {
        ZoomInItem.IsEnabled = _view?.CanZoomIn == true;
        ZoomOutItem.IsEnabled = _view?.CanZoomOut == true;
        ActualSizeItem.IsEnabled = _view is not null;
        double setting = (_view as PageView)?.ZoomSetting ?? 1;
        FitWidthItem.IsChecked = _view is PageView && setting == 0;
        FitPageItem.IsChecked = _view is PageView && setting < 0;
        ShowStatus();
    }

    private void OnToggleContents(object sender, RoutedEventArgs e) => ToggleContents();

    private void ToggleContents()
    {
        if (_settings.ContentsPaneVisible && ContentsColumn.ActualWidth > 0)
        {
            _settings.ContentsPaneWidth = ContentsColumn.ActualWidth;
        }
        _settings.ContentsPaneVisible = !_settings.ContentsPaneVisible;
        _settings.Save();
        ApplyContentsPane();
    }

    private void ApplyContentsPane()
    {
        bool full = AppWindow.Presenter.Kind == AppWindowPresenterKind.FullScreen;
        bool visible = _settings.ContentsPaneVisible && _book is not null && !full;
        ContentsPaneItem.IsChecked = _settings.ContentsPaneVisible;
        ContentsPaneItem.IsEnabled = _book is not null;
        ContentsPane.Visibility = ContentsSplitter.Visibility = visible ? Visibility.Visible : Visibility.Collapsed;
        ContentsColumn.MinWidth = visible ? 240 : 0;
        ContentsColumn.Width = new GridLength(visible ? _settings.ContentsPaneWidth : 0);
    }

    private void OnFullScreen(object sender, RoutedEventArgs e) => ToggleFullScreen();

    /// <summary>Full screen shows the book alone; F11 or Escape returns.</summary>
    private void ToggleFullScreen()
    {
        bool full = AppWindow.Presenter.Kind != AppWindowPresenterKind.FullScreen;
        AppWindow.SetPresenter(full ? AppWindowPresenterKind.FullScreen : AppWindowPresenterKind.Overlapped);
        Menu.Visibility = StatusBar.Visibility = full ? Visibility.Collapsed : Visibility.Visible;
        ApplyContentsPane();
        ApplySearchPane();
        _view?.FocusReader();
    }

    // ------------------------------------------------------------------
    // Edit: copy and search

    private void ShowEditCommands()
    {
        CopyItem.IsEnabled = _view is ReflowableView || (_view as PageView)?.HasSelection == true;
        FindNextItem.IsEnabled = FindPreviousItem.IsEnabled = HitCount > 0;
    }

    private async void OnCopy(object sender, RoutedEventArgs e) => await CopyAsync();

    private async Task CopyAsync()
    {
        bool copied = false;
        if (_view is PageView paged)
        {
            copied = paged.CopySelection();
        }
        else if (_view is ReflowableView reflowable && await reflowable.SelectedTextAsync() is { Length: > 0 } text)
        {
            var package = new DataPackage();
            package.SetText(text);
            Clipboard.SetContent(package);
            copied = true;
        }
        if (copied)
        {
            StatusText.Text = "Copied";
        }
    }

    private void OnFind(object sender, RoutedEventArgs e) => OpenSearch();

    private void OnToggleSearch(object sender, RoutedEventArgs e)
    {
        _searchVisible = !_searchVisible;
        if (!_searchVisible)
        {
            ClearSearch();
        }
        ApplySearchPane();
    }

    /// <summary>Reflowable books, and paged books with a text layer (PDF, OCR'd DjVu): comics have none.</summary>
    private bool Searchable => _view is not null && _book?.Searchable == true;

    private int HitCount => _view is ReflowableView ? _matches.Count : _hits.Count;

    /// <summary>Ctrl+F: shows the Search pane and puts the cursor in the Find box.</summary>
    private void OpenSearch()
    {
        if (!Searchable)
        {
            return;
        }
        _searchVisible = true;
        ApplySearchPane();
        SearchBox.Focus(FocusState.Keyboard);
    }

    private void ApplySearchPane()
    {
        bool full = AppWindow.Presenter.Kind == AppWindowPresenterKind.FullScreen;
        bool visible = _searchVisible && Searchable && !full;
        SearchPaneItem.IsChecked = _searchVisible;
        SearchPane.Visibility = SearchSplitter.Visibility = visible ? Visibility.Visible : Visibility.Collapsed;
        SearchColumn.MinWidth = visible ? 240 : 0;
        SearchColumn.Width = new GridLength(visible ? 320 : 0);
    }

    private void OnSearchSubmitted(AutoSuggestBox sender, AutoSuggestBoxQuerySubmittedEventArgs args) => _ = SearchAsync(args.QueryText);

    /// <summary>Stops a running search and removes its matches.</summary>
    private void ClearSearch()
    {
        _searchCancel?.Cancel();
        _searchCancel = null;
        _hits.Clear();
        _matches.Clear();
        _sectionCounts.Clear();
        _searchRows.Clear();
        _currentHit = -1;
        SearchProgress.Visibility = Visibility.Collapsed;
        SearchSummary.Text = "";
        SearchStatusText.Text = "";
        (_view as PageView)?.SetHits([], -1);
        (_view as ReflowableView)?.SetSearch(null, false, false);
        ShowEditCommands();
    }

    /// <summary>
    /// Searches the book in the background, page by page (paged books) or
    /// section by section (reflowable books), listing matches as they are
    /// found. The first match at or after the reader's place is shown as soon
    /// as it is found. A new search, or closing the book, stops this one.
    /// </summary>
    private async Task SearchAsync(string query)
    {
        if (_core is null || _book is not { } book || _view is not { } view)
        {
            return;
        }
        ClearSearch();
        query = query.Trim();
        if (query.Length == 0)
        {
            return;
        }
        var cancel = new CancellationTokenSource();
        _searchCancel = cancel;
        bool matchCase = MatchCaseBox.IsChecked == true, wholeWord = WholeWordBox.IsChecked == true;
        var pages = view as PageView;
        var sections = view as ReflowableView;
        string unit = pages is null ? "section" : "page";
        int units = pages?.PageCount ?? book.Spine.Count, start = view.CurrentIndex, unitsWithHits = 0;
        var labels = pages is null ? SectionLabels(book) : null;
        sections?.SetSearch(query, matchCase, wholeWord);
        bool shown = false, truncated = false, failed = false;
        SearchProgress.Value = 0;
        SearchProgress.Visibility = Visibility.Visible;
        for (int index = 0; index < units && !cancel.IsCancellationRequested; index++)
        {
            int i = index, before = HitCount;
            try
            {
                if (pages is not null)
                {
                    var found = await Task.Run(() => _core.SearchPage(book.BookId, (uint)i, query, matchCase, wholeWord));
                    if (cancel.IsCancellationRequested || !ReferenceEquals(_view, view))
                    {
                        return;
                    }
                    foreach (var hit in found)
                    {
                        if (_hits.Count >= MaxSearchHits)
                        {
                            truncated = true;
                            break;
                        }
                        _hits.Add(new PageView.Hit(i, hit.Rects));
                        _searchRows.Add(new SearchRow(_hits.Count - 1, i, $"Page {i + 1}", hit.Context));
                    }
                    if (found.Count > 0)
                    {
                        pages.SetHits(_hits, _currentHit);
                    }
                }
                else
                {
                    var found = await Task.Run(() => _core.SearchText(book.BookId, (uint)i, query, matchCase, wholeWord));
                    if (cancel.IsCancellationRequested || !ReferenceEquals(_view, view))
                    {
                        return;
                    }
                    _sectionCounts[i] = found.Count;
                    foreach (var hit in found)
                    {
                        if (_matches.Count >= MaxSearchHits)
                        {
                            truncated = true;
                            break;
                        }
                        _matches.Add((i, (int)hit.Ordinal));
                        _searchRows.Add(new SearchRow(_matches.Count - 1, i, labels![i], hit.Context));
                    }
                }
            }
            catch (FolioCoreException e)
            {
                AppLog.Write($"Searching {unit} {index + 1} of {book.Path} failed: {e.Message}");
                failed = true;
                break;
            }
            if (HitCount > before)
            {
                unitsWithHits++;
                if (!shown && index >= start)
                {
                    shown = true;
                    SelectHit(before);
                }
            }
            SearchProgress.Value = (index + 1.0) / units;
            string progress = $"Searching: {index + 1} of {units} {unit}s, {Matches(HitCount)}";
            SearchSummary.Text = progress;
            SearchStatusText.Text = progress;
            if (truncated)
            {
                break;
            }
        }
        if (cancel.IsCancellationRequested)
        {
            return;
        }
        SearchProgress.Visibility = Visibility.Collapsed;
        if (!shown && HitCount > 0)
        {
            SelectHit(0);
        }
        SearchSummary.Text = failed
            ? $"Failed: the search stopped after {Matches(HitCount)}. The book may be damaged."
            : HitCount == 0
                ? $"No matches for \u201c{query}\u201d."
                : truncated
                    ? $"Showing the first {MaxSearchHits:N0} matches."
                    : $"{Matches(HitCount)} in {unitsWithHits} {(unitsWithHits == 1 ? unit : unit + "s")}.";
        SearchStatusText.Text = failed ? "Search failed" : $"Search completed: {Matches(HitCount)}";
        if (_currentHit >= 0)
        {
            SearchResults.ScrollIntoView(_searchRows[_currentHit], ScrollIntoViewAlignment.Leading);
        }
        ShowEditCommands();
    }

    /// <summary>
    /// The reader page shows a match by its ordinal in the section, counted
    /// by the same rule as the core. A different count means the two read the
    /// section's text differently, so matches there may be marked in the
    /// wrong place: that is logged.
    /// </summary>
    private void OnMatchesCounted(int index, int count)
    {
        if (_book is { } book && _sectionCounts.TryGetValue(index, out int expected) && expected != count)
        {
            AppLog.Write($"Search: in section {index + 1} of {book.Path} the page found {count} matches and the core {expected}.");
        }
    }

    /// <summary>
    /// A label for each section of a reflowable book: the Contents entry it
    /// starts with, or the last one before it, or its number.
    /// </summary>
    private static string[] SectionLabels(BookInfo book)
    {
        var labels = new string[book.Spine.Count];
        var first = new Dictionary<int, string>();
        foreach (var entry in book.Toc)
        {
            if (entry.HasTarget && entry.Title.Length > 0 && entry.Index < labels.Length)
            {
                first.TryAdd((int)entry.Index, entry.Title);
            }
        }
        string? current = null;
        for (int i = 0; i < labels.Length; i++)
        {
            if (first.TryGetValue(i, out var title))
            {
                current = title;
            }
            labels[i] = current ?? $"Section {i + 1}";
        }
        return labels;
    }

    private static string Matches(int count) => count == 1 ? "1 match" : $"{count:N0} matches";

    private void SelectHit(int index)
    {
        if (index < 0 || index >= HitCount)
        {
            return;
        }
        _currentHit = index;
        if (_view is PageView view)
        {
            view.SetHits(_hits, index);
            view.ShowHit(index);
        }
        else if (_view is ReflowableView sections)
        {
            var (section, ordinal) = _matches[index];
            sections.ShowMatch(section, ordinal);
        }
        SearchResults.SelectedIndex = index;
        SearchResults.ScrollIntoView(_searchRows[index]);
        ShowEditCommands();
    }

    private void OnSearchResultClicked(object sender, ItemClickEventArgs e)
    {
        if (e.ClickedItem is SearchRow row)
        {
            SelectHit(row.Index);
        }
    }

    private void OnFindNext(object sender, RoutedEventArgs e) => StepHit(1);

    private void OnFindPrevious(object sender, RoutedEventArgs e) => StepHit(-1);

    /// <summary>F3 and Shift+F3: the next or previous match, wrapping at the ends.</summary>
    private void StepHit(int direction)
    {
        if (HitCount == 0)
        {
            OpenSearch();
            return;
        }
        int next = _currentHit < 0 ? 0 : (_currentHit + direction + HitCount) % HitCount;
        SelectHit(next);
    }

    // ------------------------------------------------------------------
    // Settings, help, exit

    private void OnSettings(object sender, RoutedEventArgs e) => OpenSettings();

    private void OpenSettings()
    {
        if (_settingsWindow is null)
        {
            _settingsWindow = new SettingsWindow(this);
            _settingsWindow.Closed += (_, _) => _settingsWindow = null;
        }
        _settingsWindow.Activate();
    }

    /// <summary>Called by the Settings window after a reading setting changes.</summary>
    internal void OnReadingSettingsChanged()
    {
        (_view as ReflowableView)?.SendStyle();
        ShowZoom();
    }

    private async void OnShortcuts(object sender, RoutedEventArgs e) => await ShowShortcutsAsync();

    private async Task ShowShortcutsAsync()
    {
        var rows = new (string Key, string Action)[]
        {
            ("Right / Left", "Next or previous page (the other way round when reading right to left)"),
            ("Page Down / Page Up, Space / Shift+Space", "Down or up a screen (PDF-style books); next or previous page (EPUB-style books)"),
            ("Down / Up", "Scroll a little (PDF-style books); next or previous page (EPUB-style books)"),
            ("Ctrl+Right / Ctrl+Left", "Next or previous chapter (PDF-style books) or section (EPUB-style books)"),
            ("Home / End", "Beginning or end of the book"),
            ("Ctrl+G", "Go to a page (PDF-style books)"),
            ("Ctrl++ / Ctrl+- / Ctrl+0", "Zoom in, zoom out, actual size (EPUB-style books: text size)"),
            ("Ctrl+1 / Ctrl+2", "Fit width, fit page (PDF-style books)"),
            ("Ctrl+B", "Show or hide the Contents pane"),
            ("Ctrl+F", "Find text (PDF-style books)"),
            ("F3 / Shift+F3", "Next or previous match"),
            ("Ctrl+C", "Copy the selected text; drag across a page to select, double-click for a word"),
            ("Ctrl+O", "Open a book"),
            ("Ctrl+W", "Close the book"),
            ("F11", "Full screen; Escape leaves it"),
            ("Ctrl+,", "Settings"),
        };
        var grid = new Grid { ColumnSpacing = 24, RowSpacing = 8 };
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
        grid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
        for (int i = 0; i < rows.Length; i++)
        {
            grid.RowDefinitions.Add(new RowDefinition { Height = GridLength.Auto });
            var key = new TextBlock { Text = rows[i].Key, Style = Style("JupiterBodyStrongTextStyle"), TextWrapping = TextWrapping.Wrap, MaxWidth = 200 };
            var action = new TextBlock { Text = rows[i].Action, Style = Style("JupiterBodyTextStyle"), TextWrapping = TextWrapping.Wrap };
            Grid.SetRow(key, i);
            Grid.SetRow(action, i);
            Grid.SetColumn(action, 1);
            grid.Children.Add(key);
            grid.Children.Add(action);
        }
        await Dialog("Keyboard shortcuts", new ScrollViewer { Content = grid }).ShowAsync();
    }

    private async void OnAbout(object sender, RoutedEventArgs e)
    {
        var assembly = Assembly.GetExecutingAssembly();
        string version = assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion ?? "";
        string build = version.Contains('+') ? version[(version.IndexOf('+') + 1)..] : "";
        string shortVersion = version.Split('+')[0];
        var text = new TextBlock
        {
            Style = Style("JupiterBodyTextStyle"),
            TextWrapping = TextWrapping.Wrap,
            IsTextSelectionEnabled = true,
            Text = $"Folio\nPart of Jupiter\nVersion {shortVersion}"
                + (build.Length > 0 ? $"\nBuild {build[..Math.Min(build.Length, 12)]}" : "")
                + "\nMIT License"
                + "\nPDF pages are drawn by PDFium (BSD license). EPUB books are shown with Microsoft Edge WebView2. "
                + "Their notices are in the licenses folder.",
        };
        await Dialog("About Folio", text).ShowAsync();
    }

    private ContentDialog Dialog(string title, object content)
    {
        var dialog = new ContentDialog
        {
            Title = title,
            Content = content,
            CloseButtonText = "Close",
            XamlRoot = Root.XamlRoot,
            RequestedTheme = Root.ActualTheme,
        };
        App.Current.Accent.Attach(dialog);
        return dialog;
    }

    private static Style Style(string key) => (Style)Application.Current.Resources[key];

    private Brush Brush(string key) => Jupiter.UI.JupiterTheme.Brush(key, App.Current.Theme.Resolved);

    private void OnExit(object sender, RoutedEventArgs e) => Close();

    // ------------------------------------------------------------------
    // Window placement and closing

    private void RestoreBounds()
    {
        var area = DisplayArea.GetFromWindowId(AppWindow.Id, DisplayAreaFallback.Primary).WorkArea;
        double scale = GetDpiForWindow(WinRT.Interop.WindowNative.GetWindowHandle(this)) / 96.0;
        // Standard 6.1: a document workspace opens at 1200 × 800, minimum 800 × 560.
        int width = Math.Min(_settings.WindowWidth > 0 ? _settings.WindowWidth : (int)(1200 * scale), area.Width);
        int height = Math.Min(_settings.WindowHeight > 0 ? _settings.WindowHeight : (int)(800 * scale), area.Height);
        var saved = new RectInt32(_settings.WindowX, _settings.WindowY, width, height);
        bool visible = _settings.WindowX != int.MinValue
            && saved.X >= area.X - 32 && saved.Y >= area.Y - 8
            && saved.X + 64 <= area.X + area.Width && saved.Y + 64 <= area.Y + area.Height;
        AppWindow.MoveAndResize(visible ? saved : new RectInt32(area.X + (area.Width - width) / 2, area.Y + (area.Height - height) / 2, width, height));
        if (AppWindow.Presenter is OverlappedPresenter presenter)
        {
            presenter.PreferredMinimumWidth = (int)(800 * scale);
            presenter.PreferredMinimumHeight = (int)(560 * scale);
            if (_settings.WindowMaximized)
            {
                presenter.Maximize();
            }
        }
    }

    private void SaveLayout()
    {
        if (AppWindow.Presenter is OverlappedPresenter presenter)
        {
            _settings.WindowMaximized = presenter.State == OverlappedPresenterState.Maximized;
            if (presenter.State == OverlappedPresenterState.Restored)
            {
                _settings.WindowX = AppWindow.Position.X;
                _settings.WindowY = AppWindow.Position.Y;
                _settings.WindowWidth = AppWindow.Size.Width;
                _settings.WindowHeight = AppWindow.Size.Height;
            }
        }
        if (_settings.ContentsPaneVisible && ContentsColumn.ActualWidth > 0)
        {
            _settings.ContentsPaneWidth = ContentsColumn.ActualWidth;
        }
        _settings.Save();
    }

    private void OnClosed(object sender, WindowEventArgs args)
    {
        _closed = true;
        SaveLayout();
        _settingsWindow?.Close();
        // The book stays the last book, so it reopens at the same place next time.
        CloseCurrentBook(rememberLast: true);
        _core?.Dispose();
    }

    [StructLayout(LayoutKind.Sequential)]
    private unsafe struct OpenAsInfo
    {
        public char* File;
        public char* Class;
        public int Flags;
    }

    [LibraryImport("shell32.dll")]
    private static unsafe partial int SHOpenWithDialog(nint parent, OpenAsInfo* info);

    [LibraryImport("user32.dll")]
    private static partial uint GetDpiForWindow(nint window);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool SetForegroundWindow(nint window);
}
