# stats — Show the library's size, quality, and completeness

stats reports physical audio files separately from tracks. One disc image can contain several tracks. The album-artist total includes everyone credited as an album artist and any primary album artist inferred from the track tags. Lossless, hi-res and lossy summaries describe file characteristics; they do not prove the recording’s audible quality or original source.

Use this after the first scan to check that the expected folders were read. Pagination applies separately to each subsidiary list (formats, quality, sample rates, decades, countries, roles and rankings), in both human and JSON output. It never changes library totals or completeness ratios. --json returns a structured report for tools, but stats has no --output export option: shell redirection can save its standard output.

In JSON, `top.artists`, `top.writers` and `top.genres` report performers, writers and producers, and genres. Each row gives the `name` and number of `tracks`. The writing and production ranking counts tracks credited for writing, composition, lyrics, arrangement or production. Engineering and mixing appear in the role breakdown.

Writing and production credits on editions, recordings and works count for their applicable tracks. A performer credited on a recording counts for its local placements. Each ranking counts a person once per track, even when several credits describe the same contribution.

Year completeness counts tracks whose own metadata supplies a usable year, including tracks outside an album.

MusicBrainz completeness counts tracks with a recording identifier in UUID format. The report uses local tags and makes no lookup.

Decades appear in chronological order, with undated albums at the end. A blank codec appears under `unknown`, and a missing or zero bitrate leaves the quality of a lossy file `Unknown`. The sample-rate breakdown includes only positive frequencies.

A lossless file belongs to the CD-quality bucket only when both sample rate and bit depth are known. Either value can establish high resolution on its own. Otherwise the quality tier remains `Unknown`.

Country codes use two ASCII letters. If a retained claim supplies an invalid code, Aède can still use a valid area name for the country breakdown and filters.

An extensible WAV with an unrecognised format identifier (`wav_0xfffe`) has unknown quality even when its bitrate is available. The track and album tables leave losslessness unspecified when this is the only encoding evidence.

The data-folder weight includes the selected JSON or SQLite catalogue and its recovery files, `conclusions.json`, `integrity.json`, `user.json`, `sources.json`, and `personal.sqlite3` with its rollback journal when present. Aggregate durations and sizes saturate at the largest supported integer if malformed or imported measures would overflow it; ordinary library values are summed exactly. The JSON report writes duration and byte totals as exact unsigned integers.

No metadata or music is changed. When a count surprises you, inspect roots and doctor, then scan again. A missing catalog means scanning is needed, not that stats should be pointed at the music with --data.

## Syntax and arguments

```text
aede stats
```

No positional arguments; statistics describe the selected data directory.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--limit N` | Show at most N rows per subsidiary list; use a positive whole number. Default: 10. |
| `--offset N` | Skip N rows before showing the result; N starts at 0. Ordering remains deterministic. |
| `--all` | Show every row from the requested offset. Refused with --limit. |
| `--json / -j` | Write the structured statistics, with the same list pagination. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede stats
aede stats --json
aede stats --json > stats.json
```

## Result and errors

Output describes the selected operation or catalog data. Read any per-item warnings and retained-work summary; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

## Related reading

[scan](scan.md), [doctor](doctor.md).

Detailed existing guide: [library.md](../library.md).
