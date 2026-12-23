# Catalog paths on Unix and Windows

## Native spelling is the storage contract

The scanner stores absolute paths in the platform's native spelling. Windows paths may use a drive (`C:\Music\…`), a network share (`\\nas\music\…`), or the verbatim forms returned by canonicalization (`\\?\C:\Music\…`, `\\?\UNC\nas\music\…`). Roots, exclusions and file paths retain those strings when saved and loaded.

Do not replace backslashes with slashes in stored absolute paths. In particular, a verbatim Windows path must keep its backslashes when passed to the filesystem or an external tool. The existing scanner and filesystem consumers already preserve that spelling; no new storage format or path-key migration is required.

## Catalog string operations

Persistent paths must be exactly representable as UTF-8. Roots that fail this contract are refused; directory entries that fail it are reported with escaped native spelling and skipped rather than converted lossily to a different identity. Only regular files are opened as audio. Symbolic links are followed only when explicitly enabled, with deterministic native ordering of aliases and loop detection. Existing catalog entries beneath unreadable watched paths are retained, including a watched drive that is temporarily unavailable, while other roots continue to scan.

CLI folder filters, root exclusions and root removals apply the same lossless path contract, including the canonical target of a symbolic-link alias. They refuse an unrepresentable target before changing the catalog.

When a scan stores audio under a followed directory link, shared CLI filters can select the indexed entries from the link or the physical folder. The resulting scope uses the catalogue's original path spellings.

Scan admission of declared unavailable roots inspects raw parent components before canonicalization. A path through a file or an unknown missing ancestor cannot use `..` to borrow the identity of an existing final target. Valid parents of existing directories and resolved aliases remain supported. Relative paths resolve their base separately from the raw tail, including Windows drive-relative and root-relative bases; the tail is not lexically flattened by `absolute` or verbatim-path joining. These guards preserve identity admission, not race-proof filesystem confinement.

The scanner uses the same bounded resolver when applying saved exclusions. A path such as `Excluded\..\Other\track.flac` is checked against its resolved folder. An absent ancestor before `..` cannot identify an excluded folder.

`text::file_name`, `text::folder` and `text::is_under` recognize native separators, including Windows drive, UNC and verbatim paths when tested on Unix. Verbatim paths accept only backslash separators. Ordinary Windows paths accept both separators. On Unix, backslashes inside a POSIX file name remain literal characters.

Folder membership checks require a component boundary: `C:\Music-backup` is not inside `C:\Music`. Drive roots retain their separator. A bare drive name such as `C:` cannot select `C:\` or its children, and the rooted spelling cannot select the bare drive name. The same distinction applies to verbatim paths. These are lexical helpers, not filesystem identity checks: they do not resolve symlinks, fold case, remove `..`, or equate ordinary and verbatim prefixes. CLI scopes and watched roots are canonicalized before comparison, as is the copy destination guard.

Catalogue-only M3U resolution on Windows first uses the exact indexed path. When it cannot find that spelling, it can match ordinary drive or UNC paths to their verbatim equivalents with the same case and unchanged components. The fallback requires a unique track, rejects aliases for names that would change outside the verbatim namespace, and never opens an entry.

`text::relative_under` produces `/`-separated **relative output only**, for exported playlists and copy plans. The source path stays native. Filesystem paths and copy destinations are compared as `Path` values in tests, not by their rendered separator choice.

This fixes folder filtering, album edition separation, disc-folder folding, sidecar lookup, relative playlists and copy-tree planning without rewriting track references, exclusions or imported analysis paths.

## Existing catalogs

An older Windows scan could give every release an empty folder because the helpers recognized only `/`. Run `aede scan` again with the corrected executable to rebuild album grouping; unchanged audio files can still use the incremental scan cache. Keep the existing data folder, especially `user.json` and `sources.json`.

Track references keep their exact keys. Previously malformed **release** references with an empty folder cannot safely identify an edition after the albums are split. Their annotations remain stored and waiting, rather than being guessed onto an album or deleted. No automatic reattachment of these ambiguous legacy references is provided.

## Verification and release status

Regression tests exercise drive, UNC and verbatim paths, edition/disc grouping, folder boundaries, playlist output, copy protection and personal-data round trips. Native filesystem and CLI tests previously ignored specifically for the separator bug are enabled again on Windows; the copy fixture uses a legal Windows filename while retaining the Unix test of `?` sanitization.

Tests of Windows-shaped strings on macOS do not establish native Windows compatibility. The Windows CI job now validates real scanning, sidecars and copying. The release matrix includes Windows x64; each archive requires native Windows tests to pass before it can be attached to a draft release. Local CLI delegation and `aede cancel` still use Unix sockets and remain unavailable on Windows; that transport limitation is separate from catalog paths.
