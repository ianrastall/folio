using System.IO.Enumeration;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;
using Jupiter.Folio.Interop;
using Jupiter.Folio.Interop.Messages;

namespace Jupiter.Folio.App;

internal sealed record BrowseFolderFilter(string? Extension, string AnyWords, string SpecificString, string? Edition = null);

internal sealed record BrowseFolderMatches(IReadOnlyList<string> Paths, int Count);

internal sealed record BrowseCopyGroup(string Key, string Title, IReadOnlyList<string> Paths);

/// <summary>A snapshot of readable filenames in one folder scope. Building it never opens book files.</summary>
internal sealed partial class BrowseFolderIndex
{
    private readonly List<string> _paths;
    private readonly Dictionary<string, CatalogMatch> _catalog = new(StringComparer.OrdinalIgnoreCase);

    private BrowseFolderIndex(List<string> paths, string[] extensions, int unreadableFolders)
    {
        _paths = paths;
        Extensions = extensions;
        UnreadableFolders = unreadableFolders;
    }

    public IReadOnlyList<string> Extensions { get; }
    public int UnreadableFolders { get; }
    public int Count => _paths.Count;

    public CatalogMatch? CatalogMatch(string path) => _catalog.GetValueOrDefault(path);

    public string[] CatalogEditions => _catalog.Values.Select(book => book.Edition)
        .Distinct(StringComparer.Ordinal).Order(StringComparer.OrdinalIgnoreCase).ToArray();

    public void MatchCatalog(FolioCore core, CancellationToken cancellation)
    {
        foreach (string[] batch in _paths.Chunk(256))
        {
            cancellation.ThrowIfCancellationRequested();
            // Catalog lookup can use the filename without a scan or copy suffix.
            // Keep the on-disk paths as the keys even when several share that title.
            var originals = batch.ToLookup(CatalogPath, StringComparer.OrdinalIgnoreCase);
            foreach (CatalogMatch book in core.MatchCatalog(originals.Select(group => group.Key)))
            {
                foreach (string path in originals[book.Path])
                {
                    var match = book.Clone();
                    match.Path = path;
                    _catalog.Add(path, match);
                }
            }
        }
    }

    public static BrowseFolderIndex ScanWatched(IReadOnlyList<string> folders, bool recursive, IReadOnlySet<string> readable,
        CancellationToken cancellation)
    {
        var paths = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var extensions = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        int unreadable = 0;
        foreach (string folder in folders)
        {
            cancellation.ThrowIfCancellationRequested();
            try
            {
                var index = Scan(folder, recursive, readable, cancellation);
                paths.UnionWith(index._paths);
                extensions.UnionWith(index.Extensions);
                unreadable += index.UnreadableFolders;
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                unreadable++;
            }
        }
        return new BrowseFolderIndex([.. paths], extensions.Order(StringComparer.OrdinalIgnoreCase).ToArray(), unreadable);
    }

    public static BrowseFolderIndex Scan(string folder, bool recursive, IReadOnlySet<string> readable, CancellationToken cancellation)
    {
        var paths = new List<string>();
        var extensions = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        var pending = new Stack<DirectoryInfo>();
        var root = new DirectoryInfo(folder);
        int unreadable = 0;
        pending.Push(root);
        while (pending.TryPop(out var directory))
        {
            cancellation.ThrowIfCancellationRequested();
            try
            {
                foreach (var entry in directory.EnumerateFileSystemInfos())
                {
                    cancellation.ThrowIfCancellationRequested();
                    if (entry is DirectoryInfo child)
                    {
                        // Junctions can loop back into the search or point outside the selected tree.
                        if (recursive && (child.Attributes & FileAttributes.ReparsePoint) == 0)
                        {
                            pending.Push(child);
                        }
                    }
                    else if (readable.Contains(entry.Extension))
                    {
                        paths.Add(entry.FullName);
                        extensions.Add(entry.Extension.ToLowerInvariant());
                    }
                }
            }
            catch (Exception e) when (directory != root && e is (IOException or UnauthorizedAccessException))
            {
                unreadable++;
            }
        }
        cancellation.ThrowIfCancellationRequested();
        return new BrowseFolderIndex(paths, extensions.Order(StringComparer.OrdinalIgnoreCase).ToArray(), unreadable);
    }

    public BrowseFolderIndex WithFileChange(string source, string? destination, CancellationToken cancellation)
    {
        var paths = new List<string>(_paths.Count);
        var extensions = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        void Add(string path)
        {
            paths.Add(path);
            extensions.Add(Path.GetExtension(path).ToLowerInvariant());
        }
        foreach (string path in _paths)
        {
            cancellation.ThrowIfCancellationRequested();
            if (!string.Equals(path, source, StringComparison.OrdinalIgnoreCase)
                && !string.Equals(path, destination, StringComparison.OrdinalIgnoreCase))
            {
                Add(path);
            }
        }
        if (destination is not null)
        {
            Add(destination);
        }
        return new BrowseFolderIndex(paths, extensions.Order(StringComparer.OrdinalIgnoreCase).ToArray(), UnreadableFolders);
    }

    public static bool InScope(string folder, string path, bool recursive)
    {
        string relative = Path.GetRelativePath(folder, path);
        return !Path.IsPathRooted(relative) && relative != ".."
            && !relative.StartsWith($"..{Path.DirectorySeparatorChar}", StringComparison.Ordinal)
            && (recursive || !relative.Contains(Path.DirectorySeparatorChar));
    }

