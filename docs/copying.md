# Copying: Taking Your CDthèque on the Road

`aede copy` writes a separate player/card/drive destination while leaving library originals untouched. It preserves the source tree relative to watched roots. For example, a file under a watched `Music` root at `Music/Artist/Album/01.flac` is copied under the destination's `Artist/Album/01.flac`; it is not automatically reorganized from tags.

```sh
aede copy /Volumes/Player --dry-run
aede copy /Volumes/Player --query "loved" --verify
aede copy /Volumes/Card --collection Road --verify
```

The destination base folder must already exist. `--query` uses the [query grammar](querying.md), and `--collection` reevaluates a saved query. Choose one; without either, the whole catalog is selected. Bare `loved` can inherit an album/artist favorite; a rating criterion must use the level where you wrote it, for example `album.rating:>=4`.

## Packing the Liner Notes and Artwork

| `--extras` | Content |
| --- | --- |
| `none` | Audio only; artwork already embedded inside an unconverted file remains inside it |
| `cover` (default) | The cover identified by the catalog for each selected release |
| `images` | Images beside the selected audio |
| `all` | Other companion files, such as logs, cue sheets and reports |

The default cover selection avoids automatically copying every large spectrogram or booklet image. The selected catalog cover is more precise than a generic image-extension filter.

## Navigating Fragile Filesystems

Destination name restrictions depend on the filesystem and mount. Aède probes the destination and can adapt forbidden characters, trailing names and reserved device names. `--safe-names` forces adaptation; `--raw-names` keeps original characters and may fail on a restrictive destination. Collision counters can still distinguish otherwise equivalent names. Those two options are incompatible.

Portable adaptation recognizes reserved device words before the first dot, including multiple or long suffixes (`CON.foo.bar` becomes `CON_.foo.bar`). Shortening at a Unicode boundary also rechecks newly exposed trailing spaces/dots and bare reserved words, while keeping the conservative 255-byte component limit and recognized extensions.

Reserved device spellings also include `COM¹`, `COM²`, `COM³`, `LPT¹`, `LPT²` and `LPT³`, following [Windows naming conventions](https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file). Safe adaptation protects them before extensions and after shortening, without treating other superscript digits or longer ordinary names as devices. Destination playlists use the adapted paths.

Adapted names are listed. Files and folders share conservative matching keys that fold case, common composed/decomposed accents and punctuation. Deterministic counters distinguish collisions rather than merging source folders or selected tracks. A real transfer also tests the planned namespace in an isolated directory on the destination; aliases outside those matching rules or unsupported names are refused before changing real outputs.

Image-member exports retain the same directory separation as ordinary files. Distinct images keep their internal albums separate even when they share the same filename or internal folder names. An image and a real `<image>.files` folder also keep separate output directories while sharing their actual parent folder.

`--dry-run` creates no probe or temporary output. Without an explicit name option it conservatively plans adapted names; pass `--safe-names` or `--raw-names` to use the same explicit policy for both preview and transfer.

## Ensuring It Arrives Intact

A new file is written in an exclusively created private temporary directory beside its destination, then published. Pre-existing temporary filenames cannot redirect an output. Symbolic links in destination files or subfolders are refused; choose an ordinary destination tree. Plain copies matching the current source’s nonzero size are skipped without a content comparison. If a copy needs to be written and its source size has changed since the catalogue was built, run `aede scan` before retrying. Converted outputs already present and nonempty are also skipped. Size/existence is a resume heuristic, not proof of identity.

Without `--replace`, a different-size plain output or an empty converted output is preserved and reported, rather than repaired silently. Publication of new files is atomic and refuses a destination created by another writer. This requires filesystem hard links; a real run checks that capability before transfers that need it. FAT/exFAT destinations and some NAS shares lack it and require an intentional `--replace`, which permits replacing existing files as well as publishing new ones. An existing-only resume does not need this publication capability. These checks do not protect against a process concurrently replacing ancestor directories.

Audio sources and requested companions must be ordinary local files; stale catalog entries pointing to a FIFO or device are refused even in a preview. Encoding uses canonical local input paths, so a filename cannot be interpreted as an FFmpeg protocol. Direct conversion calls use isolated publication too and cannot truncate a source through a linked destination.

`--verify` rereads **newly written** plain files and compares their bytes with the source using bounded buffers, after the applicable flush. Skipped existing files are not reread with that flag. `--verify-existing` compares existing plain outputs with their source before skipping them. A mismatch preserves the existing destination and reports an error; `--replace --verify` explicitly refreshes it.

For converted outputs, `--verify-existing` produces a fresh temporary encode using the current recipe and compares its bytes with the existing output. A different encoder version or nondeterministic metadata can produce different bytes despite equivalent audio; a mismatch requires an explicit replacement. This mode needs temporary space and the applicable encoder; native DSD-to-WAV comparison needs no FFmpeg.

The operating system may serve the read-back from cache; it is not proof of durable media contents or a substitute for a later independent read. Copy verification is distinct from [container-integrity checking](integrity.md).

## What Aède Refuses to Do

