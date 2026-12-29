# album — Show one album's tracks, credits, and sources

album opens one local release/edition, showing ordered tracks, technical facts, local tags, credited people, personal annotations and separately attributed external claims. Album artwork and source links are contextual evidence; nothing is retagged by opening the page.

The source panel uses the same [release comparisons as doctor](doctor.md) for type, label and date.

Use a MusicBrainz release ID to distinguish exact editions with the same title. The release group links equivalent album identities and other local editions. Classical work/grouping and movement tags stay separate from a sourced parent work. For a track inside an image, the terminal shows the selected member’s tags. A grouping can appear on its own. Personnel remain separate from composition credits.

The terminal shows the catalogue number even when the edition has no label. It skips blank entries when choosing work/grouping and movement tags.

Open commands use a local release reference when a title or MusicBrainz ID selects multiple catalog entries. Copy the full command to open the edition shown in that row.

A dated album can show the artist's sourced line-up for that year. Each musician appears once, including when several periods or roles overlap. The page separately counts musicians whose membership dates cannot place them in that year. A readable start or end can exclude a year outside that period even if the other date is missing or unreadable. The line-up describes the group at the time and does not establish who performed on the album.

Names match exactly after normalization first, then by substring when no exact title exists. Several matching editions are shown together; a MusicBrainz release ID narrows the result to that identity. --limit and --offset page editions, with five editions by default, in both human output and exports. CSV/JSON/M3U include every track of those selected editions; their tracks are not paged a second time. --all includes every matching edition. Continue commands open recordings, credited artists and the release group.

The terminal shows the range of displayed editions when paging. An offset beyond the matching editions is reported as an empty page.

Track ordering treats an absent or zero disc number as disc one. A later disc keeps its prefix, such as `2-07`, even when it is the only one available. A regular scan rebuilds track order for existing editions.

Duplicate and other-edition suggestions use the same disc rule and preserve literal album and track titles made entirely of punctuation or symbols. Empty editions do not provide evidence of duplication. Encoding comparisons use exact sample rates even when the displayed format labels round to the same value.

The integrity summary counts each source file once, including images shared by several tracks. For each tool, the latest report that still applies takes precedence. An imported MD5 result counts as a match only when the report explicitly says `Match`. Analyses without a comparison can still appear in the summary.

Human album titles show `📄` when an adjacent Digital Booklet PDF is available, using the same core discovery as the server. Matching ignores filename case and accepts spaces/underscores/hyphens. It also covers artist discographies, album facets and release-group lists. New/removed booklets are reflected without rescanning; no PDF content is opened by this hint. `[PDF?]` means discovery exceeded a supported budget. JSON/CSV/M3U keep undecorated source titles.

Hidden entries such as macOS companion files are omitted. Booklet discovery applies file exclusions even when a rule was stored using a directory alias.

## Syntax and arguments

```text
aede album <title|MusicBrainz release ID>
```

One album title or exact MusicBrainz release ID.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--csv` | Write a CSV table of this command’s result, suitable for a spreadsheet; mutually exclusive with other output formats. |
| `--m3u` | Write an M3U playlist containing the selected local tracks. It contains paths, not copies of the audio. |
| `--output FILE / -o FILE` | Write an export to FILE instead of standard output. A selection needs --csv, --json or --m3u; command-specific exports have their own rules. |
| `--limit N` | Show at most N rows; use a positive whole number. Default limits depend on the page, usually 50. |
| `--offset N` | Skip N rows before showing the result; N starts at 0. Ordering remains deterministic. |
| `--all` | Show every row. Refused with --limit. Some commands also use it to include normally hidden categories, explained below. |
| `--json / -j` | Write this command’s structured JSON result. With analyze, save report files instead of changing terminal output. |
| `--separator ";" / --separator tab` | With --csv only: use comma by default, a one-character separator such as ;, or tab for tab-separated text. Quote ; in a shell. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede album "Kind of Blue"
aede album MUSICBRAINZ_RELEASE_ID
aede album "Kind of Blue" --all --m3u --output album.m3u8
```

Uppercase ID tokens are placeholders. Copy the real identifier from Aède’s output; do not type the placeholder or angle brackets.

## Result and errors

Output describes the selected operation or catalog data. Read any per-item warnings and retained-work summary; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

## Related reading

[albums](albums.md), [release-group](release-group.md), [track](track.md).

Detailed existing guide: [browsing.md](../browsing.md).
