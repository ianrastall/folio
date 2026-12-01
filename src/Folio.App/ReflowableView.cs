using System.Reflection;
using System.Runtime.InteropServices;
using System.Text.Json;
using System.Text.Json.Nodes;
using Jupiter.Folio.Interop;
using Jupiter.Folio.Interop.Messages;
using Jupiter.UI;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Microsoft.Web.WebView2.Core;
using Windows.System;
using Windows.UI;
using Windows.UI.ViewManagement;

namespace Jupiter.Folio.App;

/// <summary>
/// A reflowable book (EPUB, and the formats the core converts to the same
/// shape) in a WebView2. The reader page (Assets/reader) shows one spine
/// item at a time as columns of pages, in a sandboxed frame where the book's
/// own scripts never run. Every request is answered here: the reader page from
/// the app's resources, the book's files from the core, and anything else
/// (the web) is refused, so a book cannot reach the network.
/// </summary>
public sealed partial class ReflowableView : UserControl, IReaderView
{
    private const string Host = "folio.example";
    private const string Origin = "https://" + Host;
    private const double LineHeight = 1.625;   // 26 / 16, the standard's reading default

    private static Task<CoreWebView2Environment>? s_environment;
    private static int s_generation;

    private readonly FolioCore _core;
    private readonly BookInfo _book;
    private readonly WebView2 _web;
    private readonly string _bookPrefix;
    private readonly double[] _before;      // bytes of the spine before each item
    private readonly double _total;
    private readonly AccessibilitySettings _accessibility = new();
    private CoreWebView2Environment? _environment;
    private Position? _start;
    private int _index, _page, _pageCount = 1;
    private double _fraction;
    private bool _shown, _closed;

    public ReflowableView(FolioCore core, BookInfo book)
    {
        _core = core;
        _book = book;
        _start = book.HasPosition ? book.Position : null;
        _index = (int)(_start?.Index ?? 0);
        _bookPrefix = $"/book/{Interlocked.Increment(ref s_generation)}/";
        _before = new double[book.Spine.Count];
        double sum = 0;
        for (int i = 0; i < book.Spine.Count; i++)
        {
            _before[i] = sum;
            sum += Math.Max(1, book.Spine[i].Size);
        }
        _total = Math.Max(1, sum);
        _web = new WebView2 { DefaultBackgroundColor = WindowColor() };
        Microsoft.UI.Xaml.Automation.AutomationProperties.SetName(_web, book.Title);
        Content = _web;
        _ = InitializeAsync();
    }

    public event Action? PlaceChanged;

    public event Action<string>? Problem;

    /// <summary>The page counted a search's matches in a section (its index and the count).</summary>
    public event Action<int, int>? MatchesCounted;

    /// <summary>A key pressed while the book had focus: key, Ctrl, Shift, Alt.</summary>
    public event Action<VirtualKey, bool, bool, bool>? KeyPressed;

    public Position? Position => _shown
        ? new Position { Index = (uint)_index, Fraction = _fraction, Progress = Progress, Zoom = 0 }
        : _start;

    public double Progress
    {
        get
        {
            if (!_shown || _book.Spine.Count == 0)
            {
                return _start?.Progress ?? 0;
            }
            double size = Math.Max(1, _book.Spine[_index].Size);
            return Math.Clamp((_before[_index] + size * (_page + 1) / Math.Max(1, _pageCount)) / _total, 0, 1);
        }
    }

    public string Location => _shown
        ? $"Page {_page + 1} of {_pageCount} · Section {_index + 1} of {_book.Spine.Count}"
        : "";

    public int CurrentIndex => _index;

    public bool CanZoomIn => App.Current.Settings.TextSize < AppSettings.TextSizes[^1];

    public bool CanZoomOut => App.Current.Settings.TextSize > AppSettings.TextSizes[0];

    // ------------------------------------------------------------------
    // Setup

