# scan — Read watched music folders into the local catalog

Scan reads supported audio files recursively, derives the graph from their tags and saves a catalog in the data directory. The first scan needs at least one readable music folder. Subsequent scans without an argument reuse watched folders. A folder supplied later is added, not substituted.

A folder explicitly named under a hidden directory stays watched even when an ancestor folder is already watched and skips hidden entries during ordinary scans.

The hidden-entry policy also applies to cached entries and unavailability reports. A hidden subtree outside the scan scope is skipped without an unavailability warning. An explicitly watched hidden folder still contributes its visible files.

An explicitly selected child folder can still be scanned when an ancestor cannot be listed. A complete listing of that child determines whether its files have been removed. Entries in unreadable neighbouring folders remain preserved.

The normal scan reuses unchanged files. --full rereads metadata but keeps the watched roots. --replace requires at least one named folder and keeps only those supplied in this invocation, so give all folders you intend to retain. Excluded roots remain excluded. An unplugged watched drive is reported and its previous entries are preserved while other roots are scanned. Newly supplied unavailable folders are refused; deliberately removing a root removes its entries.

A named folder containing `..` is resolved through its actual ancestors. A missing ancestor or a regular file before `..` makes the selection fail before the scan saves anything.

A scan keeps a previous cover attachment if it cannot check that image and finds no replacement in the same folder. This applies even when the audio is readable. A confirmed removal clears the attachment.

A scan that follows symbolic links also preserves previously indexed tracks on a declared unavailable volume outside the watched tree. This includes a missing mountpoint below a followed link.

When several aliases reach the same external folder, the scan keeps cached entries under their previous names for a declared unavailable volume, even if another alias is walked first.

With `--follow-symlinks`, a link to a FlacCompagnon JSON report is eligible for import. Several links to the same report count as one import, and a read error is reported at the first matching path in scan order.

When the host explicitly declares an alias unavailable, a scan retains cached entries under both the declared and resolved paths within the selected roots. This also applies when that scan skips symbolic links.

Adding a parent folder keeps an explicitly watched child when the parent scan cannot reach it, including an unavailable child or one behind a directory link that the ordinary walk skips.

A child declared unavailable by the host keeps its own watched entry even when its mountpoint is accessible. An ordinary file occupying that mountpoint is skipped while the declaration is active, including when a followed link leads to its parent folder.

The summary reports scanned files, albums, artists and parse issues. A successful scan is an index, not an audio integrity verdict. Imported FlacCompagnon reports beside the scanned folders are attached to matching files; changed files invalidate stale conclusions. Audio and tags are never rewritten.

A newly catalogued path records its first scan date when the clock supplies a usable value. Later scans retain that date. Missing dates and legacy zero timestamps remain unknown when browsing albums by addition date.

The terminal summary counts the reports read during the scan separately from the analyses in the resulting catalogue, which include retained results from earlier imports.

A catalogue format newer than the running Aède release is refused before scanning, including in `--dry-run`, `--full` and `--replace` mode. Use a release that supports the saved format.

Both a scan and its preview read the saved artist filing rules. An unreadable personal document stops the scan with an error naming the document.

Aède prepares the replacement catalogue before publishing the scan's independent conclusions. If preparation fails, for example because a SQLite reader holds the WAL session open, the previous conclusions stay in place. The catalogue and conclusions remain separate files.

When a title tag is absent, the filename supplies the title. A leading track number is recognised when one to three digits stand alone or are followed by whitespace, a hyphen, a dot or an underscore. `01 - Intro.flac` becomes `Intro`. `100gecs.flac` and `2024 - Retrospective.flac` keep their numeric prefixes. Explicit tags keep their priority.

For track and album titles, the first nonblank value takes precedence, including when the raw tags come from the cache. `doctor` reports a missing title when the filename provides the display title. For track and disc positions, the first valid number takes precedence over filename or folder inference. A value that only declares a total cannot hide a valid position later in the same tag.

For each track, the scan checks all values of the original date in order before falling back to the date tag. The first value in the preferred field with a usable year wins. Audio members inside disc images use their own tags. The normal catalogue rebuild applies both this date rule and filename inference even when file metadata is reused.

For APE tracks indexed from CUE, a usable `REM DATE` takes precedence. When the sheet supplies no usable year, Aède checks the APE’s original date and then its date tag, including for the album’s decade in `stats`.

If an APE becomes temporarily unreadable while a readable CUE sheet is being checked, the scan reports the failure and keeps the previous tracks for the same sheet when the audio snapshot collected earlier in the scan still matches the catalogue.

A year must appear as a complete four-digit number or at the start of a compact year-first date such as `195908` or `19590817`. A longer number such as a Unix timestamp cannot supply an accidental year from its middle.

