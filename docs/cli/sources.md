# sources — Inspect, export, import, or remove externally sourced data

sources keeps a second layer of attributed claims beside local tags. The summary counts attached and waiting records, reviews and credit exclusions for each source. --list displays the records with their confidence and attachment, plus the retained decisions even when the corresponding record is absent. --source filters both records and decisions. Before the first scan, saved records appear as waiting. These reads use the catalogue snapshot independently of the audio analyses store.

The list indicates retained credits, artwork and biography presence rather than printing unattributed prose extracts. Entity cards show the complete biographies with their source and licence, and show retained picture addresses and credits even when no descriptive metadata accompanies them. A completed empty answer still differs from a source never asked.

--export writes the stored source document, including retained reviews and credit exclusions even when no fetched record remains; --import merges a document in the same format. --template creates blank keyed records, optionally narrowed by a positional name, for carefully authored manual data. Choose one operation: list, export, import, template, or forget. --output is meaningful with export/template. --source filters list/forget or names the source for template; it is refused with the summary, export, or import, which retain all sources.

The inventory counts retained Discogs profiles awaiting refresh. The list identifies those rows without displaying their expired profile facts. The importable export preserves those records, like the source export from the server. Entity views and graph exports retain their freshness rules.

Templates read the structural catalogue independently of the audio conclusions file. Template name filters preserve punctuation-only names. Import skips unfilled template rows entirely, leaving existing observations and reviews intact. A completed empty provider answer remains importable when its identifier or completion facts establish that a lookup took place. The import summary reports imported decisions separately from observations.

Import validates the entire document before merging it. Each record must name a readable entity reference, and relationship-completion markers must be booleans. Completed recording/release evidence must retain readable credits, works, parent works and their attributes; malformed nested collections are refused without changing existing sources, catalog, personal data or audio. Empty completed answers remain valid, and older incomplete snapshots keep their compatibility rules. See the [source format](../design/attribution.md).

The import path must resolve to an ordinary local JSON file. Directories, devices and named pipes are refused before opening; a symbolic link to an ordinary file remains supported. A refused input preserves existing stores and releases the writer lock.

The import checks the file's identity and length around the read. A detected replacement, truncation or disappearance stops the operation before merging sources.

Stored and imported source documents reject repeated JSON keys, including within nested objects, and repeated exclusions of the same exact relationship within one document.

--forget removes source records and their review/exclusion decisions in the selected scope, including decisions retained without a cached record. It reports removed records and decisions separately and never deletes tags or music. The command takes no positional name except with --template NAME: open album/artist/track to inspect one entity. Use review for trusting a proposal, credit for a precise credit correction, and backup for a complete recovery bundle.

The summary, list, export and template read the source/catalog snapshots without taking a data writer lock. Import and forget keep the lock while applying changes.

## Syntax and arguments

```text
aede sources
```

No positional arguments except an optional name with --template.

## Options for this command

Forgetting requires confirmation even when only review/exclusion decisions remain without cached records. The summary names the effective data directory, source and separate counts of records, reviews and credit exclusions. A new fetch cannot reconstruct personal decisions or manually authored source records. Cancellation preserves the store; an empty store needs no confirmation or rewrite. See [script migration](options.md#forgetting-data-and-migrating-scripts).

| Option | Meaning |
| --- | --- |
| `--output FILE / -o FILE` | Write an export to FILE instead of standard output. A selection needs --csv, --json or --m3u; command-specific exports have their own rules. |
| `--forget` | Remove stored data/decisions in this command’s scope. It does not delete audio or retag files. |
| `--yes` | Confirm deletion with `--forget` without a prompt. Required for unattended deletion; refused without `--forget`. |
| `--list` | List the individual stored records or decisions instead of the normal summary/operation. |
| `--source NAME` | Filter --list/--forget, or choose the source for --template. Refused with the summary, export, or import. |
| `--export` | Export the command’s stored document. This is not the same as CSV/JSON presentation of a listing. |
| `--template` | Create an empty manual-source document for catalog entities, optionally narrowed by the positional name. |
| `--import FILE` | Merge a previously exported document from FILE; consult format-specific collision rules below. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede sources
aede sources --list --source musicbrainz
aede sources --export --output sources.json
aede sources --template "Miles Davis" --output manual-sources.json
aede sources --import manual-sources.json
```

## Result and errors

Output describes the selected operation or catalog data. Read any per-item warnings and retained-work summary; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

## Related reading

[fetch](fetch.md), [review](review.md), [credit](credit.md), [backup](backup.md).

Detailed existing guide: [sources.md](../sources.md).
