# countries — Summarize artists by their MusicBrainz origin

countries groups artists by their MusicBrainz country/area origin, with catalog-related counts. It requires held artist evidence and never infers origin from a name or filename. Fetch artist metadata first. Sort by name/title, albums, tracks, duration/length or size; the albums key follows the implementation’s artist-count ordering for this origin summary.

An explicit `--sort` is ascending; append `-` for descending. Equal numeric values keep alphabetical country order in both directions, before pagination. Without `--sort`, the listing keeps its default largest-artist-count-first order.

Only trusted artist identities contribute an origin. Human listings and failed `artists --country` selections distinguish untrusted attachments from trusted answers without an area; `aede review --all` shows pending proposals and retained decisions. A rejected or pending identity does not mean MusicBrainz supplied no area. JSON/CSV contain only usable origins.

An origin with only an ISO code appears under that code. Areas with the same name and different codes have separate rows. A name-only claim joins a coded row when the name has a single known code. When the name is shared by several countries, the claim remains in its own row with an empty code. A full name can match several rows. Initials appear only when they select a single row and do not duplicate any full name or ISO code.

The country list and statistics group area names that differ only in letter case. Each row keeps the first reported spelling in catalogue order, and distinct ISO codes still identify separate areas.

A stored area name that contains only punctuation remains selectable by its exact spelling.

A newly fetched country code can supply a missing area only when it contains two ASCII letters. A rejection on the current artist reference also hides the origin carried by an older reference to that same MusicBrainz identity.

This plural command takes no positional entity name. Use the singular/detail command to open one item rather than appending a name to the list. The displayed order is deterministic. Where pagination is offered, --offset counts skipped rows from zero, --limit must be positive and --all cannot be combined with --limit. CSV/JSON exports contain the filtered, paged result shown, not automatically the whole library. Add --all when supported for a complete export. The listing is read-only.

## Syntax and arguments

```text
aede countries
```

No positional arguments. Use the filters listed below.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--csv` | Write a CSV table of this command’s result, suitable for a spreadsheet; mutually exclusive with other output formats. |
| `--output FILE / -o FILE` | Write an export to FILE instead of standard output. A selection needs --csv, --json or --m3u; command-specific exports have their own rules. |
| `--limit N` | Show at most N rows; use a positive whole number. Default limits depend on the page, usually 50. |
| `--offset N` | Skip N rows before showing the result; N starts at 0. Ordering remains deterministic. |
| `--all` | Show every row. Refused with --limit. Some commands also use it to include normally hidden categories, explained below. |
| `--json / -j` | Write this command’s structured JSON result. With analyze, save report files instead of changing terminal output. |
| `--separator ";" / --separator tab` | With --csv only: use comma by default, a one-character separator such as ;, or tab for tab-separated text. Quote ; in a shell. |
| `--sort ORDER` | Choose a supported column; append - for descending order, for example duration-. Supported values for this command are listed below. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede countries
aede artists --country "United Kingdom"
aede countries --json --output countries.json
```

## Result and errors

Output describes the selected operation or catalog data. Read any per-item warnings and retained-work summary; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

## Related reading

[artists](artists.md), [query](query.md).

Detailed existing guide: [browsing.md](../browsing.md).