When several tracks share a MusicBrainz recording ID, the recording keeps the first known ISRC in scan order, including when the first track supplies none. A work with a MusicBrainz ID takes its first explicit title from the corresponding work tag. In a medley, a title in one position applies to that work only. A regular scan rebuilds these fields from retained tags.

Blank recording identifiers in retained tags leave a track with its local recording identity unless a later value in the same tag supplies an identifier. Blank label names and identifiers still occupy their original slots. A blank name creates no label, and a blank identifier leaves its paired label unidentified until a usable identifier is available.

Work titles and identifiers preserve blank and repeated slots so later entries keep their original pairing. ID3 text in UTF‑16 keeps the byte order declared at the start of the frame when later strings omit a byte-order marker. Use `scan --full` to refresh metadata read before these corrections.

Albums with different titles made entirely of signs, such as `!!!` and `???`, stay separate even with the same album artist and folder. An ordinary scan splits albums that were previously merged this way and keeps the former reference attached to the title that the old catalogue displayed.

Files read again, including files reintroduced into an existing catalogue, recover retained native integrity verdicts and acoustic fingerprints when their recorded path, size and complete modification timestamp still match. Imported analyses retain their reconciled paths and measurement-date priority.

When previous programme facts are available, fingerprint recovery also checks their durations and image-member identities. A metadata refresh that changes these facts cannot restore an obsolete fingerprint from the separate conclusions store, including with `--full`. Unchanged-byte integrity verdicts retain their separate byte-identity rule.

Adjacent lyrics accept `.lrc` suffixes without regard to ASCII case, retaining the actual walked filename even when audio metadata is reused. If several suffix spellings coexist, the exact lowercase filename takes precedence; otherwise native sorted path order decides.

The scan updates or removes a lyrics attachment when it can check the sidecar, even if the corresponding audio is temporarily unavailable. When the walk cannot check a previously attached sidecar, its path stays in the catalogue until it can be checked.

The scan report and `--dry-run` also list changes to indexed source metadata, including attached lyrics and album cover paths, refreshed audio tags and APE CUE selections, when the audio file stamp stays the same.

Exact cover names such as `cover.jpg`, `folder.png` and `front.jpg` take priority over longer names such as `cover-back.jpg`. A regular scan updates the selected cover using cached audio metadata.

The live folder-cover check and the default scan select regular image files. A scan that explicitly follows symbolic links can also select linked covers.

For multi-disc releases, a scan can update or remove a cover in a readable disc folder even while another disc is unavailable. A cached cover in an unavailable folder can still be retained.

The embedded artwork indicator counts image data stored in the file. The scan skips link-only picture entries and unreadable or empty picture comments. Use `scan --full` to refresh artwork indicators stored by earlier scans.

An MP4 movie header with an undefined duration or an unsupported version leaves its duration unknown. Accessible MP4 metadata from older scans is refreshed automatically.

An MP4 without a usable audio sample description has an unknown codec. The first regular scan after this correction rereads cached MP4 entries marked AAC, including entries inside disc images.