    public BrowseFolderMatches Find(BrowseFolderFilter filter, int limit, CancellationToken cancellation, IReadOnlySet<string>? hidden = null)
    {
        // Keep just the first books in natural order while still counting every match.
        var first = new PriorityQueue<string, string>(Comparer<string>.Create((a, b) => ComparePaths(b, a)));
        int count = 0;
        foreach (string path in MatchingPaths(filter, cancellation, hidden))
        {
            count++;
            if (first.Count < limit)
            {
                first.Enqueue(path, path);
            }
            else if (first.TryPeek(out _, out var last) && ComparePaths(path, last) < 0)
            {
                first.DequeueEnqueue(path, path);
            }
        }
        var matches = new string[first.Count];
        for (int i = matches.Length - 1; i >= 0; i--)
        {
            matches[i] = first.Dequeue();
        }
        return new BrowseFolderMatches(matches, count);
    }

    public IReadOnlyList<BrowseCopyGroup> FindCopyGroups(BrowseFolderFilter filter, CancellationToken cancellation,
        IReadOnlySet<string>? hidden = null)
    {
        var groups = new Dictionary<string, (string Title, List<string> Paths)>(StringComparer.OrdinalIgnoreCase);
        foreach (string path in MatchingPaths(filter, cancellation, hidden))
        {
            string title = CopyStem(path);
            string nameKey = WordSeparators().Replace(title.Replace("'", "").Replace("’", ""), " ").Trim();
            if (nameKey.ToLowerInvariant() is "" or "cover" or "folder" or "readme" or "index")
            {
                continue;
            }
            string key = $"file:{nameKey}";
            if (_catalog.TryGetValue(path, out var matched))
            {
                title = $"{matched.Title} · {matched.Edition}";
                key = $"catalog:{matched.Title}\t{matched.Edition}\t{matched.BookType}";
            }
            if (!groups.TryGetValue(key, out var group))
            {
                group = (title, []);
                groups.Add(key, group);
            }
            group.Paths.Add(path);
        }

        var results = new List<BrowseCopyGroup>();
        foreach (var (key, group) in groups)
        {
            cancellation.ThrowIfCancellationRequested();
            if (group.Paths.Count > 1)
            {
                group.Paths.Sort(ComparePaths);
                string title = _catalog.ContainsKey(group.Paths[0]) ? group.Title : CopyStem(group.Paths[0]);
                results.Add(new BrowseCopyGroup(key, title, group.Paths));
            }
        }
        results.Sort((a, b) =>
        {
            int order = ComparePaths(a.Title, b.Title);
            return order == 0 ? StringComparer.OrdinalIgnoreCase.Compare(a.Key, b.Key) : order;
        });
        return results;
    }

    private static string CatalogPath(string path)
    {
        string stem = CopyStem(path);
        return stem == Path.GetFileNameWithoutExtension(path)
            ? path : Path.Combine(Path.GetDirectoryName(path) ?? "", stem + Path.GetExtension(path));
    }

    private static string CopyStem(string path)
    {
        string stem = Path.GetFileNameWithoutExtension(path);
        while (CopySuffix().Match(stem) is { Success: true, Index: > 0 } suffix)
        {
            stem = stem[..suffix.Index].TrimEnd(' ', '_', '.', '-');
        }
        return stem;
    }

    // Keep years, volume numbers and edition labels. Only strip explicit copy or scan labels.
    [GeneratedRegex(@"(?:\s*[-_]\s*copy(?:\s*\(\d+\))?|\s*[\[(]\s*(?:copy(?:\s+\d+)?|ocr|scan(?:ned)?|retail|digital|\d+\s*dpi)\s*[\])])$",
        RegexOptions.IgnoreCase | RegexOptions.CultureInvariant)]
    private static partial Regex CopySuffix();

    [GeneratedRegex(@"[^\p{L}\p{N}]+")]
    private static partial Regex WordSeparators();

    private IEnumerable<string> MatchingPaths(BrowseFolderFilter filter, CancellationToken cancellation, IReadOnlySet<string>? hidden)
    {
        var words = filter.AnyWords.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries);
        string specific = filter.SpecificString.Trim();
        bool wildcard = specific.Contains('*') || specific.Contains('?');
        foreach (string path in _paths)
        {
            cancellation.ThrowIfCancellationRequested();
            if (hidden?.Contains(path) == true)
            {
                continue;
            }
            var name = Path.GetFileName(path.AsSpan());
            if (filter.Extension is { } extension && !Path.GetExtension(name).Equals(extension, StringComparison.OrdinalIgnoreCase))
            {
                continue;
            }
            if (filter.Edition is { } edition && (!_catalog.TryGetValue(path, out var book)
                || (edition.Length > 0 && book.Edition != edition)))
            {
                continue;
            }
            bool matchesSpecific = wildcard
                ? FileSystemName.MatchesSimpleExpression(specific, name, ignoreCase: true)
                : name.Contains(specific, StringComparison.OrdinalIgnoreCase);
            if (!matchesSpecific || !MatchesAnyWord(name, words))
            {
                continue;
            }
            yield return path;
        }
        cancellation.ThrowIfCancellationRequested();
    }

    private static bool MatchesAnyWord(ReadOnlySpan<char> name, string[] words)
    {
        foreach (string word in words)
        {
            if (name.Contains(word, StringComparison.OrdinalIgnoreCase))
            {
                return true;
            }
        }
        return words.Length == 0;
    }

    internal static int ComparePaths(string a, string b)
    {
        int order = StrCmpLogicalW(a, b);
        return order == 0 ? StringComparer.Ordinal.Compare(a, b) : order;
    }

    [LibraryImport("shlwapi.dll", StringMarshalling = StringMarshalling.Utf16)]
    private static partial int StrCmpLogicalW(string a, string b);
}