    /// <summary>One browser environment for every book; a failed start is tried again by the next book.</summary>
    private static Task<CoreWebView2Environment> Environment()
    {
        if (s_environment is { IsFaulted: true } or { IsCanceled: true })
        {
            s_environment = null;
        }
        return s_environment ??=
            CoreWebView2Environment.CreateWithOptionsAsync(null, Path.Combine(App.DataDirectory, "WebView2"), new CoreWebView2EnvironmentOptions()).AsTask();
    }

    private async Task InitializeAsync()
    {
        try
        {
            await StartAsync();
        }
        catch (Exception e)
        {
            AppLog.Write($"The EPUB view could not start: {e}");
            Problem?.Invoke($"The page view could not start: {e.Message}");
        }
    }

    private async Task StartAsync()
    {
        try
        {
            _environment = await Environment();
            await _web.EnsureCoreWebView2Async(_environment);
        }
        catch (Exception e)
        {
            AppLog.Write($"WebView2 could not start: {e}");
            Problem?.Invoke("EPUB books need the Microsoft Edge WebView2 Runtime, which could not be started. "
                + "Install or repair it from Microsoft, then open the book again.");
            return;
        }
        if (_closed)
        {
            _web.Close();
            return;
        }
        var web = _web.CoreWebView2;
        var settings = web.Settings;
        settings.AreDevToolsEnabled = false;
        settings.AreDefaultScriptDialogsEnabled = false;
        settings.AreBrowserAcceleratorKeysEnabled = false;
        settings.AreHostObjectsAllowed = false;
        settings.IsStatusBarEnabled = false;
        settings.IsZoomControlEnabled = false;
        settings.IsPinchZoomEnabled = false;
        settings.IsSwipeNavigationEnabled = false;
        settings.IsGeneralAutofillEnabled = false;
        settings.IsPasswordAutosaveEnabled = false;
        settings.IsWebMessageEnabled = true;

        web.AddWebResourceRequestedFilter("*", CoreWebView2WebResourceContext.All, CoreWebView2WebResourceRequestSourceKinds.All);
        web.WebResourceRequested += OnResourceRequested;
        web.NavigationStarting += (_, e) =>
        {
            if (!IsReaderPage(e.Uri))
            {
                e.Cancel = true;
            }
        };
        web.FrameNavigationStarting += (_, e) =>
        {
            if (!Uri.TryCreate(e.Uri, UriKind.Absolute, out var uri) || !IsOurs(uri))
            {
                e.Cancel = true;
            }
        };
        web.NewWindowRequested += (_, e) => e.Handled = true;
        web.DownloadStarting += (_, e) => e.Cancel = true;
        web.ContextMenuRequested += (_, e) =>
        {
            // Only Copy and Select all: no Back, Reload, Save as, Print or Inspect.
            var items = e.MenuItems;
            for (int i = items.Count - 1; i >= 0; i--)
            {
                if (items[i].Name is not ("copy" or "selectAll"))
                {
                    items.RemoveAt(i);
                }
            }
            if (items.Count == 0)
            {
                e.Handled = true;
            }
        };
        web.ProcessFailed += (_, e) =>
        {
            AppLog.Write($"The EPUB view's browser process failed: {e.ProcessFailedKind}");
            if (!_closed && e.ProcessFailedKind == CoreWebView2ProcessFailedKind.RenderProcessExited)
            {
                Problem?.Invoke("The page view stopped unexpectedly and was restarted.");
                _web.Source = new Uri($"{Origin}/reader/reader.html");
            }
        };
        web.NavigationCompleted += (_, e) =>
        {
            if (!e.IsSuccess && !_closed)
            {
                AppLog.Write($"The EPUB reader page did not load: {e.WebErrorStatus} ({e.HttpStatusCode})");
                Problem?.Invoke("The page view could not start.");
            }
        };
        web.WebMessageReceived += OnMessage;
        App.Current.Theme.Changed += SendStyle;
        App.Current.Accent.Changed += SendStyle;
        // Also raised when a contrast theme is turned on or off.
        ActualThemeChanged += OnActualThemeChanged;
        _web.Source = new Uri($"{Origin}/reader/reader.html");
    }

