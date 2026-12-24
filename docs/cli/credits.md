# credits — Measure MusicBrainz recording/work and edition credit coverage

credits audits MusicBrainz recording/work and exact-edition credit coverage offline. Without a selection, it groups counts by album; with an album title, release ID, local release reference or folder, it expands representative recordings and filenames. A matching identity or folder takes precedence over a similar title. Recording counts refer to canonical recordings, not every duplicate file placement. Edition counts refer to local releases: editions sharing the same recordings remain separate.

credited means usable sourced credits exist; empty means a completed lookup returned none; waiting means a lookup is still needed; untrusted means evidence is held but not eligible; unidentified means no usable recording identity. These statuses prevent “no credits” from being confused with “not fetched”. Recording-level and work-level credits are counted separately.

Recording and edition lookups require a valid MusicBrainz UUID. Missing or malformed local IDs are `unidentified`, not `waiting`, and do not trigger credit requests. Edition coverage also requires a completed, trusted answer for that exact edition. A release-group identity or a recording lookup cannot complete the edition lookup. Manual edition credits are counted separately: they do not claim that MusicBrainz was queried.

If a recording or edition is waiting, copy the printed `fetch --credits --credit-ref` command for that local edition. It selects only that edition and its recordings, including when several editions share a folder. --full belongs to fetch when you deliberately repeat a completed answer, not to credits. --json preserves the recording fields and adds edition coverage for tools; no network call occurs.

A completed MusicBrainz recording-credit answer is reused across all local placements of that canonical recording, including a folder-scoped fetch through another edition. Review status remains independent: held or rejected evidence is not made trusted by cache reuse, and `fetch --credits --full` explicitly asks again. Missing or incomplete answers remain eligible. Edition lookups stay separate.

Recording coverage recognizes the exact tagged UUID and aliases confirmed by the completed lookup. Accepting a source claim for a different recording makes its evidence available for navigation while the local ID still requires a lookup.

## Syntax and arguments

```text
aede credits [album title|MusicBrainz ID|release reference|folder] [--json]
```

Optional album title, MusicBrainz release ID or existing folder.

A title search made entirely of punctuation matches that punctuation literally.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--limit N` | Show at most N rows; use a positive whole number. Default limits depend on the page, usually 50. |
| `--offset N` | Skip N rows before showing the result; N starts at 0. Ordering remains deterministic. |
| `--all` | Show every row. Refused with --limit. Some commands also use it to include normally hidden categories, explained below. |
| `--json / -j` | Write this command’s structured JSON result. With analyze, save report files instead of changing terminal output. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede credits
aede credits "Kind of Blue"
aede credits "$HOME/Music/Jazz" --json
```

## Result and errors

Output describes the selected operation or catalog data. Read any per-item warnings and retained-work summary; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

## Related reading

[fetch](fetch.md), [credit](credit.md), [recording](recording.md), [work](work.md).

Detailed existing guide: [commands.md](../commands.md).
