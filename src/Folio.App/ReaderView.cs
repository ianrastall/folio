using Jupiter.Folio.Interop.Messages;

namespace Jupiter.Folio.App;

public enum Navigation
{
    NextPage,
    PreviousPage,
    NextChapter,
    PreviousChapter,
    Start,
    End,
    LineDown,
    LineUp,
    ScreenDown,
    ScreenUp,
}

/// <summary>What the PDF and EPUB views have in common, for the main window.</summary>
public interface IReaderView
{
    /// <summary>Raised on the UI thread whenever the reader's place changes.</summary>
    event Action? PlaceChanged;

    /// <summary>Raised on the UI thread with a message when part of the book cannot be shown.</summary>
    event Action<string>? Problem;

    /// <summary>The place to save, or null before the book is first shown.</summary>
    Position? Position { get; }

    /// <summary>"Page 12 of 340", for the status bar.</summary>
    string Location { get; }

    /// <summary>The PDF page or EPUB spine index being read, for the Contents pane.</summary>
    int CurrentIndex { get; }

    void Navigate(Navigation navigation);

    void GoTo(TocEntry entry);

    bool CanZoomIn { get; }

    bool CanZoomOut { get; }

    void Zoom(int direction);

    void ResetZoom();

    void FocusReader();

    /// <summary>Stops all work; the view is not used again.</summary>
    void Close();
}