    private static bool IsOurs(Uri uri) => uri.Scheme == "https" && uri.Host.Equals(Host, StringComparison.OrdinalIgnoreCase);

    private static bool IsReaderPage(string uri) =>
        Uri.TryCreate(uri, UriKind.Absolute, out var parsed) && IsOurs(parsed) && parsed.AbsolutePath == "/reader/reader.html";

    // ------------------------------------------------------------------
    // Requests

    private async void OnResourceRequested(CoreWebView2 sender, CoreWebView2WebResourceRequestedEventArgs e)
    {
        var environment = _environment!;
        if (!Uri.TryCreate(e.Request.Uri, UriKind.Absolute, out var uri) || !IsOurs(uri))
        {
            e.Response = environment.CreateWebResourceResponse(null, 403, "Forbidden", "");
            return;
        }
        string path = uri.AbsolutePath;
        if (path.StartsWith("/reader/", StringComparison.Ordinal))
        {
            string name = path["/reader/".Length..];
            if (ReaderAsset(name) is { } asset)
            {
                e.Response = Respond(asset, MediaType(name),
                    "Content-Security-Policy: default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:; frame-src 'self'");
                return;
            }
        }
        else if (path.StartsWith(_bookPrefix, StringComparison.Ordinal))
        {
            var deferral = e.GetDeferral();
            try
            {
                string inner = Uri.UnescapeDataString(path[_bookPrefix.Length..]);
                var resource = await Task.Run(() => _core.ReadResource(_book.BookId, inner));
                string type = uri.Query.Contains("as=html", StringComparison.Ordinal) ? "text/html" : resource.MediaType;
                // Belt and braces with the frame's sandbox: book documents run no scripts.
                e.Response = _closed ? null : Respond(resource.Data.ToByteArray(), type,
                    "Content-Security-Policy: default-src 'self' data:; script-src 'none'; object-src 'none'; style-src 'self' 'unsafe-inline' data:");
            }
            catch (Exception ex)
            {
                // Not only the core's errors: once the view has closed, answering can fail too,
                // and this handler is async void, so nothing may escape it.
                AppLog.Write($"{uri.AbsolutePath} could not be read from {_book.Path}: {ex.Message}");
                NotFound(e, environment);
            }
            finally
            {
                try
                {
                    deferral.Complete();
                }
                catch (Exception ex) when (ex is COMException or ObjectDisposedException)
                {
                }
            }
            return;
        }
        e.Response = environment.CreateWebResourceResponse(null, 404, "Not Found", "");
    }

    private void NotFound(CoreWebView2WebResourceRequestedEventArgs e, CoreWebView2Environment environment)
    {
        if (_closed)
        {
            return;
        }
        try
        {
            e.Response = environment.CreateWebResourceResponse(null, 404, "Not Found", "");
        }
        catch (Exception ex) when (ex is COMException or ObjectDisposedException)
        {
        }
    }

    private CoreWebView2WebResourceResponse Respond(byte[] bytes, string mediaType, string policy)
    {
        var stream = new MemoryStream(bytes, writable: false).AsRandomAccessStream();
        return _environment!.CreateWebResourceResponse(stream, 200, "OK", $"Content-Type: {mediaType}\r\n{policy}\r\nX-Content-Type-Options: nosniff");
    }

    private static byte[]? ReaderAsset(string name)
    {
        if (name is not ("reader.html" or "reader.js" or "reader.css"))
        {
            return null;
        }
        using var stream = Assembly.GetExecutingAssembly().GetManifestResourceStream($"reader/{name}");
        if (stream is null)
        {
            return null;
        }
        using var copy = new MemoryStream();
        stream.CopyTo(copy);
        return copy.ToArray();
    }

