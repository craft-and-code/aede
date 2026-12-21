# albums — List albums in the catalog

albums lists local releases/editions. Combine --artist, --year, --genre, --label, --comment and compilation filters with AND. --query keeps albums holding at least one matching track; an album annotation needs album.rating/album.tag in that expression. Sort by name/title, artist, year, tracks, duration/length or size.

The inventory includes valid editions with no tracks. `--year`, `--compilations` and `--no-compilations` filter editions directly. `--query` also accepts structured browse and manual collection definitions. Track selections and other named filters require at least one matching track in the edition.

Editions without a year come last in both chronological orders, `--sort year` and `--sort year-`. A legacy year of `0` is treated as unknown and appears as an empty CSV cell or JSON `null`.

An edition with no audio properties has an empty `lossless` cell in CSV and `null` in JSON.

Compilations without a named album artist can be found with `--artist "Various Artists"`. Sorting by artist files those editions under the same name.

This plural command takes no positional entity name. Use the singular/detail command to open one item rather than appending a name to the list. The displayed order is deterministic. Where pagination is offered, --offset counts skipped rows from zero, --limit must be positive and --all cannot be combined with --limit. CSV/JSON exports contain the filtered, paged result shown, not automatically the whole library. Add --all when supported for a complete export. The listing is read-only.

Human album titles show `📄` when an adjacent Digital Booklet PDF is available, using the same core discovery as the server. Matching ignores filename case and accepts spaces/underscores/hyphens. It also covers artist discographies, album facets and release-group lists. New/removed booklets are reflected without rescanning; no PDF content is opened by this hint. `[PDF?]` means discovery exceeded a supported budget. JSON/CSV/M3U keep undecorated source titles.

## Syntax and arguments

```text
aede albums
```

No positional arguments. Use the filters listed below.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--csv` | Write a CSV table of this command’s result, suitable for a spreadsheet; mutually exclusive with other output formats. |
| `--output FILE / -o FILE` | Write an export to FILE instead of standard output. A selection needs --csv, --json or --m3u; command-specific exports have their own rules. |
| `--compilations` | List compilation albums only. Refused with --no-compilations. |
| `--no-compilations` | Exclude compilation albums. Refused with --compilations. |
| `--artist NAME` | Filter by artist name on albums/track; on credit, name the credited person. Multiword names are accepted. |
| `--year YYYY` | Filter albums by the specified release year; pass a numeric year, not a range. Use query for ranges. |
| `--genre NAME` | Keep albums matching this genre name. Use query to combine OR, exclusions or several criteria. |
| `--label NAME` | Keep albums matching this record-label name. |
| `--comment TEXT` | Filter local file comment text. Comments are embedded metadata, distinct from personal notes. |
| `--limit N` | Show at most N rows; use a positive whole number. Default limits depend on the page, usually 50. |
| `--offset N` | Skip N rows before showing the result; N starts at 0. Ordering remains deterministic. |
| `--all` | Show every row. Refused with --limit. Some commands also use it to include normally hidden categories, explained below. |
| `--json / -j` | Write this command’s structured JSON result. With analyze, save report files instead of changing terminal output. |
| `--separator ";" / --separator tab` | With --csv only: use comma by default, a one-character separator such as ;, or tab for tab-separated text. Quote ; in a shell. |
| `--sort ORDER` | Choose a supported column; append - for descending order, for example duration-. Supported values for this command are listed below. |
| `--query EXPRESSION` | Pass a relational query expression. Its projection depends on the command: save it, select tracks or retain matching albums/artists. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede albums --artist "Miles Davis"
aede albums --year 1959 --all
aede albums --query "album.rating:>=4"
aede albums --csv --output albums.csv
```

## Result and errors

Output describes the selected operation or catalog data. Read any per-item warnings and retained-work summary; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

## Related reading

[album](album.md), [query](query.md).

Detailed existing guide: [browsing.md](../browsing.md).
