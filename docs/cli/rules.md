# rules — List, export, or import reproducible personal decisions

rules lists reproducible human choices, exports them as a versioned bundle or merges an existing bundle. Included choices are source-review decisions, manual source records, individual credit exclusions, artist filing rules, set-aside missing releases, saved queries and relationship annotations.

This is deliberately different from backup: listening history, ordinary entity notes/favorites/ratings and remote biographies/artwork are not part of the rules bundle. Export/import your notes separately or use backup for the complete data snapshot.

Artist filing and set-aside release dates must be unsigned integers when supplied. Set-aside release identifiers and titles, and both artist spellings in a filing rule, must be text when supplied. Missing or null fields retain their legacy behavior.

Source-review and credit-exclusion dates follow the same unsigned integer rule. A malformed supplied date rejects the bundle before it can replace a local decision. Missing and null dates retain their legacy zero value.

--export writes to standard output or --output FILE. --import FILE merges the supported aede-rules document and reports added, updated, kept and imported collections (new or replaced definitions). It counts imported manual source records separately from review decisions and credit exclusions. Export/import are mutually exclusive; --output without export is refused. Keep an ordinary backup before importing decisions you may want to reverse individually.

Collection imports apply eligible renames by stable ID before matching remaining rows by name. Within one owner's collections, a rename can take a name that another accepted rename frees. A name still held by another collection stays reserved. The same rules apply to collection rows in `notes --import`.

For each owner, importing a set-aside release with the same MusicBrainz UUID keeps the local decision, regardless of UUID casing. Legacy identifiers that are not UUIDs are compared literally. This also applies to `notes --import`.

Import also enforces that scope: bundles containing listening data, ordinary entity annotations, client preferences, playlists, playback state, file relocation evidence, or fetched records from a source other than `manual` are refused. Use notes, sources, or backup for those documents. Both stores are staged and flushed before either replacement begins. A rejected destination or an interrupted staging write leaves both existing stores in place. The two final replacements remain independent.

The input must resolve to an ordinary local JSON file. Directories, devices and named pipes are refused before opening, so an import cannot wait indefinitely for a pipe writer. Symbolic links to ordinary files remain accepted; missing inputs remain errors and no stdin-streaming mode is implied.

If the input changes or becomes unavailable during reading, the import fails before the merge.

Repeated JSON keys are refused at every level before the merge.

The summary takes no writer lock. Export holds it for a consistent snapshot of both decision stores; import holds it while merging.

## Syntax and arguments

```text
aede rules
```

No positional arguments; --import supplies its filename.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--output FILE / -o FILE` | Write an export to FILE instead of standard output. A selection needs --csv, --json or --m3u; command-specific exports have their own rules. |
| `--export` | Export the command’s stored document. This is not the same as CSV/JSON presentation of a listing. |
| `--import FILE` | Merge a previously exported document from FILE; consult format-specific collision rules below. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede rules
aede rules --export --output rules.json
aede rules --import rules.json
```

## Result and errors

Output describes the selected operation or catalog data. Read any per-item warnings and retained-work summary; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

## Related reading

[backup](backup.md), [notes](notes.md), [review](review.md).

Detailed existing guide: [commands.md](../commands.md).
