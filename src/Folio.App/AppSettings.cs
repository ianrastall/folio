using System.Text.Json;
using System.Text.Json.Serialization;

namespace Jupiter.Folio.App;

/// <summary>
/// What the shell remembers: appearance, reading preferences and window
/// layout, in ui.json in the data folder. Books and reading positions belong
/// to the core's library.json, not to this file.
/// </summary>
public sealed class AppSettings : Jupiter.UI.IAccentPreferences, Jupiter.UI.IThemePreferences
{
    public const int CurrentVersion = 1;
    public static readonly int[] TextSizes = [12, 14, 16, 18, 20, 22, 24, 28, 32, 36];
    public const int DefaultTextSize = 16;
    public static readonly string[] Fonts = ["book", "serif", "sans"];

    private string _file = "";

    public int Version { get; set; }

    public string? Theme { get; set; }

    public bool UseCustomAccent { get; set; }

    public string? CustomAccent { get; set; }

    /// <summary>EPUB text size in pixels at 100% display scale.</summary>
    public int TextSize { get; set; } = DefaultTextSize;

    /// <summary>"book" keeps the book's own fonts; "serif" and "sans" replace them.</summary>
    public string Font { get; set; } = "book";

    /// <summary>EPUB: two pages side by side when the window is wide enough.</summary>
    public bool TwoPages { get; set; } = true;

    public bool ReopenLastBook { get; set; } = true;

    /// <summary>Pages that are pictures are read by OCR as they are shown.</summary>
    public bool ReadScannedText { get; set; } = true;

    /// <summary>The page Browse shows from each book: "3", "10" or "random".</summary>
    public string BrowseSample { get; set; } = "10";

    /// <summary>The shared Browse zoom, from 100% to 400% or native pixels.</summary>
    public string BrowseZoom { get; set; } = "1";

    /// <summary>Folders saved for recursive Browse searches.</summary>
    public List<string> WatchFolders { get; set; } = [];

    /// <summary>The file type last exported to ("md", "txt" or "docx"), offered first next time.</summary>
    public string ExportType { get; set; } = "md";

    /// <summary>Before 0.11: the one book open when Folio last closed. Read once into OpenBooks.</summary>
    [JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)]
    public string? LastBook { get; set; }

    /// <summary>The books open in tabs, in tab order, kept up to date as tabs open and close.</summary>
    public List<string> OpenBooks { get; set; } = [];

    /// <summary>The book in the selected tab, or null.</summary>
    public string? ActiveBook { get; set; }

    public bool ContentsPaneVisible { get; set; } = true;

    public double ContentsPaneWidth { get; set; } = 320;

    public int WindowX { get; set; } = int.MinValue;

    public int WindowY { get; set; } = int.MinValue;

    public int WindowWidth { get; set; }

    public int WindowHeight { get; set; }

    public bool WindowMaximized { get; set; }

    public static AppSettings Load(string directory)
    {
        string file = Path.Combine(directory, "ui.json");
        AppSettings settings = new();
        try
        {
            if (File.Exists(file))
            {
                settings = JsonSerializer.Deserialize(File.ReadAllText(file), SettingsJson.Default.AppSettings) ?? new();
            }
        }
        catch (Exception e) when (e is IOException or JsonException or UnauthorizedAccessException)
        {
            AppLog.Write($"Settings could not be read and the defaults are in use: {e.Message}");
            settings = new();
        }
        settings._file = file;
        settings.Version = CurrentVersion;
        if (!TextSizes.Contains(settings.TextSize))
        {
            settings.TextSize = DefaultTextSize;
        }
        if (!Fonts.Contains(settings.Font))
        {
            settings.Font = "book";
        }
        settings.ContentsPaneWidth = Math.Clamp(settings.ContentsPaneWidth, 240, 800);
        settings.OpenBooks ??= [];
        settings.WatchFolders = (settings.WatchFolders ?? [])
            .Where(path => !string.IsNullOrWhiteSpace(path) && Path.IsPathFullyQualified(path))
            .Distinct(StringComparer.OrdinalIgnoreCase).ToList();
        if (settings.LastBook is { } last)
        {
            if (settings.OpenBooks.Count == 0)
            {
                settings.OpenBooks.Add(last);
                settings.ActiveBook = last;
            }
            settings.LastBook = null;
        }
        return settings;
    }

    /// <summary>Writes through a temporary file, so a failed write leaves the old settings whole.</summary>
    public void Save()
    {
        try
        {
            Directory.CreateDirectory(Path.GetDirectoryName(_file)!);
            string temporary = _file + ".tmp";
            File.WriteAllText(temporary, JsonSerializer.Serialize(this, SettingsJson.Default.AppSettings));
            File.Move(temporary, _file, overwrite: true);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException)
        {
            AppLog.Write($"Settings could not be saved: {e.Message}");
        }
    }
}

[JsonSourceGenerationOptions(WriteIndented = true)]
[JsonSerializable(typeof(AppSettings))]
internal sealed partial class SettingsJson : JsonSerializerContext;