MPEG audio imports the ID3v2.4 mood field as `mood`. An ordinary scan rereads older MPEG entries once to pick up this field. [ID3v2.4 frame specification](https://mutagen-specs.readthedocs.io/en/latest/id3/id3v2.4.0-frames.html)

ID3 user-defined text fields need a nonblank description. Unnamed fields are ignored in full. Use `scan --full` to refresh tags already cached by an older reader.

## APE programmes with CUE sheets

A regular UTF-8 CUE sheet beside a single stereo 16-bit 44.1 kHz APE programme gives that source distinct catalogue tracks. `FILE` names the APE by its exact basename. `INDEX 01` determines each start and the next track or the end of the source determines its end. Disc and track titles and performers come from the sheet, along with album date and genre when supplied. Sheets for other formats and sheets with multiple `FILE` entries are skipped before validating their track metadata. Invalid or ambiguous APE sheets leave the physical file indexed and appear in the scan diagnostics when recognized.

An incremental scan picks up added, changed and removed sheets. Each track has a stable source reference and a relative PCM clock. Native playback seeks directly in the original APE. For these intervals, automatic album loudness preparation leaves the level unchanged until selection-scoped measurement is supported. Path-only M3U and individual original-file exports cannot represent an interval. Only catalogues with CUE selections use catalogue format 4. They require a compatible Aède engine.

Tracks without a title are displayed as `Track N`. Record labels inherited from the APE retain their corresponding MusicBrainz label identifiers, including when some labels have no identifier.

The validated CUE track number determines the catalogue placement, including when retained track tags omit the number or disagree with the sheet. Raw tags remain available as read from the source.

When the CUE omits the album performer, Aède inherits the APE's album artists, falling back to the APE's track artists. Multiple artists keep their separate credits. A track-level `PERFORMER` takes precedence for that track.

If a previously indexed sheet is temporarily unreadable, the scan reports the failure and keeps its existing track selections while the APE source stamp matches and no replacement sheet is available. This also applies when traversal cannot reach the sheet. A complete later scan can confirm its removal.

CUE indexing checks the current APE size and complete modification timestamp when available. It reports an APE changed during indexing instead of attaching track boundaries from a different file version.

With `--follow-symlinks`, a linked CUE beside the APE is also eligible. The `FILE` entry still names the APE beside the link. Playback rechecks that name and the indexed boundaries.

Native FLAC requires a complete initial STREAMINFO block and a terminated metadata chain. AIFF and AIFC require a complete common chunk. Use `scan --full` to check files already present in an older catalogue against these rules.

An estimated bitrate that does not fit the catalogue field is left unknown. Use `scan --full` to refresh old estimates.

Recognized analysis reports that cannot be read or imported appear among the per-path errors. The scan continues using the remaining audio and reports.

## Concert films

A concert film is one track. With `experimental-ac3`, an administrator can list an eligible Matroska, MP4 or M4V film by chapter from a client that supports `film_chapters_v1`. The next scan applies the choice. Its ratings, notes and playlists stay with the long track and return with it if the choice is taken back. A film whose chapters can no longer be read stays one track, and the scan reports why. See [film chapters](../design/film-chapters.md).

## Blu-ray folders

A decrypted disc folder containing `BDMV` becomes one album. Each playlist that lasts at least a minute gives its chapters as tracks. Menus, loops, repeated programmes and the `BACKUP` copy are left out. When a disc holds several programmes, each one takes its own disc number.

Discs do not usually name their chapters or performers, and Aède does not guess them: tracks are shown as `Track N`, the album takes the name of the folder that contains `BDMV`, and the artist stays unknown. A cover image in that folder is used for the album. A closing chapter mark in the last five seconds is a navigation point, so its audio stays with the preceding track.

Playback uses the first stereo linear PCM stream, or the first PCM stream when none is stereo. A programme that only carries AC-3, TrueHD or DTS appears in the scan diagnostics with the names of the codecs found. Aède does not decrypt discs. Clips are read in place and never modified.

Chapters play and seek at exact sample positions. If a clip or playlist changes, playback refuses the old selection until the next scan. A clip changed without its playlist needs `scan --full`. Path-only M3U and individual original-file exports cannot represent a chapter. Catalogues with disc chapters use catalogue format 5 and require a compatible Aède engine.

## Syntax and arguments

```text
aede scan [folder…]
```

Zero or more existing music-folder paths; --replace requires at least one. Quote a path containing spaces.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--dry-run` | Show added, changed, removed and unreadable paths without saving catalog, roots or personal data. Metadata may be read to prepare the result. |
| `--json / -j` | Produce a structured change report for either a preview or a published scan. |
| `--full` | Bypass unchanged-file metadata reuse and reread tags; keep watched roots and existing separate stores. |
| `--threads N` | Number of worker threads. A positive integer fixes the count; 0 selects an automatic count. Plain copying defaults to one worker. |
| `--replace` | Keep only the watched folders explicitly supplied in this scan; at least one is required. Existing exclusions remain. |
| `--follow-symlinks` | During scan, follow symbolic links to files/folders. Without this flag, links are not followed. |
| `--include-hidden` | Include files and folders whose names are hidden during scan; they are skipped by default. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede scan "$HOME/Music"
aede scan "/Volumes/Archive musicale"
aede scan
aede scan --full
aede scan --dry-run --json
```

## Result and errors

Output describes the selected operation or catalog data. Read any per-item warnings and retained-work summary; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

## Related reading

[roots](roots.md), [check](check.md), [analyze](analyze.md).

Detailed existing guide: [library.md](../library.md).

An inaccessible subtree retains its previously indexed entries, including with --full, and reports the access failure. Precise modification timestamps are used when supplied by the filesystem; older catalogs lacking the precision are reread once. Unavailable or pre-1970 timestamps cannot establish unchanged bytes and are reread on each scan; they cannot reattach cached conclusions merely through the unsigned fallback zero. An exact epoch timestamp with explicit precision remains usable. Retained conclusions are not erased by this read-time refusal. JSON contains dry_run, roots, added, changed, removed, unreadable and counts; preserved counts retained entries from inaccessible paths.

Only regular files are opened, so a special file with an audio extension cannot block the scan. Paths that cannot be represented as UTF-8 are reported and skipped; non-UTF-8 roots are refused. With --follow-symlinks, aliases are selected in deterministic native path order. When a file disappears after discovery or changes during metadata reading, the scan reports it as temporarily unreadable and preserves its cached entry. A subsequent complete listing can confirm its removal.

The fallback metadata reader for formats such as APE and WavPack uses the open audio file. Temporary read errors preserve previous catalogue entries. Unknown signatures and confirmed truncation keep their existing format-error handling.
