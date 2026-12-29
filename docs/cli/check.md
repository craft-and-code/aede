# check — Verify the checksums stored in audio containers

check reads the checksums already carried by supported containers: FLAC frame CRC and Ogg page CRC for Vorbis/Opus. It detects damaged frames/pages covered by those checks. MP3, MP4, WAV and AIFF do not provide this check’s supported checksum, so “no checksum” is not “verified healthy”.

By default a stored verdict is reused when the file is still present and its size and modification time match the catalogue. A missing or changed file is listed as unverified, and this metadata check preserves its stored verdict. --full rereads everything in scope, useful after a suspected disk problem. An optional folder narrows catalogued files. Scan new or changed music before checking it.

When a folder was catalogued through a symbolic link, either the link or the physical folder can select its files.

Human cached-verdict, decode and unreadable-file tables show paths and external reasons literally, including text resembling ANSI styling. Aède keeps its own headings/styles; `--no-color` does not remove source characters. Decode JSON retains the exact original path/message values.

Container-check --threads values are validated even for an empty selection or one whose verdicts are all cached. Zero retains automatic worker selection; positive whole numbers request that many workers.

Full decoding with `--decode-test` processes one file at a time and refuses an explicit `--threads` option, including a valid numeric value.

Full decoding uses the catalogue snapshot without taking the data-directory writer lock or reading cached conclusions. An unreadable `conclusions.json` therefore leaves the full decode test available. The container checksum check still needs the conclusions store.

Each batch publishes its verdicts to `conclusions.json`. The JSON or SQLite catalogue keeps its current revision. Verdicts become stale when the source changes. This command is distinct from decoded FLAC MD5 verification or an audio-origin analysis performed through FlacCompagnon. It never repairs or overwrites a damaged file. Keep a separate backup of original music.

## Syntax and arguments

```text
aede check [folder…]
```

Zero or more folders containing catalogued audio. No argument covers the catalog.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--full` | Reread every selected file’s supported container checksum, including existing verdicts. |
| `--threads N` | Number of worker threads. A positive integer fixes the count; 0 or an omitted option uses the available processor parallelism, falling back to four workers if unavailable. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede check
aede check "$HOME/Music/Jazz" --full
aede check --threads 4
```

## Result and errors

Read the verdict report, including damaged/no-checksum/unreadable categories. The current check handler can finish with exit code 0 after reporting unreadable files or damaged verdicts: process success alone is not proof that every file is healthy. Invalid arguments and catalog/storage failures still return an error.

The complete supported stream must fit the current 2 GiB read limit: FLAC audio after metadata, or the entire Ogg file. Larger streams and files whose size changes during reading are reported as read errors without a new verdict. A partial read cannot produce an intact verdict. For an unchanged file, `--full` forces a new read under the current limit.

A failed recheck clears that file's previous verdict and leaves it eligible for another attempt. Other conclusions and files not yet attempted are preserved. Earlier versions could retain a prefix-only verdict at the read limit; use `--full` on folders containing large files checked by those versions.

## Related reading

[scan](scan.md), [analyze](analyze.md), [copy](copy.md).

Detailed existing guide: [integrity.md](../integrity.md).

## Full decode test

`aede check --decode-test [file-or-folder…]` explicitly decodes the entire selection without playback or file writes. It always rereads sources. Native and Ogg FLAC call `flaccompagnon_core::decode::verify_flac_md5`, the shared Rust integrity-only entry point. No external `flac` process is started. Matroska FLAC uses the native Matroska decoder and can report a successful complete decode without verifying MD5. Other sources use the existing native/fallback decoder. The report names the verifier and distinguishes a verified FLAC MD5 from decoding without verification. Any unreadable, changed or rejected source makes the command fail, after reporting the other selected files. This mode does not replace cached container CRC verdicts or attributed analysis reports. An exact stored file path remains selectable after that file disappears: its `ko` row is retained alongside the other verdicts. Unknown missing paths and missing folder selectors are still refused; ordinary checks keep their existing selection rules.

Before decoding, the current file must match the catalogue's size and modification time, including fractional seconds when available. Run `aede scan` if the file changed. On Unix, the check also compares the file's device and inode before and after decoding. A replacement during decoding fails even if the new file has the same size and modification time.

A file that disappears or changes during a failed decode is reported as a source change. A decoding error on an unchanged file keeps its original diagnostic.

A non-FLAC source must yield at least one audio frame. A WAV header with an empty audio payload receives a failure verdict.

`--json` is supported only with `--decode-test`. It returns a version-1 object with a `files` array: exact `path`, `status` (`ok` for a verified digest, `no_hash` for successful decoding without digest verification, `ko` for failure), `verifier`, and an optional failure `message`. Even a nonzero exit retains the complete per-file report. No result is written to the catalog.

The report attributes FLAC verification to FlacCompagnon. Missing MD5, mismatch and malformed/truncated input retain distinct outcomes; no failed FLAC check is retried through another CLI or recovered as a successful prefix.
