using Jupiter.UI;
using Microsoft.UI.Xaml;

namespace Jupiter.Folio.App;

/// <summary>What the command line asked for.</summary>
/// <param name="DataDirectory">Development and tests: a data folder in place of %LOCALAPPDATA%\folio.</param>
/// <param name="OpenPath">A book to open at startup: the first argument that is not an option.</param>
public sealed record StartupOptions(string? DataDirectory, string? OpenPath)
{
    public static StartupOptions Parse(string[] args)
    {
        string? data = null, open = null;
        for (int i = 0; i < args.Length; i++)
        {
            switch (args[i])
            {
                case "--data" when i + 1 < args.Length: data = args[++i]; break;
                default: open ??= args[i]; break;
            }
        }
        return new StartupOptions(data, open);
    }
}

public partial class App : Application
{
    private MainWindow? _window;

    public App()
    {
        InitializeComponent();
        // Positions are saved as the reader moves, so carrying on after an
        // unexpected error in an event handler loses nothing; ending would.
        UnhandledException += (_, e) =>
        {
            AppLog.Write($"Unhandled exception: {e.Exception}");
            e.Handled = true;
        };
        TaskScheduler.UnobservedTaskException += (_, e) =>
        {
            AppLog.Write($"Unobserved task exception: {e.Exception}");
            e.SetObserved();
        };
    }

    public static new App Current => (App)Application.Current;

    public static StartupOptions Options { get; } = StartupOptions.Parse(Environment.GetCommandLineArgs()[1..]);

    /// <summary>Settings, the library and the reader's browser cache.</summary>
    public static string DataDirectory { get; } = Options.DataDirectory ?? Path.Combine(
        Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "folio");

    public AppSettings Settings { get; private set; } = null!;

    public AccentService Accent { get; private set; } = null!;

    public ThemeService Theme { get; private set; } = null!;

    protected override void OnLaunched(LaunchActivatedEventArgs args)
    {
        Directory.CreateDirectory(DataDirectory);
        AppLog.Open(DataDirectory);
        Settings = AppSettings.Load(DataDirectory);
        Accent = new AccentService(Settings);
        Theme = new ThemeService(Settings);
        _window = new MainWindow(Options);
        _window.Activate();
        Program.ListenForOpenRequests(_window);
    }
}