    private static string MediaType(string name) => Path.GetExtension(name) switch
    {
        ".html" => "text/html; charset=utf-8",
        ".js" => "text/javascript; charset=utf-8",
        ".css" => "text/css; charset=utf-8",
        _ => "application/octet-stream",
    };

    // ------------------------------------------------------------------
    // Messages

    private void OnMessage(CoreWebView2 sender, CoreWebView2WebMessageReceivedEventArgs e)
    {
        if (_closed || !IsReaderPage(e.Source))
        {
            return;
        }
        JsonNode? message;
        try
        {
            message = JsonNode.Parse(e.WebMessageAsJson);
        }
        catch (JsonException)
        {
            return;
        }
        switch ((string?)message?["type"])
        {
            case "ready":
                SendOpen();
                break;
            case "position":
                _index = Math.Clamp((int?)message["index"] ?? 0, 0, Math.Max(0, _book.Spine.Count - 1));
                _page = Math.Max(0, (int?)message["page"] ?? 0);
                _pageCount = Math.Max(1, (int?)message["pageCount"] ?? 1);
                _fraction = Math.Clamp((double?)message["fraction"] ?? 0, 0, 1);
                _shown = true;
                PlaceChanged?.Invoke();
                break;
            case "key":
                if (KeyFromCode((string?)message["code"], (string?)message["key"]) is { } key)
                {
                    KeyPressed?.Invoke(key, (bool?)message["ctrl"] ?? false, (bool?)message["shift"] ?? false, (bool?)message["alt"] ?? false);
                }
                break;
            case "zoom":
                Zoom((int?)message["direction"] ?? 0);
                break;
            case "external":
                OpenExternal((string?)message["url"]);
                break;
            case "matches":
                MatchesCounted?.Invoke((int?)message["index"] ?? -1, (int?)message["count"] ?? 0);
                break;
            case "failed":
                Problem?.Invoke((string?)message["message"] ?? "Part of the book could not be shown.");
                break;
        }
    }

    private static async void OpenExternal(string? url)
    {
        if (Uri.TryCreate(url, UriKind.Absolute, out var uri) && uri.Scheme is "http" or "https" or "mailto")
        {
            try
            {
                await Launcher.LaunchUriAsync(uri);
            }
            catch (Exception e) when (e is COMException or UnauthorizedAccessException)
            {
                AppLog.Write($"A link could not be opened: {e.Message}");
            }
        }
    }

    private void Post(JsonObject message)
    {
        if (!_closed && _web.CoreWebView2 is { } web)
        {
            web.PostWebMessageAsJson(message.ToJsonString());
        }
    }

    private void SendOpen()
    {
        var chapters = new JsonArray();
        foreach (var item in _book.Spine)
        {
            string url = Origin + _bookPrefix + string.Join('/', item.Path.Split('/').Select(Uri.EscapeDataString));
            chapters.Add(new JsonObject { ["url"] = url, ["size"] = item.Size });
        }
        // After a restart of the page view, carry on from where the reader was.
        var place = Position;
        Post(new JsonObject
        {
            ["type"] = "open",
            ["chapters"] = chapters,
            ["index"] = (int)(place?.Index ?? 0),
            ["target"] = new JsonObject { ["fraction"] = place?.Fraction ?? 0 },
            ["style"] = ReadingStyle(),
        });
    }

