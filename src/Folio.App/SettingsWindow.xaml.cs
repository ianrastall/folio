using Microsoft.UI.Windowing;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;
using Windows.Graphics;

namespace Jupiter.Folio.App;

/// <summary>Settings - Folio: one per app, non-modal, changes apply at once.</summary>
public sealed partial class SettingsWindow : Window
{
    private static readonly (string Value, string Label)[] FontChoices =
    [
        ("book", "The book's own fonts"),
        ("serif", "Serif"),
        ("sans", "Sans serif"),
    ];

    private readonly MainWindow _main;
    private readonly AppSettings _settings = App.Current.Settings;
    private bool _loading = true;
    private bool _closed;

    public SettingsWindow(MainWindow main)
    {
        _main = main;
        InitializeComponent();
        AppWindow.SetIcon(Path.Combine(AppContext.BaseDirectory, "Assets", "AppIcon.ico"));
        App.Current.Accent.Attach(Root);
        App.Current.Theme.Attach(this);
        AccentControl.Service = App.Current.Accent;
        ThemeControl.Service = App.Current.Theme;
        Closed += (_, _) =>
        {
            _closed = true;
            App.Current.Accent.Detach(Root);
            App.Current.Theme.Detach(this);
        };

        foreach (var (value, label) in FontChoices)
        {
            FontBox.Items.Add(new ComboBoxItem { Content = label, Tag = value });
        }
        FontBox.SelectedIndex = Math.Max(0, Array.FindIndex(FontChoices, c => c.Value == _settings.Font));
        foreach (int size in AppSettings.TextSizes)
        {
            TextSizeBox.Items.Add(new ComboBoxItem
            {
                Content = size == AppSettings.DefaultTextSize ? $"{size} px (default)" : $"{size} px",
                Tag = size,
            });
        }
        ShowTextSize();
        TwoPagesSwitch.IsOn = _settings.TwoPages;
        ReopenSwitch.IsOn = _settings.ReopenLastBook;
        ReadScannedSwitch.IsOn = _settings.ReadScannedText;
        ShowWatchFolders();
        _loading = false;

        // Standard 6.1: 720 × 720, minimum 560 × 480, centered on the main window's display.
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
            int width = Math.Min((int)(720 * scale), area.Width);
            int height = Math.Min((int)(720 * scale), area.Height);
            AppWindow.MoveAndResize(new RectInt32(area.X + (area.Width - width) / 2, area.Y + (area.Height - height) / 2, width, height));
            if (AppWindow.Presenter is OverlappedPresenter presenter)
            {
                presenter.PreferredMinimumWidth = (int)(560 * scale);
                presenter.PreferredMinimumHeight = (int)(480 * scale);
            }
        };
        Activated += (_, e) =>
        {
            // The text size can change from the main window's View menu while this is open.
            if (e.WindowActivationState != WindowActivationState.Deactivated)
            {
                ShowTextSize();
            }
        };
    }

    private void ShowWatchFolders(string? selected = null)
    {
        WatchFoldersBox.ItemsSource = _settings.WatchFolders.ToArray();
        WatchFoldersBox.SelectedIndex = _settings.WatchFolders.Count == 0
            ? -1 : Math.Max(0, _settings.WatchFolders.FindIndex(path => path.Equals(selected, StringComparison.OrdinalIgnoreCase)));
        RemoveWatchFolder.IsEnabled = WatchFoldersBox.SelectedItem is string;
    }

    private void OnWatchFolderSelected(object sender, SelectionChangedEventArgs e) =>
        RemoveWatchFolder.IsEnabled = WatchFoldersBox.SelectedItem is string;

    private async void OnAddWatchFolder(object sender, RoutedEventArgs e)
    {
        AddWatchFolder.IsEnabled = false;
        try
        {
            if (await _main.PickBrowseFolderAsync(AppWindow.Id, WatchFoldersBox.SelectedItem as string) is { } folder && !_closed)
            {
                folder = Path.TrimEndingDirectorySeparator(folder);
                if (!_settings.WatchFolders.Contains(folder, StringComparer.OrdinalIgnoreCase))
                {
                    _settings.WatchFolders.Add(folder);
                    _settings.Save();
                    _main.OnWatchFoldersChanged();
                }
                ShowWatchFolders(folder);
            }
        }
        finally
        {
            if (!_closed)
            {
                AddWatchFolder.IsEnabled = true;
            }
        }
    }

    private void OnRemoveWatchFolder(object sender, RoutedEventArgs e)
    {
        if (WatchFoldersBox.SelectedItem is string folder && _settings.WatchFolders.Remove(folder))
        {
            _settings.Save();
            ShowWatchFolders();
            _main.OnWatchFoldersChanged();
        }
    }

    private void ShowTextSize()
    {
        bool loading = _loading;
        _loading = true;
        TextSizeBox.SelectedIndex = Array.IndexOf(AppSettings.TextSizes, _settings.TextSize);
        _loading = loading;
    }

    private void OnFontChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_loading || FontBox.SelectedItem is not ComboBoxItem { Tag: string value })
        {
            return;
        }
        _settings.Font = value;
        _settings.Save();
        _main.OnReadingSettingsChanged();
    }

    private void OnTextSizeChanged(object sender, SelectionChangedEventArgs e)
    {
        if (_loading || TextSizeBox.SelectedItem is not ComboBoxItem { Tag: int size })
        {
            return;
        }
        _settings.TextSize = size;
        _settings.Save();
        _main.OnReadingSettingsChanged();
    }

    private void OnTwoPagesToggled(object sender, RoutedEventArgs e)
    {
        if (_loading)
        {
            return;
        }
        _settings.TwoPages = TwoPagesSwitch.IsOn;
        _settings.Save();
        _main.OnReadingSettingsChanged();
    }

    private void OnReadScannedToggled(object sender, RoutedEventArgs e)
    {
        if (_loading)
        {
            return;
        }
        _settings.ReadScannedText = ReadScannedSwitch.IsOn;
        _settings.Save();
        _main.OnOcrSettingChanged();
    }

    private void OnReopenToggled(object sender, RoutedEventArgs e)
    {
        if (_loading)
        {
            return;
        }
        _settings.ReopenLastBook = ReopenSwitch.IsOn;
        _settings.Save();
    }

    /// <summary>
    /// Settings > Apps > Default apps, at Folio's page: the installer lists
    /// Folio there (RegisteredApplications), with every type it reads.
    /// </summary>
    private async void OnDefaultApps(object sender, RoutedEventArgs e)
    {
        var uri = new Uri("ms-settings:defaultapps?registeredAppUser=Folio");
        if (!await Windows.System.Launcher.LaunchUriAsync(uri))
        {
            AppLog.Write("Windows Settings could not be opened at Default apps.");
        }
    }
}
