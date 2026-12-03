using System.Runtime.InteropServices;
using System.Runtime.Versioning;

namespace Jupiter.Folio.App;

[SupportedOSPlatform("windows")]
internal static partial class BrowseFileOperations
{
    public static void Move(string source, string destination)
    {
        RequireFile(source);
        File.Move(source, destination, overwrite: false);
        // Windows can leave the source behind after copying across volumes.
        if (Exists(source))
        {
            throw new IOException("The destination copy was created, but the original file is still in its folder.");
        }
    }

    public static Task RecycleAsync(string path, nint owner)
    {
        var completion = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        var worker = new Thread(() =>
        {
            try
            {
                Recycle(path, owner);
                completion.SetResult();
            }
            catch (Exception e)
            {
                completion.SetException(e);
            }
        }) { IsBackground = true, Name = "Folio Recycle Bin" };
        worker.SetApartmentState(ApartmentState.STA);
        worker.Start();
        return completion.Task;
    }

    private static void RequireFile(string path)
    {
        if ((File.GetAttributes(path) & FileAttributes.Directory) != 0)
        {
            throw new IOException("That path now points to a folder.");
        }
    }

    private static bool Exists(string path)
    {
        try
        {
            File.GetAttributes(path);
            return true;
        }
        catch (Exception e) when (e is FileNotFoundException or DirectoryNotFoundException)
        {
            return false;
        }
    }

    private static void Recycle(string path, nint owner)
    {
        RequireFile(path);
        Guid shellItem = new("43826D1E-E718-42EE-BC55-A1E261C37BFE");
        Marshal.ThrowExceptionForHR(SHCreateItemFromParsingName(path, 0, in shellItem, out nint item));
        try
        {
            var fileOperationClass = Type.GetTypeFromCLSID(new Guid("3AD05575-8857-4850-9277-11B85BDB8E09"), throwOnError: true)!;
            var operation = (IFileOperation)Activator.CreateInstance(fileOperationClass)!;
            try
            {
                const uint Silent = 0x0004, NoConfirmation = 0x0010, NoErrorUI = 0x0400, NoRecursion = 0x1000;
                const uint RecycleOnDelete = 0x00080000, EarlyFailure = 0x00100000;
                operation.SetOperationFlags(Silent | NoConfirmation | NoErrorUI | NoRecursion | RecycleOnDelete | EarlyFailure);
                if (owner != 0)
                {
                    operation.SetOwnerWindow(owner);
                }
                operation.DeleteItem(item, 0);
                operation.PerformOperations();
                operation.GetAnyOperationsAborted(out bool aborted);
                if (aborted || Exists(path))
                {
                    throw new IOException("Windows could not send this file to the Recycle Bin.");
                }
            }
            finally
            {
                Marshal.FinalReleaseComObject(operation);
            }
        }
        catch (COMException e)
        {
            throw new IOException("Windows could not send this file to the Recycle Bin.", e);
        }
        finally
        {
            Marshal.Release(item);
        }
    }

    [LibraryImport("shell32.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial int SHCreateItemFromParsingName(string path, nint bindContext, in Guid iid, out nint item);

    // Slots follow shobjidl_core.h. The unused methods keep the native vtable order.
    [ComImport, Guid("947AAB5F-0A5C-4C13-B4D6-4BF7836FC9F8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    private interface IFileOperation
    {
        void Advise(nint sink, out uint cookie);
        void Unadvise(uint cookie);
        void SetOperationFlags(uint flags);
        void SetProgressMessage([MarshalAs(UnmanagedType.LPWStr)] string message);
        void SetProgressDialog(nint dialog);
        void SetProperties(nint properties);
        void SetOwnerWindow(nint owner);
        void ApplyPropertiesToItem(nint item);
        void ApplyPropertiesToItems(nint items);
        void RenameItem(nint item, nint name, nint sink);
        void RenameItems(nint items, nint name);
        void MoveItem(nint item, nint folder, nint name, nint sink);
        void MoveItems(nint items, nint folder);
        void CopyItem(nint item, nint folder, nint name, nint sink);
        void CopyItems(nint items, nint folder);
        void DeleteItem(nint item, nint sink);
        void DeleteItems(nint items);
        void NewItem(nint folder, uint attributes, nint name, nint template, nint sink);
        void PerformOperations();
        void GetAnyOperationsAborted([MarshalAs(UnmanagedType.Bool)] out bool aborted);
    }
}