    private JsonObject ReadingStyle()
    {
        var settings = App.Current.Settings;
        var theme = App.Current.Theme.Resolved;
        var resources = Application.Current.Resources;
        string text, link, selection, selectionText, background;
        if (_accessibility.HighContrast)
        {
            background = Hex((Color)resources["SystemColorWindowColor"]);
            text = Hex((Color)resources["SystemColorWindowTextColor"]);
            link = Hex((Color)resources["SystemColorHotlightColor"]);
            selection = Hex((Color)resources["SystemColorHighlightColor"]);
            selectionText = Hex((Color)resources["SystemColorHighlightTextColor"]);
        }
        else
        {
            background = Hex(WindowColor());
            text = Hex((Color)JupiterTheme.Find("JupiterPrimaryTextColor", theme));
            // The accent shade WinUI uses for link text on this theme's background.
            link = Hex((Color)resources[theme == ElementTheme.Light ? "SystemAccentColorDark2" : "SystemAccentColorLight2"]);
            selection = Hex((Color)JupiterTheme.Find("JupiterSelectedColor", theme));
            selectionText = text;
        }
        return new JsonObject
        {
            ["fontSize"] = settings.TextSize,
            ["lineHeight"] = LineHeight,
            ["fontFamily"] = settings.Font switch
            {
                "serif" => "Georgia, 'Times New Roman', serif",
                "sans" => "'Segoe UI Variable Text', 'Segoe UI', sans-serif",
                _ => "",
            },
            ["spread"] = settings.TwoPages,
            ["background"] = background,
            ["text"] = text,
            ["link"] = link,
            ["selection"] = selection,
            ["selectionText"] = selectionText,
            // Search matches, marked in the accent as on PDF pages.
            ["accent"] = _accessibility.HighContrast ? selection : Hex(App.Current.Accent.Current),
        };
    }

    /// <summary>The page behind the book is the window itself.</summary>
    private static Color WindowColor() => (Color)JupiterTheme.Find("JupiterWindowColor", App.Current.Theme.Resolved);

    private static string Hex(Color c) => $"#{c.R:X2}{c.G:X2}{c.B:X2}";

    /// <summary>Applies changed reading settings, theme or accent to the open book.</summary>
    public void SendStyle()
    {
        _web.DefaultBackgroundColor = WindowColor();
        Post(new JsonObject { ["type"] = "style", ["style"] = ReadingStyle() });
    }

    private void OnActualThemeChanged(FrameworkElement sender, object args) => SendStyle();

    private static VirtualKey? KeyFromCode(string? code, string? key)
    {
        if (code is null)
        {
            return null;
        }
        if (code.Length == 4 && code.StartsWith("Key", StringComparison.Ordinal) && code[3] is >= 'A' and <= 'Z')
        {
            return VirtualKey.A + (code[3] - 'A');
        }
        if (code.Length == 6 && code.StartsWith("Digit", StringComparison.Ordinal) && char.IsAsciiDigit(code[5]))
        {
            return VirtualKey.Number0 + (code[5] - '0');
        }
        if (code.Length == 7 && code.StartsWith("Numpad", StringComparison.Ordinal) && char.IsAsciiDigit(code[6]))
        {
            return VirtualKey.NumberPad0 + (code[6] - '0');
        }
        if (code.Length is 2 or 3 && code[0] == 'F' && int.TryParse(code[1..], out int f) && f is >= 1 and <= 12)
        {
            return VirtualKey.F1 + (f - 1);
        }
        return code switch
        {
            "ArrowLeft" => VirtualKey.Left,
            "ArrowRight" => VirtualKey.Right,
            "ArrowUp" => VirtualKey.Up,
            "ArrowDown" => VirtualKey.Down,
            "PageUp" => VirtualKey.PageUp,
            "PageDown" => VirtualKey.PageDown,
            "Home" => VirtualKey.Home,
            "End" => VirtualKey.End,
            "Space" => VirtualKey.Space,
            "Escape" => VirtualKey.Escape,
            "Tab" => VirtualKey.Tab,
            "NumpadAdd" => VirtualKey.Add,
            "NumpadSubtract" => VirtualKey.Subtract,
            "Equal" => (VirtualKey)187,
            "Minus" => (VirtualKey)189,
            "Comma" => (VirtualKey)188,
            _ => key == " " ? VirtualKey.Space : null,
        };
    }