- Create a missing base destination: an unplugged player must not become a new internal-disk folder. Aède creates needed subfolders only inside an existing destination.
- Use a destination inside, equal to, or above a watched root: both overlap directions are refused after path canonicalization, including a path reached through a symbolic link.
- Continue with an empty selection, conflicting selection/name options or invalid quality/format settings.
- Begin a transfer whose planned space requirement exceeds the available space; conversion sizes remain estimates, so the disk can still fill during work.

Both recorded root paths and their current resolved locations remain protected. Moving a watched folder behind a symbolic link does not make its contents a valid copy destination. An unavailable root retains the protection of its recorded path without blocking a separate external destination.

The space estimate counts pending writes, excludes skipped files, and includes temporary encodes needed by `--verify-existing`. Failures while enumerating requested sidecars are reported and prevent the transfer; an unreadable folder is never treated as an empty folder.

The final report counts written, already-present and failed files. Failures return an error after retaining completed work. Repeating a command can resume skipped work; `--replace` intentionally writes it again.

The failure table displays source paths and error reasons literally, including text that resembles application ANSI styles. Disabling colour removes application styles without erasing characters from a filename or encoder message. This does not change failure status, resume rules or retained destination bytes.

## Transcoding on the Way Out

```sh
aede copy /Volumes/Phone --compress opus --quality 128k
aede copy /Volumes/Phone --compress mp3 --quality V0 --query "loved"
```

Targets: `mp3`, `opus`, `aac` in M4A, `vorbis` in Ogg, `flac`, `wav`. MP3 accepts `V0`–`V9`, Vorbis `q0`–`q10` (case-insensitive), and both accept supported bitrates such as `192k`; AAC and Opus accept bitrates only. Values are validated for the selected encoder. Lossless `flac`/`wav` refuse quality settings. WAV encoding preserves known integer depth or floating-point precision; unknown or unsupported precision is refused. Files already in the target audio format remain unchanged even when their extension is an alias. A quality option without `--compress` is also refused.

Only sources identified as lossless are encoded. Already-lossy files are copied unchanged even if their codec differs from the requested target. MP3-to-Opus therefore remains a copied MP3; MP3-to-FLAC does not invent lossless quality.

Floating-point PCM can be preserved in WAV. Conversion to FLAC is refused for floating-point sources, including during preview: FLAC stores integer samples and would quantize them.

Except for the explicit filtered DSD profile below, conversion to a lossless target requires known source PCM precision; an unknown depth is refused before encoding rather than silently quantized. Explicit conversion to a lossy target remains available. Integer sources above 24 bits require FFmpeg's 32-bit FLAC encoding support; an incapable encoder is refused. Newly encoded lossless files are checked for preserved precision, sample rate and channel count before publication, even without `--verify`.

Floating-point WavPack sources have no advertised integer PCM precision, so their FLAC/WAV conversion is refused. The same refusal applies when the first audio block's representation cannot be established within 64 WavPack block headers. Copying the source unchanged or choosing an explicit lossy target remains available.

FFmpeg must be installed for actual conversions except native DSD-to-WAV export. A resume that only skips existing nonempty converted outputs does not need the encoder; `--replace`, `--verify-existing` or a missing converted output does. Conversion workers use an automatic parallel count by default, while a plain copy defaults to one worker; `--threads N` can override it. A conversion dry-run plans the work without encoding.

Encoder diagnostics are drained completely while only a bounded tail is retained, so repeated errors from a corrupt source do not accumulate in memory. Failed encodes leave any previous destination file intact.

For ordinary PCM conversions, metadata is carried where the destination container and FFmpeg support it, from both container-level and first-audio-stream tags (including Ogg-FLAC comments). Container-level values take precedence when both supply the same key. Embedded cover handling is supported by the selected MP3/AAC/FLAC paths, while WAV/Vorbis/Opus conversion has image limitations. WAV's metadata mapping is limited; do not assume every original credit/custom tag is preserved. Sidecar artwork remains selectable independently.

Before conversion, sizes are estimates. With `--verify`, Aède's own parsers check the newly encoded result's readable duration and compare it with source duration when available, using the implementation's tolerance. Integer or floating PCM/WAV and FLAC shorter than one millisecond receive bounded native decoding to distinguish real samples from empty audio when the duration rounds down to zero. This catches incomplete output; it is not a full decoded sample comparison or proof of audible transparency.

### A Final Note on Data Philosophy

Converted destination files may receive tags copied by the encoder; library originals never do. An exported derivative and the source archive have different roles. Keep originals backed up separately.

For every option, argument and beginner example, use the [copy command reference](cli/copy.md). For a recovery bundle of catalog/personal data, use [backup](cli/backup.md), which does not contain the music.

## Playlists that follow the exported files

Bulk copies omit the local owner's unchecked tracks with the same retained-annotation precedence as [playlist generation](cli/playlist.md). Original audio, saved notes and other owners' choices are unchanged.

