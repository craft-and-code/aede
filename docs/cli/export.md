# export — Export the catalog as JSON or a table

export describes the whole catalog and takes no entity name/filter. The default is structural catalog JSON. --json makes that choice explicit. This export reads the catalog independently of the conclusions store. --csv instead produces one row per album; --tracks requires --csv and switches to one row per track.

--graph produces a versioned aede-graph JSON bundle joining catalog, conclusions, sources, personal information, decisions and materialized attributed edges. It is mutually exclusive with CSV and retains provenance. This is useful to inspect relationships outside Aède, but backup remains the intended restore format.

A graph export refuses an unavailable conclusions, sources or personal-data store, including a symbolic link whose target is unavailable. An absent store contributes an empty layer, with legacy inline conclusions used when the separate conclusions store is absent. Structural catalogue JSON is still available through `aede export --json`.

--output writes directly to a chosen file, and --separator affects CSV only. Exported data can contain absolute paths, prose or personal notes, so review it before sharing. To export a filtered selection instead, use albums/query/collection and their supported output formats.

Track technical fields describe the selected programme, including an audio member inside an image. Album format/rate/depth summaries combine those programmes. Paths, byte counts and integrity describe their physical source files; each shared image counts once in an album's byte total. The same rules apply to raw JSON/CSV query tables.

The year in a track row comes from the track's own tags when available, including tracks outside an album. The album year is used as a fallback. Album rows continue to report the edition year.

A stored zero for sample rate, bit depth, channel count or bitrate is unknown. Its track cell is empty in CSV and `null` in JSON. Album summaries list only positive sample rates and bit depths. Album labels, album genres and primary track artists each list an identity once, in its first recorded position.

Without a known album artist, the album-artist field is empty in CSV and `null` in raw JSON tables. Album and track rows use “Various Artists” for compilations without a named album artist.

An unidentified codec leaves `lossless` empty in CSV and `null` in JSON, including when an MP4 retains an unrecognised audio description code. An album with at least one known lossy track is marked `false`. A nonempty album is marked `true` when every track is known to be lossless.

Album duration/byte totals saturate at `u64::MAX` instead of wrapping if persisted measures exceed that range in aggregate. Album-table integrity is `intact` only when every selected file has a positive container-check verdict. Mixed checked/unsupported or missing reports yield `not_verified`; all unsupported yields `nothing_to_check`, and any damaged verdict takes priority. These labels do not add a decoded-audio hash guarantee.

An album’s duration is the sum of its known track durations. If an album has tracks and every duration is unknown, the duration cell is empty in CSV and `null` in JSON. An empty album or a measured zero duration still yields `0`.

Raw result tables such as `albums --json`, `query --json` and `collection --json` retain unsigned 64-bit integer cells exactly, including totals above `2^53` and the saturated `u64::MAX` value. Their numeric cells agree with CSV; unknown values remain `null`, flags remain booleans and text retains its original characters. Sorting, pagination and writing with --output use the same table rendering.

## Syntax and arguments

```text
aede export
```

No positional arguments; choose output using options.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--csv` | Write a CSV table of this command’s result, suitable for a spreadsheet; mutually exclusive with other output formats. |
| `--output FILE / -o FILE` | Write an export to FILE instead of standard output. A selection needs --csv, --json or --m3u; command-specific exports have their own rules. |
| `--graph` | Export catalog, conclusions/source evidence, review decisions, personal data and attributed graph edges together. Refused with CSV. |
| `--json / -j` | Write this command’s structured JSON result. With analyze, save report files instead of changing terminal output. |
| `--separator ";" / --separator tab` | With --csv only: use comma by default, a one-character separator such as ;, or tab for tab-separated text. Quote ; in a shell. |
| `--tracks` | With export --csv only, write one row per track instead of one per album. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede export --output catalog.json
aede export --csv --tracks --output tracks.csv
aede export --graph --output graph.json
```

## Result and errors

Choose a report path outside the active stores. Exports refuse active data/lock paths, existing audio, symbolic links and non-regular targets before mutation, and replace ordinary report files atomically; see the shared [output rules](options.md).

When standard output is redirected to a file and a write fails, Aède reports an output error and exits with a failure status. For atomic replacement of a report file, use `--output`.

The Aède data directory's `eac` subtree is reserved for retained rip observations, including when a directory alias reaches it.

A broken link to a separate store leaves its own path and any resolvable target reserved. Structural JSON can still be exported to an independent file.

An output path containing `..` must pass through existing directories. A missing component or a regular file before `..` is refused before creating output folders. The same check applies to positional backup destinations.

Output describes the selected operation or catalog data. Read any per-item warnings and retained-work summary; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

## Related reading

[backup](backup.md), [query](query.md), [relations](relations.md).

Detailed existing guide: [commands.md](../commands.md).