    // ------------------------------------------------------------------
    // Commands

    public void Navigate(Navigation navigation)
    {
        int last = _book.Spine.Count - 1;
        switch (navigation)
        {
            case Navigation.NextPage or Navigation.ScreenDown or Navigation.LineDown:
                Post(new JsonObject { ["type"] = "next" });
                break;
            case Navigation.PreviousPage or Navigation.ScreenUp or Navigation.LineUp:
                Post(new JsonObject { ["type"] = "prev" });
                break;
            case Navigation.NextChapter when _index < last:
                Go(_index + 1, new JsonObject { ["fraction"] = 0 });
                break;
            case Navigation.PreviousChapter:
                // To the start of this section, or from its start to the previous one.
                Go(_page > 0 || _index == 0 ? _index : _index - 1, new JsonObject { ["fraction"] = 0 });
                break;
            case Navigation.Start:
                Go(0, new JsonObject { ["fraction"] = 0 });
                break;
            case Navigation.End:
                Go(last, new JsonObject { ["atEnd"] = true });
                break;
        }
    }

    private void Go(int index, JsonObject target) =>
        Post(new JsonObject { ["type"] = "goto", ["index"] = index, ["target"] = target });

    public void GoTo(TocEntry entry)
    {
        if (entry.HasTarget && entry.Index < _book.Spine.Count)
        {
            Go((int)entry.Index, entry.Fragment.Length > 0 ? new JsonObject { ["fragment"] = entry.Fragment } : new JsonObject { ["fraction"] = 0 });
        }
    }

    /// <summary>
    /// Marks every match of a search in the documents shown from now on, or
    /// (with null) removes the marks. The page finds matches by the core's
    /// rule, so <see cref="ShowMatch"/> can name one by its ordinal.
    /// </summary>
    public void SetSearch(string? query, bool matchCase, bool wholeWord) =>
        Post(new JsonObject { ["type"] = "search", ["query"] = query, ["matchCase"] = matchCase, ["wholeWord"] = wholeWord });

    /// <summary>Opens the document at <paramref name="index"/> at the page of its match number <paramref name="ordinal"/>.</summary>
    public void ShowMatch(int index, int ordinal)
    {
        if (index >= 0 && index < _book.Spine.Count)
        {
            Post(new JsonObject { ["type"] = "find", ["index"] = index, ["ordinal"] = ordinal });
        }
    }

    public void Zoom(int direction)
    {
        var settings = App.Current.Settings;
        int i = Array.IndexOf(AppSettings.TextSizes, settings.TextSize);
        int next = Math.Clamp(i + Math.Sign(direction), 0, AppSettings.TextSizes.Length - 1);
        SetTextSize(AppSettings.TextSizes[next]);
    }

    public void ResetZoom() => SetTextSize(AppSettings.DefaultTextSize);

    private void SetTextSize(int size)
    {
        var settings = App.Current.Settings;
        if (settings.TextSize == size)
        {
            return;
        }
        settings.TextSize = size;
        settings.Save();
        SendStyle();
        PlaceChanged?.Invoke();
    }

    public void FocusReader() => _web.Focus(FocusState.Programmatic);

    /// <summary>The text selected in the book, or empty.</summary>
    public async Task<string> SelectedTextAsync()
    {
        if (_closed || _web.CoreWebView2 is not { } web)
        {
            return "";
        }
        string json = await web.ExecuteScriptAsync("window.folioSelectedText ? window.folioSelectedText() : ''");
        try
        {
            return JsonSerializer.Deserialize<string>(json) ?? "";
        }
        catch (JsonException)
        {
            return "";
        }
    }

    public void Close()
    {
        if (_closed)
        {
            return;
        }
        _closed = true;
        App.Current.Theme.Changed -= SendStyle;
        App.Current.Accent.Changed -= SendStyle;
        ActualThemeChanged -= OnActualThemeChanged;
        _web.Close();
    }
}
