# notes — List, export, import or reattach personal data

notes lists personal notes and can filter entities carrying --tag LABEL. CSV/JSON presentation exports the shown rows with pagination. --export instead writes the complete portable personal document; --import reads that format and merges it with current data rather than wiping the store.

`notes --export` and `notes --import` also work without a catalog, for example after a reset or before a first scan. References that cannot yet be resolved are kept for later reattachment.

`--tag` matches symbol-only labels literally, including in `notes --waiting`. For labels containing letters or digits, matching ignores case and accents.

On collisions, newer notes win and replaced values are reported; play counts retain the larger count. Importing the identical document twice is idempotent, including after a proven file move. Imported references are reconciled before merging, with the same identity and ambiguity guards; an undone track reattachment in either the import or current store still blocks inferred relocation. The export is broader than plain Markdown note text because it preserves the personal annotation structure needed to attach data again.

An annotation edit keeps its last known timestamp if the system clock moves backwards. An older copy of that note, rating, favourite or relationship annotation cannot then displace the edit on import.

If an imported playlist ID already belongs to a different owner, Aède preserves the local playlist and its owner. Other compatible entries in the import can still merge.

Use note KIND NAME to read/write one exact note, backup for a complete data snapshot, and rules for reproducible source/graph decisions. Keep exports private because notes and file-based references can be personal. Import uses the same 64 MiB raw-input budget and validation as the personal store, including whitespace. Its normalized persistent representation must also fit that budget, including defaults added for older documents; an exceeded bound refuses the import without replacing current data.

A personal document observed to change during a read is refused before merging or saving. Retry after the file is stable.

`notes --import` reads the named portable JSON file directly, including a file named `user.json` beside a SQLite database.

Personal JSON files and `notes --import` refuse duplicate keys at every level, including equivalent escaped spellings. The existing data is preserved for recovery.

Personal annotation admission refuses supplied non-null notes, tags, favourite flags, ratings and dates of the wrong type before a read/modify/save or import can replace current data. Tags must contain only strings; dates must be unsigned integers and ratings must fit their stored integer type. Missing/null legacy defaults and the existing 1–5 rating clamping remain compatible. The same guard protects relationship notes in rules bundles; unknown additional fields keep their existing compatibility.

Every annotation needs a readable entity or relationship reference. A missing or unreadable reference refuses the document. An annotation with a valid reference to an entity or relationship absent from the catalogue stays available for later reattachment.

Saved collections also require unsigned integer `created_at` and `updated_at` values when supplied and non-null. Malformed dates refuse the personal document or rules bundle before merging, preserving the original input and current stores. Missing/null legacy dates and explicit zero dates retain their defaults and collection identities.

Complete personal imports also validate native listening evidence; see [history admission](history.md). A malformed relink entry or unreadable undo snapshot refuses the personal document instead of discarding its audit/undo evidence. Supplied non-null origin IDs and undo dates must be unsigned integers. Legacy absent/null/zero origin-ID fallback, zero undo dates and valid pending/completed undo records retain their behavior. Repair the retained original document or recover a readable personal backup before retrying.

Each reattachment has a unique local ID. A personal document with duplicate local IDs is refused so an undo always identifies one record. Imports of separate valid documents can still reassign colliding IDs. When an import records the undo of a reattachment already known locally, Aède preserves the undo in that audit record without replaying it on local data.

Automatic track relocation requires matching retained identity evidence, including singular and plural artist/album-artist tags. Missing legacy evidence does not prove a move; the reference stays waiting until it can be matched or explicitly reattached. Reconciliation at the original path refreshes the evidence before a later move.

If the catalogue has no fingerprint at the original path and the other identity evidence agrees, reconciliation keeps the fingerprint already recorded for that file. A later automatic move still requires a matching fingerprint.

A personal document can repeat identical relocation evidence for one file path. Aède keeps one copy. Conflicting evidence for that path stops the load or import and preserves the original document.

## Syntax and arguments

```text
aede notes
```

No positional arguments; --import supplies a portable personal JSON file.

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
| `--waiting` | List unresolved personal references, including listening records, relationship endpoints, playlists and saved client queues. |
| `--relink REFERENCE --to KIND:NAME` | Explicitly attach a waiting reference to an existing target of the same kind; a unique name or exact destination reference is accepted, with ambiguity/conflicts refused. |
| `--dry-run` | Preview and validate a relink or undo without writing personal data. |
| `--relinks` | List relink decisions and their undo identifiers. |
| `--undo-relink ID` | Reverse an unchanged relink; refuse later edits and conflicts. |
| `--export` | Write the complete portable personal-data document, not just the currently paged note rows. |
| `--import FILE` | Merge a supported personal JSON export: newer note wins, larger play count wins; duplicate import is idempotent. |
| `--tag LABEL[,LABEL]` | On notes/relations, filter a personal label; on relation, add comma-separated labels, or remove them with --remove. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede notes --tag jazz
aede notes --export --output personal.json
aede notes --import personal.json
aede notes --waiting
aede notes --relink "track:/old/01.flac" --to "track:So What" --dry-run
aede notes --relinks
aede notes --undo-relink 1
```

## Result and errors

Output describes the selected operation or catalog data. Read any per-item warnings and retained-work summary; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

Copy the exact source reference from --waiting. --to accepts kind:name, such as "album:Legion", or an exact reference; quote values containing spaces. Undo preserves original note text and prevents later automatic relocation of that old track reference. --dry-run requires --relink or --undo-relink; import/export, waiting, history and relinking are distinct modes. Listing filters are refused on writes/exports. Waiting references do not accept --search; reattachment history accepts neither --tag nor --search.

Waiting rows and relink/undo summaries count saved client queues separately as `client_queues` in JSON/CSV and “Client queues” in terminal output. One queue counts once even when the unresolved track appears repeatedly. Reattachment updates its entries and current track together, retaining order, repetitions and the declared position; an undo refuses later queue changes. These operations create no listening event or counter and do not start playback.

## Related reading

[note](note.md), [backup](backup.md), [rules](rules.md).

Detailed existing guide: [annotating.md](../annotating.md).
