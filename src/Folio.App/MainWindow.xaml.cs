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
using Windows.Foundation.Collections;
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
    /// <summary>The selected tab, or null when no book is open.</summary>
    private BookTab? _tab;
    private List<(int Index, TreeViewNode Node)> _tocNodes = [];
    private string? _recentProblem;
    private bool _closed, _saveFailed;
    private int _notices;               // counts notices shown, so an open clears only older ones
    private const int MaxSearchHits = 5000;
    private bool _searchVisible;

    /// <summary>The book in the selected tab, once it has opened.</summary>
    private BookInfo? CurrentBook => _tab?.Book;

    /// <summary>The selected tab's view, once its book has opened.</summary>
    private IReaderView? CurrentView => _tab?.View;

    /// <summary>The open tabs, in the order they are shown.</summary>
    private IEnumerable<BookTab> OpenTabs => BookTabs.TabItems.OfType<TabViewItem>().Select(i => (BookTab)i.Tag);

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
        _saveTimer.Tick += (_, _) => SavePosition(_tab);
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

        // The books open last time come back in their tabs, then a book Folio was started with opens beside them.
        if (_settings.ReopenLastBook)
        {
            var books = _settings.OpenBooks.Where(File.Exists).Distinct(StringComparer.OrdinalIgnoreCase).ToList();
            if (books.Count > 0 && File.Exists(ReopenMarker))
            {
                // Folio ended while it was last reopening these books, so one of
                // them may be what stopped it. Ask rather than stop again.
                TryDelete(ReopenMarker);
                AppLog.Write("Folio closed unexpectedly while reopening books last time; they were not reopened.");
                string? active = _settings.ActiveBook;
                var reopen = new Button { Content = "Reopen books" };
                reopen.Click += (_, _) =>
                {
                    Notice.IsOpen = false;
                    ReopenBooks(books, active);
                };
                ShowNotice(InfoBarSeverity.Warning, "Folio closed unexpectedly",
                    "The books that were open last time were not reopened, in case one of them caused it.", reopen);
            }
            else
            {
                ReopenBooks(books, _settings.ActiveBook);
            }
        }
        if (options.OpenPath is { } path)
        {
            _ = OpenBookAsync(Path.GetFullPath(path));
        }
        SaveOpenBooks();
        _ = RefreshRecentAsync();
    }

    /// <summary>
    /// Present while Folio reopens last time's books and for a short while
    /// after, so a book that stops Folio as it reopens is not reopened again
    /// on every start.
    /// </summary>
    private static string ReopenMarker => Path.Combine(App.DataDirectory, "reopening");

    private static readonly TimeSpan ReopenSettleTime = TimeSpan.FromSeconds(20);

    private void ReopenBooks(List<string> books, string? active)
    {
        if (books.Count == 0)
        {
            return;
        }
        try
        {
            File.WriteAllLines(ReopenMarker, books);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            AppLog.Write($"The reopen marker could not be written: {e.Message}");
        }
        var opens = books.Select(book => OpenBookAsync(book, select: _tab is null || string.Equals(book, active, StringComparison.OrdinalIgnoreCase))).ToList();
        _ = ClearReopenMarkerAsync(opens);
    }

    private static async Task ClearReopenMarkerAsync(List<Task> opens)
    {
        try
        {
            await Task.WhenAll(opens);
        }
        catch (Exception e)
        {
            AppLog.Write($"Reopening books failed: {e.Message}");
        }
        await Task.Delay(ReopenSettleTime);
        TryDelete(ReopenMarker);
    }

    private static void TryDelete(string file)
    {
        try
        {
            File.Delete(file);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            AppLog.Write($"{file} could not be deleted: {e.Message}");
        }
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

    /// <summary>
    /// Opens a book in a tab of its own, after the others, or selects its tab
    /// when it is open already. The tab appears at once and shows the book
    /// when it has opened; if it cannot be opened, the tab goes and a notice
    /// says why.
    /// </summary>
    private async Task OpenBookAsync(string path, bool select = true)
    {
        if (_core is null || _closed)
        {
            return;
        }
        if (FindOpenTab(path) is { } existing)
        {
            if (select)
            {
                SelectTab(existing);
                existing.View?.FocusReader();
            }
            return;
        }
        var tab = NewTab(path);
        if (select || _tab is null)
        {
            SelectTab(tab);
        }
        int notices = _notices;
        BookInfo info;
        try
        {
            info = await Task.Run(() => _core.OpenBook(path));
        }
        catch (FolioCoreException e)
        {
            if (_closed || tab.Closed)
            {
                return;
            }
            AppLog.Write($"{path} could not be opened: {e.Message}");
            RemoveTab(tab);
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
            return;
        }
        if (_closed || tab.Closed)
        {
            _ = Task.Run(() => TryClose(info.BookId));
            return;
        }
        tab.Book = info;
        tab.Item.Header = info.Title.Length > 0 ? info.Title : Path.GetFileName(path);
        if (ReferenceEquals(tab, _tab))
        {
            // A notice shown before this book was asked for is about something else now.
            if (_notices == notices)
            {
                Notice.IsOpen = false;
                Notice.Visibility = Visibility.Collapsed;
            }
            CreateView(tab);
            ShowContents();
            ShowBook();
            tab.View?.FocusReader();
        }
        _ = RefreshRecentAsync();
    }

    /// <summary>
    /// Makes the view for a tab's book. A tab in the background gets its view
    /// when it is first shown: the EPUB view's page does not start while hidden.
    /// </summary>
    private void CreateView(BookTab tab)
    {
        if (_core is null || tab.Book is not { } info || tab.View is not null)
        {
            return;
        }
        IReaderView view;
        if (info.Layout == BookLayout.Paged)
        {
            var paged = new PageView(_core, info);
            if (info.OcrAvailable)
            {
                var ocr = new OcrReader(_core, info, DispatcherQueue) { Automatic = _settings.ReadScannedText };
                ocr.Changed += () =>
                {
                    if (ReferenceEquals(tab, _tab) && !_closed)
                    {
                        ShowStatus();
                        ReadAllItem.IsChecked = ocr.ReadingAll;
                        ReadAllItem.IsEnabled = !ocr.Stopped;
                    }
                };
                ocr.Unavailable += message =>
                {
                    if (!_ocrProblemShown && !_closed)
                    {
                        _ocrProblemShown = true;
                        ShowNotice(InfoBarSeverity.Warning, "Scanned pages cannot be read", message);
                    }
                };
                tab.Ocr = ocr;
            }
            paged.SelectionChanged += () =>
            {
                if (ReferenceEquals(tab, _tab))
                {
                    ShowEditCommands();
                }
            };
            view = paged;
        }
        else
        {
            var reflowable = new ReflowableView(_core, info);
            reflowable.KeyPressed += (key, control, shift, alt) => HandleKey(key, control, shift, alt, inReader: true);
            reflowable.MatchesCounted += (index, count) => OnMatchesCounted(tab, index, count);
            view = reflowable;
        }
        view.PlaceChanged += () => OnPlaceChanged(tab);
        view.Problem += message => ShowNotice(InfoBarSeverity.Warning, "Part of the book could not be shown",
            ReferenceEquals(tab, _tab) ? message : $"{tab.Item.Header}: {message}");
        tab.View = view;
        ReaderHost.Children.Add((UIElement)view);
    }

    /// <summary>A tab for a book that is opening, added after the others.</summary>
    private BookTab NewTab(string path)
    {
        var item = new TabViewItem { Header = Path.GetFileName(path) };
        var tab = new BookTab(path, item);
        item.Tag = tab;
        ToolTipService.SetToolTip(item, path);
        var close = new MenuFlyoutItem { Text = "Close book", KeyboardAcceleratorTextOverride = "Ctrl+W" };
        close.Click += (_, _) => CloseTab(tab);
        var closeOthers = new MenuFlyoutItem { Text = "Close other books" };
        closeOthers.Click += (_, _) => CloseOtherTabs(tab);
        var menu = new MenuFlyout { Items = { close, closeOthers } };
        menu.Opening += (_, _) => closeOthers.IsEnabled = BookTabs.TabItems.Count > 1;
        item.ContextFlyout = menu;
        // A middle click closes a tab, as in a browser.
        item.PointerReleased += (_, e) =>
        {
            if (e.GetCurrentPoint(item).Properties.PointerUpdateKind == PointerUpdateKind.MiddleButtonReleased)
            {
                CloseTab(tab);
                e.Handled = true;
            }
        };
        BookTabs.TabItems.Add(item);
        ShowBook();
        SaveOpenBooks();
        return tab;
    }

    /// <summary>Shows a tab's book and marks the tab selected in the strip.</summary>
    private void SelectTab(BookTab tab)
    {
        SwitchTo(tab);
        BookTabs.SelectedItem = tab.Item;
    }

    private void OnTabSelectionChanged(object sender, SelectionChangedEventArgs e)
    {
        var next = (BookTabs.SelectedItem as TabViewItem)?.Tag as BookTab;
        // Before the strip has loaded it may pick a tab of its own; once it has, a tab dragged to a new
        // place leaves the strip for a moment. Neither switches books.
        if (!BookTabs.IsLoaded || (next is null && BookTabs.TabItems.Count > 0))
        {
            return;
        }
        SwitchTo(next);
    }

    private void OnTabsLoaded(object sender, RoutedEventArgs e)
    {
        BookTabs.SelectedItem = _tab?.Item;
        // The strip's own Ctrl+Tab, Ctrl+Shift+Tab and Ctrl+F4 would act a second time on keys
        // the window's handler has already acted on; that handler covers them everywhere.
        BookTabs.KeyboardAccelerators.Clear();
    }

    /// <summary>Hides the selected tab's book and shows another's.</summary>
    private void SwitchTo(BookTab? next)
    {
        if (ReferenceEquals(next, _tab))
        {
            return;
        }
        if (_tab is { } previous)
        {
            _saveTimer.Stop();
            SavePosition(previous);
            if (previous.View is UIElement old)
            {
                old.Visibility = Visibility.Collapsed;
            }
        }
        ShowTab(next);
    }
    /// <summary>Makes a tab the selected one and shows its book, contents and search.</summary>
    private void ShowTab(BookTab? tab)
    {
        _tab = tab;
        if (tab is not null)
        {
            CreateView(tab);
        }
        if (CurrentView is UIElement shown)
        {
            shown.Visibility = Visibility.Visible;
        }
        ShowContents();
        ShowBook();
        ShowSearch(tab);
        if (tab is null)
        {
            _ = RefreshRecentAsync();
            EmptyOpenButton.Focus(FocusState.Programmatic);
        }
        else
        {
            CurrentView?.FocusReader();
        }
        SaveOpenBooks();
    }

    private void OnTabItemsChanged(TabView sender, IVectorChangedEventArgs args) => SaveOpenBooks();

    /// <summary>Remembers the open books, in tab order, and the selected one, so they open again next time.</summary>
    private void SaveOpenBooks()
    {
        if (_closed)
        {
            return;
        }
        var books = OpenTabs.Select(t => t.Path).ToList();
        string? active = _tab?.Path;
        if (books.SequenceEqual(_settings.OpenBooks) && active == _settings.ActiveBook)
        {
            return;
        }
        _settings.OpenBooks = books;
        _settings.ActiveBook = active;
        _settings.Save();
    }

    private void OnTabCloseRequested(TabView sender, TabViewTabCloseRequestedEventArgs args)
    {
        if (args.Tab.Tag is BookTab tab)
        {
            CloseTab(tab);
        }
    }

    private async void OnAddTabClick(TabView sender, object args) => await PickAndOpenAsync();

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

    /// <summary>Stops a tab's search, saves the place in its book and closes the book.</summary>
    private void CloseTabBook(BookTab tab)
    {
        tab.Closed = true;
        tab.Ocr?.Close();
        tab.SearchCancel?.Cancel();
        SavePosition(tab);
        if (tab.View is { } view)
        {
            view.Close();
            ReaderHost.Children.Remove((UIElement)view);
        }
        if (tab.Book is { } book)
        {
            TryClose(book.BookId);
        }
    }

    /// <summary>Closes a tab and its book.</summary>
    private void CloseTab(BookTab tab)
    {
        if (tab.Closed)
        {
            return;
        }
        if (ReferenceEquals(tab, _tab))
        {
            _saveTimer.Stop();
        }
        CloseTabBook(tab);
        RemoveTab(tab);
    }

    /// <summary>Takes a tab out of the strip. When it was selected, the next tab (or the one before) is selected instead.</summary>
    private void RemoveTab(BookTab tab)
    {
        tab.Closed = true;
        int index = BookTabs.TabItems.IndexOf(tab.Item);
        if (index < 0)
        {
            return;
        }
        bool selected = ReferenceEquals(tab, _tab);
        if (selected)
        {
            // The closed tab's book is gone; nothing of it is saved or hidden when the next one is shown.
            _tab = null;
        }
        BookTabs.TabItems.RemoveAt(index);
        if (!selected)
        {
            ShowBook();
            SaveOpenBooks();
            return;
        }
        if (BookTabs.TabItems.Count == 0)
        {
            ShowTab(null);
            return;
        }
        // The strip may have picked a tab of its own as this one went; the neighbour is chosen here.
        SelectTab((BookTab)((TabViewItem)BookTabs.TabItems[Math.Min(index, BookTabs.TabItems.Count - 1)]).Tag);
    }

    private void CloseOtherTabs(BookTab keep)
    {
        SelectTab(keep);
        foreach (var tab in OpenTabs.Where(t => !ReferenceEquals(t, keep)).ToList())
        {
            CloseTab(tab);
        }
    }

    private void OnCloseBook(object sender, RoutedEventArgs e) => CloseBook();

    // ------------------------------------------------------------------
    // Export

    private static readonly (string Extension, string Name, ExportFormat Format)[] ExportTypes =
    [
        ("md", "Markdown", ExportFormat.Markdown),
        ("txt", "Plain text", ExportFormat.Text),
        ("docx", "Word document", ExportFormat.Word),
    ];

    private async void OnExport(object sender, RoutedEventArgs e) => await ExportAsync();

    /// <summary>Asks where to save the selected book's text, and in which format, then writes it.</summary>
    private async Task ExportAsync()
    {
        if (_core is null || _tab is not { Book: { } book, Exporting: false } tab)
        {
            return;
        }
        var picker = new FileSavePicker(AppWindow.Id)
        {
            SuggestedFileName = SafeFileName(book.Title.Length > 0 ? book.Title : Path.GetFileNameWithoutExtension(book.Path)),
        };
        // The type used last comes first, so it is the one offered.
        foreach (var type in ExportTypes.OrderBy(t => t.Extension == _settings.ExportType ? 0 : 1))
        {
            picker.FileTypeChoices.Add(type.Name, [$".{type.Extension}"]);
        }
        if (Path.GetDirectoryName(book.Path) is { } folder)
        {
            picker.SuggestedFolder = folder;
        }
        string? path;
        try
        {
            path = (await picker.PickSaveFileAsync())?.Path;
        }
        catch (Exception ex) when (ex is COMException or UnauthorizedAccessException)
        {
            AppLog.Write($"The save dialog could not be shown: {ex.Message}");
            return;
        }
        if (_closed || string.IsNullOrEmpty(path))
        {
            return;
        }
        string extension = Path.GetExtension(path).TrimStart('.').ToLowerInvariant();
        var chosen = ExportTypes.FirstOrDefault(t => t.Extension == extension);
        if (chosen.Name is null)
        {
            chosen = ExportTypes.First(t => t.Extension == _settings.ExportType);
            path += $".{chosen.Extension}";
        }
        _settings.ExportType = chosen.Extension;
        _settings.Save();
        tab.Exporting = true;
        ShowBook();
        ShowNotice(InfoBarSeverity.Informational, "Exporting", $"Writing {Path.GetFileName(path)}…");
        try
        {
            await Task.Run(() => _core.ExportBook(book.BookId, chosen.Format, path));
            if (_closed)
            {
                return;
            }
            var show = new Button { Content = "Show in folder" };
            string written = path;
            show.Click += (_, _) => ShowInFolder(written);
            ShowNotice(InfoBarSeverity.Success, "Exported", $"{book.Title} was saved as {Path.GetFileName(path)}.", show);
        }
        catch (FolioCoreException ex)
        {
            AppLog.Write($"{book.Path} could not be exported to {path}: {ex.Message}");
            if (!_closed)
            {
                ShowNotice(InfoBarSeverity.Warning, "Not exported", ex.Message);
            }
        }
        finally
        {
            tab.Exporting = false;
            if (!_closed)
            {
                ShowBook();
            }
        }
    }

    /// <summary>A book title as a file name: characters Windows does not allow become spaces.</summary>
    private static string SafeFileName(string title)
    {
        var invalid = Path.GetInvalidFileNameChars();
        string name = new string(title.Select(c => invalid.Contains(c) ? ' ' : c).ToArray()).Trim().TrimEnd('.');
        name = System.Text.RegularExpressions.Regex.Replace(name, @"\s{2,}", " ");
        return name.Length == 0 ? "Book" : name.Length > 120 ? name[..120].TrimEnd() : name;
    }

    private static void ShowInFolder(string path)
    {
        try
        {
            System.Diagnostics.Process.Start(new System.Diagnostics.ProcessStartInfo("explorer.exe", $"/select,\"{path}\"") { UseShellExecute = false });
        }
        catch (Exception e) when (e is System.ComponentModel.Win32Exception or InvalidOperationException)
        {
            AppLog.Write($"Explorer could not be opened at {path}: {e.Message}");
        }
    }

    private void CloseBook()
    {
        if (_tab is { } tab)
        {
            CloseTab(tab);
        }
    }

    private void OnCloseOtherBooks(object sender, RoutedEventArgs e)
    {
        if (_tab is { } tab)
        {
            CloseOtherTabs(tab);
        }
    }

    private void OnCloseAllBooks(object sender, RoutedEventArgs e)
    {
        foreach (var tab in OpenTabs.ToList())
        {
            CloseTab(tab);
        }
    }

    private void OnNextTab(object sender, RoutedEventArgs e) => SelectAdjacentTab(1);

    private void OnPreviousTab(object sender, RoutedEventArgs e) => SelectAdjacentTab(-1);

    /// <summary>Ctrl+Tab and Ctrl+Shift+Tab: the next or previous tab, wrapping at the ends.</summary>
    private void SelectAdjacentTab(int direction)
    {
        int count = BookTabs.TabItems.Count;
        if (count < 2 || _tab is null)
        {
            return;
        }
        int index = BookTabs.TabItems.IndexOf(_tab.Item);
        SelectTab((BookTab)((TabViewItem)BookTabs.TabItems[(index + direction + count) % count]).Tag);
    }

    private async void OnOpenFile(object sender, RoutedEventArgs e) => await PickAndOpenAsync();

    private async Task PickAndOpenAsync()
    {
        if (_core is null)
        {
            return;
        }
        // Several books can be picked at once; each opens in its own tab and the last is shown.
        var files = await PickBooksAsync(AppWindow.Id);
        if (_closed)
        {
            return;
        }
        for (int i = 0; i < files.Count; i++)
        {
            _ = OpenBookAsync(files[i], select: i == files.Count - 1);
        }
    }

    /// <summary>Asks for books, starting in the current book's folder or a watched folder.</summary>
    internal async Task<IReadOnlyList<string>> PickBooksAsync(Microsoft.UI.WindowId owner)
    {
        var picker = new FileOpenPicker(owner);
        foreach (string extension in _formats.SelectMany(f => f.Extensions).Distinct())
        {
            picker.FileTypeFilter.Add($".{extension}");
        }
        var currentFolder = CurrentBook is { } book ? Path.GetDirectoryName(book.Path) : null;
        if ((currentFolder ?? _settings.WatchFolders.FirstOrDefault(Directory.Exists)) is { } folder)
        {
            picker.SuggestedFolder = folder;
        }
        try
        {
            var files = await picker.PickMultipleFilesAsync();
            return files is null ? [] : files.Select(f => f.Path).ToList();
        }
        catch (Exception e) when (e is COMException or UnauthorizedAccessException)
        {
            AppLog.Write($"The open dialog could not be shown: {e.Message}");
            return [];
        }
    }

    // ------------------------------------------------------------------
    // Browse

    private BrowseWindow? _browseWindow;

    private async void OnBrowseChosen(object sender, RoutedEventArgs e)
    {
        var files = await PickBooksAsync(AppWindow.Id);
        if (!_closed && files.Count > 0)
        {
            ShowBrowse(files, files.Count == 1 ? "1 chosen book" : "chosen books");
        }
    }

    private async void OnBrowseFolder(object sender, RoutedEventArgs e)
    {
        var folder = await PickBrowseFolderAsync(AppWindow.Id,
            _settings.WatchFolders.FirstOrDefault(Directory.Exists)
                ?? (CurrentBook is { } book ? Path.GetDirectoryName(book.Path) : null));
        if (!_closed && folder is not null && Browse() is { } browse)
        {
            browse.ShowFolder(folder);
            browse.Activate();
        }
    }

    private void OnBrowseWatchedFolders(object sender, RoutedEventArgs e)
    {
        if (_settings.WatchFolders.Count == 0)
        {
            OpenSettings();
        }
        else if (Browse() is { } browse)
        {
            browse.ShowWatchedFolders(_settings.WatchFolders);
            browse.Activate();
        }
    }

    internal void OnWatchFoldersChanged() => _browseWindow?.UpdateWatchedFolders(_settings.WatchFolders);

    internal async Task<string?> PickBrowseFolderAsync(Microsoft.UI.WindowId owner, string? suggested)
    {
        var picker = new FolderPicker(owner);
        if (!string.IsNullOrEmpty(suggested))
        {
            picker.SuggestedFolder = suggested;
        }
        try
        {
            return (await picker.PickSingleFolderAsync())?.Path;
        }
        catch (Exception e) when (e is COMException or UnauthorizedAccessException)
        {
            AppLog.Write($"The folder dialog could not be shown: {e.Message}");
            return null;
        }
    }

    internal HashSet<string> ReadableExtensions() =>
        _formats.SelectMany(f => f.Extensions).Select(x => $".{x}").ToHashSet(StringComparer.OrdinalIgnoreCase);

    /// <summary>Books of the open book's format (any of its extensions) in its folder.</summary>
    private void OnBrowseSameType(object sender, RoutedEventArgs e)
    {
        if (CurrentBook is not { } book || Path.GetDirectoryName(book.Path) is not { } folder)
        {
            return;
        }
        var extensions = _formats.FirstOrDefault(f => f.Name == book.FormatName)?.Extensions.Select(x => $".{x}").ToHashSet(StringComparer.OrdinalIgnoreCase)
            ?? [Path.GetExtension(book.Path)];
        ShowBrowse(BooksIn(folder, path => extensions.Contains(Path.GetExtension(path))), $"{book.FormatName} books in {Path.GetFileName(folder)}");
    }

    /// <summary>Books with the open book's file name, in any format Folio reads, in its folder.</summary>
    private void OnBrowseSameName(object sender, RoutedEventArgs e)
    {
        if (CurrentBook is not { } book || Path.GetDirectoryName(book.Path) is not { } folder)
        {
            return;
        }
        string stem = Path.GetFileNameWithoutExtension(book.Path);
        var readable = ReadableExtensions();
        ShowBrowse(BooksIn(folder, path => readable.Contains(Path.GetExtension(path))
            && string.Equals(Path.GetFileNameWithoutExtension(path), stem, StringComparison.OrdinalIgnoreCase)), $"books named {stem}");
    }

    private static List<string> BooksIn(string folder, Func<string, bool> wanted)
    {
        try
        {
            return Directory.EnumerateFiles(folder).Where(wanted).ToList();
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            AppLog.Write($"{folder} could not be listed: {e.Message}");
            return [];
        }
    }

    private void ShowBrowse(IReadOnlyList<string> paths, string description)
    {
        if (_core is null)
        {
            return;
        }
        if (paths.Count == 0)
        {
            ShowNotice(InfoBarSeverity.Informational, "Nothing to browse", "No other books were found.");
            return;
        }
        if (Browse() is { } browse)
        {
            browse.Show(paths, description);
            browse.Activate();
        }
    }

    private BrowseWindow? Browse()
    {
        if (_core is not null && _browseWindow is null)
        {
            _browseWindow = new BrowseWindow(this, _core);
            _browseWindow.Closed += (_, _) => _browseWindow = null;
        }
        return _browseWindow;
    }

    /// <summary>A book clicked in Browse: open it here, in a tab, and bring this window forward.</summary>
    internal void OpenFromBrowse(string path)
    {
        Activate();
        _ = OpenBookAsync(path);
    }

    private BookTab? FindOpenTab(string path) =>
        OpenTabs.FirstOrDefault(tab => string.Equals(tab.Path, path, StringComparison.OrdinalIgnoreCase));

    internal bool IsBookOpen(string path) => FindOpenTab(path) is not null;

    internal void BrowseFileChanged(string source, string? destination)
    {
        if (_closed)
        {
            return;
        }
        if (FindOpenTab(source) is { } tab)
        {
            bool select = ReferenceEquals(_tab, tab);
            CloseTab(tab);
            if (destination is not null)
            {
                _ = OpenBookAsync(destination, select);
            }
        }
        _ = RefreshRecentAsync();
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
        IReadOnlyList<IStorageItem> items;
        try
        {
            items = await e.DataView.GetStorageItemsAsync();
        }
        catch (Exception ex) when (ex is COMException or UnauthorizedAccessException or IOException)
        {
            AppLog.Write($"Dropped files could not be read: {ex.Message}");
            ShowNotice(InfoBarSeverity.Warning, "Nothing to open", "The dropped items could not be read. Save them to a folder first, then open them.");
            return;
        }
        var files = items.OfType<StorageFile>().ToList();
        for (int i = 0; i < files.Count; i++)
        {
            _ = OpenBookAsync(files[i].Path, select: i == files.Count - 1);
        }
        if (files.Count == 0 && items.Count > 0)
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
        if (_recentProblem is { } problem && CurrentBook is null)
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
        bool open = CurrentBook is not null && CurrentView is not null;
        bool opening = _tab is { Book: null };
        bool full = AppWindow.Presenter.Kind == AppWindowPresenterKind.FullScreen;
        int tabs = BookTabs.TabItems.Count;
        // "Title (PDF) - Folio 0.17.0": the book, its format and Folio's version (an exception to standard 6).
        Title = open ? $"{CurrentBook!.Title} ({CurrentBook.FormatName}) - {AppTitle}"
            : opening ? $"{Path.GetFileName(_tab!.Path)} - {AppTitle}" : AppTitle;
        EmptyState.Visibility = tabs > 0 ? Visibility.Collapsed : Visibility.Visible;
        BookTabs.Visibility = tabs > 0 && !full ? Visibility.Visible : Visibility.Collapsed;
        OpeningRing.IsActive = opening;
        OpeningRing.Visibility = opening ? Visibility.Visible : Visibility.Collapsed;
        CloseBookItem.IsEnabled = CloseAllBooksItem.IsEnabled = _tab is not null;
        ExportItem.IsEnabled = open && _tab?.Exporting != true;
        BrowseTypeItem.IsEnabled = BrowseNameItem.IsEnabled = open;
        CloseOtherBooksItem.IsEnabled = NextTabItem.IsEnabled = PreviousTabItem.IsEnabled = tabs > 1;
        foreach (var item in new[] { NextPageItem, PreviousPageItem, StartItem, EndItem })
        {
            item.IsEnabled = open;
        }
        bool pdf = CurrentView is PageView;
        GoToPageItem.IsEnabled = pdf;
        TwoPagesItem.IsEnabled = RightToLeftItem.IsEnabled = pdf;
        ReadAllItem.IsEnabled = _tab?.Ocr is { Stopped: false };
        ReadAllItem.IsChecked = _tab?.Ocr?.ReadingAll == true;
        TwoPagesItem.IsChecked = (CurrentView as PageView)?.TwoPages == true;
        RightToLeftItem.IsChecked = (CurrentView as PageView)?.RightToLeft == true;
        FindItem.IsEnabled = SearchPaneItem.IsEnabled = Searchable;
        ApplySearchPane();
        ShowEditCommands();
        FitWidthItem.IsEnabled = FitPageItem.IsEnabled = pdf;
        bool chapters = CurrentView is ReflowableView || (CurrentView as PageView)?.HasChapters == true;
        NextChapterItem.IsEnabled = PreviousChapterItem.IsEnabled = open && chapters;
        NextChapterItem.Text = CurrentView is ReflowableView ? "Next section" : "Next chapter";
        PreviousChapterItem.Text = CurrentView is ReflowableView ? "Previous section" : "Previous chapter";
        ApplyContentsPane();
        ShowZoom();
        ShowStatus();
    }

    private void ShowContents()
    {
        ContentsTree.RootNodes.Clear();
        _tocNodes = [];
        var toc = CurrentBook?.Toc;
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
        SelectCurrentEntry();
    }

    private void OnContentsInvoked(TreeView sender, TreeViewItemInvokedEventArgs e)
    {
        if (e.InvokedItem is TreeViewNode { Content: TocRow row } && row.Entry.HasTarget)
        {
            CurrentView?.GoTo(row.Entry);
        }
    }

    /// <summary>Selects the last Contents entry at or before the reader's place.</summary>
    private void SelectCurrentEntry()
    {
        if (CurrentView is null || _tocNodes.Count == 0)
        {
            return;
        }
        // The first entry of the furthest chapter reached: a spine item can hold several entries.
        int index = CurrentView.CurrentIndex, best = -1;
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

    /// <summary>A tab in the background is saved when it is left or closed, not as it moves.</summary>
    private void OnPlaceChanged(BookTab tab)
    {
        if (!ReferenceEquals(tab, _tab))
        {
            return;
        }
        ShowStatus();
        SelectCurrentEntry();
        _saveTimer.Stop();
        _saveTimer.Start();
        if (tab.View is PageView paged)
        {
            tab.Ocr?.Near(paged.CurrentIndex);
        }
    }

    private bool _ocrProblemShown;

    private void OnReadAll(object sender, RoutedEventArgs e) => _tab?.Ocr?.ReadAll(ReadAllItem.IsChecked);

    /// <summary>Settings changed whether scanned pages are read as they are shown.</summary>
    public void OnOcrSettingChanged()
    {
        foreach (var tab in OpenTabs)
        {
            if (tab.Ocr is { } ocr)
            {
                ocr.Automatic = _settings.ReadScannedText;
                if (ocr.Automatic && tab.View is PageView paged)
                {
                    ocr.Near(paged.CurrentIndex);
                }
            }
        }
    }

    private void SavePosition(BookTab? tab)
    {
        if (_core is null || tab?.Book is not { } book || tab.View?.Position is not { } position)
        {
            return;
        }
        try
        {
            // A small JSON write; quick enough for the UI thread, and it keeps
            // the order of saves the same as the order of moves.
            _core.SavePosition(book.BookId, position);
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
        if (CurrentView is null || CurrentBook is null)
        {
            StatusText.Text = _tab is { } opening ? $"Opening {Path.GetFileName(opening.Path)}…" : "No book open";
            DetailText.Text = "";
            return;
        }
        // The format first, so a book opened and forgotten still says what it is.
        StatusText.Text = $"{CurrentBook.FormatName} · " + (CurrentView.Location.Length > 0 ? CurrentView.Location : "Opening…");
        if (_tab?.Ocr?.Status is { Length: > 0 } reading)
        {
            StatusText.Text += $" · {reading}";
        }
        var progress = CurrentView is ReflowableView epub ? epub.Progress : CurrentView.Position?.Progress ?? 0;
        string zoom = CurrentView switch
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
        _notices++;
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
        bool inReader = CurrentView is not null && IsInReader(focused);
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
                case VirtualKey.C: _ = CopyAsync(); return CurrentView is not null;
                case VirtualKey.F: OpenSearch(); return true;
                case VirtualKey.O: _ = PickAndOpenAsync(); return true;
                case VirtualKey.W or VirtualKey.F4: CloseBook(); return true;
                case VirtualKey.Tab: SelectAdjacentTab(shift ? -1 : 1); return true;
                case VirtualKey.PageDown: SelectAdjacentTab(1); return true;
                case VirtualKey.PageUp: SelectAdjacentTab(-1); return true;
                case (VirtualKey)188: OpenSettings(); return true;               // Ctrl+,
                case VirtualKey.B: ToggleContents(); return true;
                case VirtualKey.G: _ = GoToPageAsync(); return true;
                case VirtualKey.E: _ = ExportAsync(); return true;
                case VirtualKey.Add or (VirtualKey)187: CurrentView?.Zoom(1); ShowZoom(); return true;       // Ctrl and +
                case VirtualKey.Subtract or (VirtualKey)189: CurrentView?.Zoom(-1); ShowZoom(); return true; // Ctrl and -
                case VirtualKey.Number0 or VirtualKey.NumberPad0: CurrentView?.ResetZoom(); ShowZoom(); return true;
                case VirtualKey.Number1 or VirtualKey.NumberPad1: SetPdfZoom(0); return true;
                case VirtualKey.Number2 or VirtualKey.NumberPad2: SetPdfZoom(-1); return true;
                case VirtualKey.Right: CurrentView?.Navigate(Forward ? Navigation.NextChapter : Navigation.PreviousChapter); return CurrentView is not null;
                case VirtualKey.Left: CurrentView?.Navigate(Forward ? Navigation.PreviousChapter : Navigation.NextChapter); return CurrentView is not null;
                case VirtualKey.Home: CurrentView?.Navigate(Navigation.Start); return CurrentView is not null;
                case VirtualKey.End: CurrentView?.Navigate(Navigation.End); return CurrentView is not null;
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
        if (CurrentView is null || !inReader)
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
            CurrentView.Navigate(n);
            return true;
        }
        return false;
    }

    // ------------------------------------------------------------------
    // Book and View menus

    private void OnNextPage(object sender, RoutedEventArgs e) => CurrentView?.Navigate(Navigation.NextPage);

    private void OnPreviousPage(object sender, RoutedEventArgs e) => CurrentView?.Navigate(Navigation.PreviousPage);

    private void OnNextChapter(object sender, RoutedEventArgs e) => CurrentView?.Navigate(Navigation.NextChapter);

    private void OnPreviousChapter(object sender, RoutedEventArgs e) => CurrentView?.Navigate(Navigation.PreviousChapter);

    private void OnStart(object sender, RoutedEventArgs e) => CurrentView?.Navigate(Navigation.Start);

    private void OnEnd(object sender, RoutedEventArgs e) => CurrentView?.Navigate(Navigation.End);

    private async void OnGoToPage(object sender, RoutedEventArgs e) => await GoToPageAsync();

    private async Task GoToPageAsync()
    {
        if (CurrentView is not PageView pdf)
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
        if (await ShowDialogAsync(dialog) == ContentDialogResult.Primary && page >= 0 && ReferenceEquals(CurrentView, pdf))
        {
            pdf.GoToPage(page);
            pdf.FocusReader();
        }
    }

    private void OnZoomIn(object sender, RoutedEventArgs e)
    {
        CurrentView?.Zoom(1);
        ShowZoom();
    }

    private void OnZoomOut(object sender, RoutedEventArgs e)
    {
        CurrentView?.Zoom(-1);
        ShowZoom();
    }

    private void OnActualSize(object sender, RoutedEventArgs e)
    {
        CurrentView?.ResetZoom();
        ShowZoom();
    }

    private void OnFitWidth(object sender, RoutedEventArgs e) => SetPdfZoom(0);

    private void OnFitPage(object sender, RoutedEventArgs e) => SetPdfZoom(-1);

    /// <summary>False when pages progress right to left, where the Left arrow turns forward.</summary>
    private bool Forward => CurrentView is not PageView { RightToLeft: true };

    private void OnTwoPages(object sender, RoutedEventArgs e) => SetPageLayout(TwoPagesItem.IsChecked, null);

    private void OnRightToLeft(object sender, RoutedEventArgs e) => SetPageLayout(null, RightToLeftItem.IsChecked);

    /// <summary>Shows pages side by side or not, and in which direction, and remembers it for this book.</summary>
    private void SetPageLayout(bool? twoPages, bool? rightToLeft)
    {
        if (CurrentView is not PageView view || _core is null || CurrentBook is not { } book)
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
        if (CurrentView is PageView pdf)
        {
            pdf.SetZoom(zoom);
        }
        ShowZoom();
    }

    private void ShowZoom()
    {
        ZoomInItem.IsEnabled = CurrentView?.CanZoomIn == true;
        ZoomOutItem.IsEnabled = CurrentView?.CanZoomOut == true;
        ActualSizeItem.IsEnabled = CurrentView is not null;
        double setting = (CurrentView as PageView)?.ZoomSetting ?? 1;
        FitWidthItem.IsChecked = CurrentView is PageView && setting == 0;
        FitPageItem.IsChecked = CurrentView is PageView && setting == -1;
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
        bool visible = _settings.ContentsPaneVisible && CurrentBook is not null && !full;
        ContentsPaneItem.IsChecked = _settings.ContentsPaneVisible;
        ContentsPaneItem.IsEnabled = CurrentBook is not null;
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
        BookTabs.Visibility = !full && BookTabs.TabItems.Count > 0 ? Visibility.Visible : Visibility.Collapsed;
        ApplyContentsPane();
        ApplySearchPane();
        CurrentView?.FocusReader();
    }

    // ------------------------------------------------------------------
    // Edit: copy and search

    private void ShowEditCommands()
    {
        CopyItem.IsEnabled = CurrentView is ReflowableView || (CurrentView as PageView)?.HasSelection == true;
        FindNextItem.IsEnabled = FindPreviousItem.IsEnabled = HitCount > 0;
    }

    private async void OnCopy(object sender, RoutedEventArgs e) => await CopyAsync();

    private async Task CopyAsync()
    {
        bool copied = false;
        if (CurrentView is PageView paged)
        {
            copied = paged.CopySelection();
        }
        else if (CurrentView is ReflowableView reflowable && await reflowable.SelectedTextAsync() is { Length: > 0 } text)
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
        if (!_searchVisible && _tab is { } tab)
        {
            ClearSearch(tab);
        }
        ApplySearchPane();
    }

    /// <summary>Reflowable books, and paged books with a text layer (PDF, OCR'd DjVu): comics have none.</summary>
    private bool Searchable => CurrentView is not null && CurrentBook?.Searchable == true;

    /// <summary>The selected tab's matches.</summary>
    private int HitCount => _tab?.HitCount ?? 0;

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

    /// <summary>Shows a tab's search in the Search pane and status bar, if it is the selected tab.</summary>
    private void ShowSearch(BookTab? tab)
    {
        if (!ReferenceEquals(tab, _tab))
        {
            return;
        }
        if (!ReferenceEquals(SearchResults.ItemsSource, tab?.Rows))
        {
            SearchResults.ItemsSource = tab?.Rows;
            SearchBox.Text = tab?.Query ?? "";
            MatchCaseBox.IsChecked = tab?.MatchCase == true;
            WholeWordBox.IsChecked = tab?.WholeWord == true;
            if (tab is { CurrentHit: >= 0 } && tab.CurrentHit < tab.Rows.Count)
            {
                SearchResults.SelectedIndex = tab.CurrentHit;
                SearchResults.ScrollIntoView(tab.Rows[tab.CurrentHit]);
            }
        }
        double progress = tab?.SearchProgress ?? -1;
        SearchProgress.Visibility = progress >= 0 ? Visibility.Visible : Visibility.Collapsed;
        SearchProgress.Value = Math.Max(progress, 0);
        SearchSummary.Text = tab?.SearchSummary ?? "";
        SearchStatusText.Text = tab?.SearchStatus ?? "";
    }

    /// <summary>Stops a tab's running search and removes its matches.</summary>
    private void ClearSearch(BookTab tab)
    {
        tab.SearchCancel?.Cancel();
        tab.SearchCancel = null;
        tab.Hits.Clear();
        tab.Matches.Clear();
        tab.SectionCounts.Clear();
        tab.Rows.Clear();
        tab.CurrentHit = -1;
        tab.Query = "";
        tab.SearchProgress = -1;
        tab.SearchSummary = "";
        tab.SearchStatus = "";
        (tab.View as PageView)?.SetHits([], -1);
        (tab.View as ReflowableView)?.SetSearch(null, false, false);
        ShowSearch(tab);
        if (ReferenceEquals(tab, _tab))
        {
            ShowEditCommands();
        }
    }

    /// <summary>
    /// Searches the selected tab's book in the background, page by page
    /// (paged books) or section by section (reflowable books), listing
    /// matches as they are found. The first match at or after the reader's
    /// place is shown as soon as it is found. The search carries on if
    /// another tab is selected; a new search in the tab, or closing it, stops it.
    /// </summary>
    private async Task SearchAsync(string query)
    {
        if (_core is null || _tab is not { Book: { } book, View: { } view } tab)
        {
            return;
        }
        ClearSearch(tab);
        query = query.Trim();
        if (query.Length == 0)
        {
            return;
        }
        var cancel = new CancellationTokenSource();
        tab.SearchCancel = cancel;
        bool matchCase = MatchCaseBox.IsChecked == true, wholeWord = WholeWordBox.IsChecked == true;
        tab.Query = query;
        tab.MatchCase = matchCase;
        tab.WholeWord = wholeWord;
        var pages = view as PageView;
        var sections = view as ReflowableView;
        string unit = pages is null ? "section" : "page";
        int units = pages?.PageCount ?? book.Spine.Count, start = view.CurrentIndex, unitsWithHits = 0;
        var labels = pages is null ? SectionLabels(book) : null;
        sections?.SetSearch(query, matchCase, wholeWord);
        bool shown = false, truncated = false, failed = false;
        tab.SearchProgress = 0;
        ShowSearch(tab);
        for (int index = 0; index < units && !cancel.IsCancellationRequested; index++)
        {
            int i = index, before = tab.HitCount;
            try
            {
                if (pages is not null)
                {
                    var found = await Task.Run(() => _core.SearchPage(book.BookId, (uint)i, query, matchCase, wholeWord));
                    if (cancel.IsCancellationRequested)
                    {
                        return;
                    }
                    foreach (var hit in found)
                    {
                        if (tab.Hits.Count >= MaxSearchHits)
                        {
                            truncated = true;
                            break;
                        }
                        tab.Hits.Add(new PageView.Hit(i, hit.Rects));
                        tab.Rows.Add(new SearchRow(tab.Hits.Count - 1, i, $"Page {i + 1}", hit.Context));
                    }
                    if (found.Count > 0)
                    {
                        pages.SetHits(tab.Hits, tab.CurrentHit);
                    }
                }
                else
                {
                    var found = await Task.Run(() => _core.SearchText(book.BookId, (uint)i, query, matchCase, wholeWord));
                    if (cancel.IsCancellationRequested)
                    {
                        return;
                    }
                    tab.SectionCounts[i] = found.Count;
                    foreach (var hit in found)
                    {
                        if (tab.Matches.Count >= MaxSearchHits)
                        {
                            truncated = true;
                            break;
                        }
                        tab.Matches.Add((i, (int)hit.Ordinal));
                        tab.Rows.Add(new SearchRow(tab.Matches.Count - 1, i, labels![i], hit.Context));
                    }
                }
            }
            catch (FolioCoreException e)
            {
                AppLog.Write($"Searching {unit} {index + 1} of {book.Path} failed: {e.Message}");
                failed = true;
                break;
            }
            if (tab.HitCount > before)
            {
                unitsWithHits++;
                if (!shown && index >= start)
                {
                    shown = true;
                    SelectHit(tab, before);
                }
            }
            tab.SearchProgress = (index + 1.0) / units;
            string progress = $"Searching: {index + 1} of {units} {unit}s, {Matches(tab.HitCount)}";
            tab.SearchSummary = progress;
            tab.SearchStatus = progress;
            ShowSearch(tab);
            if (truncated)
            {
                break;
            }
        }
        if (cancel.IsCancellationRequested)
        {
            return;
        }
        tab.SearchProgress = -1;
        if (!shown && tab.HitCount > 0)
        {
            SelectHit(tab, 0);
        }
        int count = tab.HitCount;
        tab.SearchSummary = failed
            ? $"Failed: the search stopped after {Matches(count)}. The book may be damaged."
            : count == 0
                ? $"No matches for “{query}”."
                : truncated
                    ? $"Showing the first {MaxSearchHits:N0} matches."
                    : $"{Matches(count)} in {unitsWithHits} {(unitsWithHits == 1 ? unit : unit + "s")}.";
        tab.SearchStatus = failed ? "Search failed" : $"Search completed: {Matches(count)}";
        ShowSearch(tab);
        if (ReferenceEquals(tab, _tab))
        {
            if (tab.CurrentHit >= 0)
            {
                SearchResults.ScrollIntoView(tab.Rows[tab.CurrentHit], ScrollIntoViewAlignment.Leading);
            }
            ShowEditCommands();
        }
    }

    /// <summary>
    /// The reader page shows a match by its ordinal in the section, counted
    /// by the same rule as the core. A different count means the two read the
    /// section's text differently, so matches there may be marked in the
    /// wrong place: that is logged.
    /// </summary>
    private static void OnMatchesCounted(BookTab tab, int index, int count)
    {
        if (tab.Book is { } book && tab.SectionCounts.TryGetValue(index, out int expected) && expected != count)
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

    private void SelectHit(BookTab tab, int index)
    {
        if (index < 0 || index >= tab.HitCount)
        {
            return;
        }
        tab.CurrentHit = index;
        if (tab.View is PageView view)
        {
            view.SetHits(tab.Hits, index);
            view.ShowHit(index);
        }
        else if (tab.View is ReflowableView sections)
        {
            var (section, ordinal) = tab.Matches[index];
            sections.ShowMatch(section, ordinal);
        }
        if (ReferenceEquals(tab, _tab))
        {
            SearchResults.SelectedIndex = index;
            SearchResults.ScrollIntoView(tab.Rows[index]);
            ShowEditCommands();
        }
    }

    private void OnSearchResultClicked(object sender, ItemClickEventArgs e)
    {
        if (e.ClickedItem is SearchRow row && _tab is { } tab)
        {
            SelectHit(tab, row.Index);
        }
    }

    private void OnFindNext(object sender, RoutedEventArgs e) => StepHit(1);

    private void OnFindPrevious(object sender, RoutedEventArgs e) => StepHit(-1);

    /// <summary>F3 and Shift+F3: the next or previous match, wrapping at the ends.</summary>
    private void StepHit(int direction)
    {
        if (_tab is not { HitCount: > 0 } tab)
        {
            OpenSearch();
            return;
        }
        int count = tab.HitCount;
        int next = tab.CurrentHit < 0 ? 0 : (tab.CurrentHit + direction + count) % count;
        SelectHit(tab, next);
    }

    // ------------------------------------------------------------------
    // Settings, help, exit

    private void OnSettings(object sender, RoutedEventArgs e) => OpenSettings();

    /// <summary>Folio's version, as "0.17.0".</summary>
    internal static string AppVersion { get; } =
        (Assembly.GetExecutingAssembly().GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion ?? "").Split('+')[0];

    /// <summary>"Folio 0.17.0", for title bars.</summary>
    internal static string AppTitle => AppVersion.Length > 0 ? $"Folio {AppVersion}" : "Folio";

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
        // Text size and fonts apply to every reflowable book, in the background tabs too.
        foreach (var view in OpenTabs.Select(t => t.View).OfType<ReflowableView>())
        {
            view.SendStyle();
        }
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
            ("Ctrl++ / Ctrl+- / Ctrl+0", "Zoom in, zoom out, actual size: 100%, or smaller to fit the window (EPUB-style books: text size)"),
            ("Ctrl+1 / Ctrl+2", "Fit width, fit page (PDF-style books)"),
            ("Ctrl+B", "Show or hide the Contents pane"),
            ("Ctrl+F", "Find text in the book"),
            ("F3 / Shift+F3", "Next or previous match"),
            ("Ctrl+C", "Copy the selected text; drag across a page to select, double-click for a word"),
            ("Ctrl+O", "Open books, each in its own tab"),
            ("Ctrl+E", "Export the book's text as Markdown, plain text or Word"),
            ("Ctrl+W", "Close the book in the current tab; a middle click on a tab also closes it"),
            ("Ctrl+Tab / Ctrl+Shift+Tab", "Next or previous tab (also Ctrl+Page Down / Ctrl+Page Up)"),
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
        await ShowDialogAsync(Dialog("Keyboard shortcuts", new ScrollViewer { Content = grid }));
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
        await ShowDialogAsync(Dialog("About Folio", text));
    }

    private bool _dialogOpen;

    /// <summary>
    /// Shows a dialog unless one is already open: WinUI allows one at a time
    /// and throws for a second, which a key pressed in the reader page can ask for.
    /// </summary>
    private async Task<ContentDialogResult> ShowDialogAsync(ContentDialog dialog)
    {
        if (_dialogOpen || _closed)
        {
            return ContentDialogResult.None;
        }
        _dialogOpen = true;
        try
        {
            return await dialog.ShowAsync();
        }
        catch (Exception e) when (e is COMException or InvalidOperationException)
        {
            AppLog.Write($"A dialog could not be shown: {e.Message}");
            return ContentDialogResult.None;
        }
        finally
        {
            _dialogOpen = false;
        }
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
        // The open books stay in the settings, so they reopen in their tabs at the same places next time.
        SaveOpenBooks();
        _closed = true;
        TryDelete(ReopenMarker);
        _saveTimer.Stop();
        SaveLayout();
        _settingsWindow?.Close();
        _browseWindow?.Close();
        foreach (var tab in OpenTabs.ToList())
        {
            CloseTabBook(tab);
        }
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