`--playlists` adds an `aede-selection.m3u8` playlist in selection order, with paths relative to the destination. If a companion already reserves that name, a deterministic suffix keeps both distinct. With `--extras all`, copied UTF-8 M3U/M3U8 companions are remapped to the adapted filenames and converted extensions. References outside the selected audio, including remote URLs, are omitted and counted. Original playlists remain untouched. A differing existing destination playlist is preserved and reported unless `--replace` is supplied.

Each source M3U/M3U8 companion must be a regular UTF-8 file no larger than 16 MiB, the same input limit used by CLI playback. Oversized or unreadable input refuses preparation explicitly; it is not silently skipped.

Comparing a generated or remapped playlist with an existing destination, or verifying its newly written text, uses a fixed-size buffer. An unrelated large destination is not loaded wholly into memory. Only exact text is skipped; a mismatch still preserves the destination unless --replace was requested.

Relative entries beginning with whitespace, `#` or `file:` receive an explicit `./` prefix so playlist readers preserve the literal filename instead of trimming it or reading a comment. Audio names, source playlists, order and repeated occurrences are unchanged.

Known-relative entries that resemble an absolute Windows path, such as a native `C:` folder producing `C:/01.flac`, also receive `./`. Album/artist playlist generation and copied companion output use this rule; genuine absolute Windows, UNC and verbatim paths retain their original spelling. Regenerate existing playlists to update older ambiguous entries.

```sh
aede copy /Volumes/Player --collection Road --compress mp3 --quality V0 --playlists --verify
aede copy /Volumes/Player --collection Road --verify-existing
```

## Desktop original export

Phémios can retrieve selected originals from a local or remote Aède before using this same copy/conversion engine for a portable destination. The bearer-session API advertises `original_exports` in `/api/v1/status`. `POST /api/me/v1/exports/plan` accepts an explicit `references` array of 1–200 distinct track references, with no query parameters. An optional `format` selects `original` or a supported conversion target; other unsupported JSON fields remain refused. It returns version 1, the scan epoch, watched roots and per-track portable relative path components, byte size and an opaque source stamp. It does not create a server-side export or modify the catalogue. The additive `export_conversion_plans` capability advertises `output_components` / `output_key`: projected destination names for each isolated staged file, using the core codec-aware conversion and portable-name rules. Original `components`, sizes and stamps still identify downloaded inputs. Lossy originals keep their format; clients must reject output file/file and file/directory collisions across batches rather than silently replacing them.

The additive `export_track_visibility` capability admits an optional `omit_hidden: true` field on that plan. Ordered `items` then exclude the requesting owner's unchecked tracks; `omitted_references` identifies every skipped input. Clients validate that the two outputs form a complete partition, and refuse an all-omitted copy before writing. Phémios always uses this contract for bulk copies, including retained selections and conversions. Its subsequent original requests use `omit_hidden=true` too, so a later uncheck refuses that original and requires a refreshed preview. Omitting the option preserves the legacy direct-file export contract.

An original request with `omit_hidden=true` repeats its owner-selection check after source preparation and immediately before starting the response reader. An uncheck during preparation therefore refuses that original. This check precedes the blocking reader and its bounded queues; omission edits do not add a new interruption rule for an already admitted transfer. Session and parental-policy rechecks retain their existing streaming behavior.

`GET /api/me/v1/exports/original?ref=<track-reference>&stamp=<plan-stamp>` streams the exact catalogued file. A changed stamp/source is refused; normal source identity, byte-range and transfer-slot checks are shared with the original-media transport. The response is private, `no-store`, and creates neither history nor completion evidence. Both endpoints require a named user/administrator session; auditors, anonymous access and enabled parental policies are refused. Long responses recheck the exact bearer session and current parental policy while backpressured, independently of persistent Subsonic client-key authentication. They never expose a general filesystem-read route.

Bearer export confirmations share bounded account/policy read admission. Cancelling a response or timing out its confirmation does not free that admission until the queued filesystem worker actually exits; excess confirmations are refused instead of accumulating unbounded work.

The destination remains on the Phémios machine; an export request cannot ask Aède to write a client-supplied path. Updating only Phémios does not add this capability to an older running server: update/restart Aède too.

## Selected SACD and standalone DSD exports

Selected SACD catalogue tracks export individually as original-bit DFF, including native DST decompression. Explicit FLAC/WAV recipes convert each selection, or a standalone DSD source, to filtered signed PCM24 at 88.2 kHz with its named channels. WAV uses a native extensible RIFF writer with a 4 GiB ceiling; FLAC streams the same PCM to FFmpeg. This is DSD-to-PCM conversion, without playback gain, normalization or transport ramps; original DFF preserves DSD instead. Numbered filenames retain the selected title, without generated embedded tags. Destination playlists reference the actual output files. See [selection, publication and format contracts](design/sacd-catalogue.md).

For an explicitly admitted mounted-share acceptance, set `AEDE_TEST_COPY_MOUNT` to a disposable-test destination and run `cargo test -p aede-core explicit_replacement_works_on_a_requested_mount -- --ignored`. The test writes only within its own temporary directory, preserves a competing existing target in new-only mode, validates intentional replacement and an untouched sibling, then removes its directory. Ordinary source checks do not write to external mounts.
