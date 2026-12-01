using System.IO.Pipes;
using System.Runtime.InteropServices;
using System.Security.Principal;
using Microsoft.UI.Dispatching;
using Microsoft.UI.Xaml;

namespace Jupiter.Folio.App;

public static partial class Program
{
    // One instance per data folder, so two processes never write the same
    // library. The installer checks the default folder's mutex to ask for
    // Folio to be closed first. A copy started with --data (development and
    // tests) is a separate instance and never hands its books to the
    // reader's own Folio.
    private static readonly string InstanceSuffix = App.Options.DataDirectory is { } data ? $".{StableHash(Path.GetFullPath(data))}" : "";

    private static readonly string InstanceMutexName = $@"Local\Folio.SingleInstance{InstanceSuffix}";

    /// <summary>The identity the taskbar groups and pins Folio under; the installer puts it on the Start shortcut.</summary>
    public const string AppUserModelId = "IanRastall.Folio";

    // Per user, so another account's Folio can never receive this one's paths.
    private static readonly string PipeName = $"Folio.Open.{WindowsIdentity.GetCurrent().User?.Value ?? "user"}{InstanceSuffix}";

    /// <summary>FNV-1a of the lower-cased path: the same folder always gives the same name.</summary>
    private static string StableHash(string text)
    {
        ulong hash = 0xcbf29ce484222325;
        foreach (char c in text.ToLowerInvariant())
        {
            hash = (hash ^ c) * 0x100000001b3;
        }
        return hash.ToString("x16", System.Globalization.CultureInfo.InvariantCulture);
    }

    [STAThread]
    public static int Main(string[] args)
    {
        using var instance = new Mutex(initiallyOwned: true, InstanceMutexName, out bool createdNew);
        if (!createdNew)
        {
            // A second launch (Start, or a book opened from Explorer) hands its
            // book to the running Folio and leaves.
            AllowSetForegroundWindow(AnyProcess);
            SendToRunningInstance(App.Options.OpenPath is { } path ? Path.GetFullPath(path) : "");
            return 0;
        }

        Marshal.ThrowExceptionForHR(SetCurrentProcessExplicitAppUserModelID(AppUserModelId));
        WinRT.ComWrappersSupport.InitializeComWrappers();
        Application.Start(callback =>
        {
            var context = new DispatcherQueueSynchronizationContext(DispatcherQueue.GetForCurrentThread());
            SynchronizationContext.SetSynchronizationContext(context);
            _ = new App();
        });
        GC.KeepAlive(instance);
        return 0;
    }

    private static void SendToRunningInstance(string path)
    {
        try
        {
            using var pipe = new NamedPipeClientStream(".", PipeName, PipeDirection.Out, PipeOptions.CurrentUserOnly);
            // A first launch with several books from Explorer starts one process per
            // book; the first may still be starting its window, so wait for it.
            pipe.Connect(15_000);
            using var writer = new StreamWriter(pipe);
            writer.Write(path);
        }
        catch (Exception e) when (e is IOException or TimeoutException or UnauthorizedAccessException)
        {
            // The running instance is starting or closing; nothing more can be done.
        }
    }

    /// <summary>Shows the window, and opens the book, each time a second launch sends one.</summary>
    internal static void ListenForOpenRequests(MainWindow window)
    {
        var dispatcher = window.DispatcherQueue;
        var thread = new Thread(() =>
        {
            while (true)
            {
                string text;
                try
                {
                    using var pipe = new NamedPipeServerStream(PipeName, PipeDirection.In, 1, PipeTransmissionMode.Byte, PipeOptions.CurrentUserOnly);
                    pipe.WaitForConnection();
                    using var reader = new StreamReader(pipe);
                    text = reader.ReadToEnd();
                }
                catch (Exception e) when (e is IOException or UnauthorizedAccessException)
                {
                    // An unhandled exception here would end Folio; wait and listen again.
                    AppLog.Write($"Books from other launches could not be received: {e.Message}");
                    Thread.Sleep(1000);
                    continue;
                }
                string? path = text.Length > 0 && text.Length < 32_768 ? text : null;
                if (!dispatcher.TryEnqueue(() => window.ShowAndOpen(path)))
                {
                    return;
                }
            }
        })
        { IsBackground = true, Name = "open-requests" };
        thread.Start();
    }

    private const uint AnyProcess = unchecked((uint)-1);

    [LibraryImport("shell32.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial int SetCurrentProcessExplicitAppUserModelID(string appId);

    [LibraryImport("user32.dll")]
    [return: MarshalAs(UnmanagedType.Bool)]
    private static partial bool AllowSetForegroundWindow(uint processId);
}
