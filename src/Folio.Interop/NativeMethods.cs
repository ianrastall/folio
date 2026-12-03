using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

// The app directory only (and System32 for the OS): a stray copy elsewhere on the system is never loaded.
[assembly: DefaultDllImportSearchPaths(DllImportSearchPath.AssemblyDirectory | DllImportSearchPath.System32)]
[assembly: DisableRuntimeMarshalling]

namespace Jupiter.Folio.Interop;

/// <summary>Declarations for the Rust C ABI in core/ffi (ABI version 1).</summary>
internal static unsafe partial class NativeMethods
{
    private const string Library = "folio_ffi";

    public const uint AbiVersion = 1;

    [LibraryImport(Library)]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    public static partial uint folio_abi_version();

    [LibraryImport(Library)]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    public static partial NativeStatus folio_create(byte* config, nuint configLength, out CoreSafeHandle core, out ResultSafeHandle error);

    [LibraryImport(Library)]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    public static partial NativeStatus folio_call(CoreSafeHandle core, byte* request, nuint requestLength, out ResultSafeHandle result);

    [LibraryImport(Library)]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    public static partial NativeStatus folio_render_page(
        CoreSafeHandle core, ulong bookId, uint page, uint width, uint height, out BitmapSafeHandle bitmap, out ResultSafeHandle error);

    [LibraryImport(Library)]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    public static partial NativeStatus folio_render_region(
        CoreSafeHandle core, ulong bookId, uint page, float left, float top, float right, float bottom,
        uint width, uint height, out BitmapSafeHandle bitmap, out ResultSafeHandle error);

    [LibraryImport(Library)]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    public static partial NativeStatus folio_bitmap_data(
        BitmapSafeHandle bitmap, out byte* pixels, out nuint length, out uint width, out uint height, out uint stride);

    [LibraryImport(Library)]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    public static partial void folio_bitmap_free(nint bitmap);

    [LibraryImport(Library)]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    public static partial NativeStatus folio_result_bytes(ResultSafeHandle result, out byte* bytes, out nuint length);

    [LibraryImport(Library)]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    public static partial void folio_result_free(nint result);

    [LibraryImport(Library)]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    public static partial void folio_destroy(nint core);
}

/// <summary>Transport-level outcomes of an ABI call. Domain failures arrive as Response.error.</summary>
public enum NativeStatus
{
    Ok = 0,
    InvalidArgument = 1,
    MalformedRequest = 2,
    Panic = 3,
    Unusable = 4,
    CreateFailed = 5,
}

internal sealed class CoreSafeHandle() : SafeHandle(nint.Zero, ownsHandle: true)
{
    public override bool IsInvalid => handle == nint.Zero;

    // The handle's reference count keeps this from running while any call is
    // still inside the native core.
    protected override bool ReleaseHandle()
    {
        NativeMethods.folio_destroy(handle);
        return true;
    }
}

internal sealed class ResultSafeHandle() : SafeHandle(nint.Zero, ownsHandle: true)
{
    public override bool IsInvalid => handle == nint.Zero;

    protected override bool ReleaseHandle()
    {
        NativeMethods.folio_result_free(handle);
        return true;
    }

    /// <summary>Copies the result bytes into managed memory before the handle is freed.</summary>
    public unsafe byte[] CopyBytes()
    {
        var status = NativeMethods.folio_result_bytes(this, out var ptr, out var length);
        if (status != NativeStatus.Ok)
        {
            throw new FolioCoreException($"Reading a result from the Folio core failed ({status}).");
        }
        if (length > int.MaxValue)
        {
            throw new FolioCoreException("A result from the Folio core was too large.");
        }
        return length == 0 ? [] : new ReadOnlySpan<byte>(ptr, checked((int)length)).ToArray();
    }
}

internal sealed class BitmapSafeHandle() : SafeHandle(nint.Zero, ownsHandle: true)
{
    public override bool IsInvalid => handle == nint.Zero;

    protected override bool ReleaseHandle()
    {
        NativeMethods.folio_bitmap_free(handle);
        return true;
    }
}
