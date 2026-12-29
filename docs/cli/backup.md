# backup — Save the catalog, sources, and personal data together

backup creates one versioned bundle containing readable catalog, conclusions, personal data, source evidence and accounts. It can run even when only some stores exist; personal notes or accounts without a catalog are still worth saving. The summary states which parts were held, empty or unreadable.

Each store is read independently. An unreadable separate conclusions file is reported and omitted from the bundle, without omitting a readable catalog or other readable stores. Its original bytes remain untouched; keep a separate copy if they need recovery.

A partial archive records which stores were unreadable during capture. `restore` reports those omissions separately from stores that were absent.

A catalogue, conclusions, personal-data or sources JSON file whose symbolic link points to an unavailable target is recorded as unreadable. The other readable stores can still be saved.

If the SQLite catalogue is missing or its header is unreadable while recovery files remain, the backup marks the catalogue as unreadable. The retained legacy JSON is excluded, and unaffected stores can still be backed up.

Version 3 includes salted account password verifiers, never sessions. A backup containing credentials requires private Unix permissions, including when replacing an existing destination (`chmod 600`). Older versions remain readable. See [accounts](accounts.md).

Choose an explicit filename and keep a copy off the machine/NAS. If that file already exists, Aède asks before overwriting it. When the destination is new, the default publication preserves any file that appears there during capture. This atomic operation requires hard links on the destination filesystem. On a filesystem without hard links, `--yes` explicitly allows atomic replacement and skips the overwrite prompt. A completely empty data directory returns an error rather than writing a misleading empty backup.

The destination's parent folder must already exist. Aède refuses active stores, writer locks, its managed physical-collection photo directory, existing audio, final symbolic links and special files even with `--yes`. The complete archive is written through an isolated temporary file before atomic replacement. Another hard-link name keeps its original bytes. On Unix, new backups have no permissions for other users and an existing destination's permissions are preserved. This does not guarantee durability after power loss.

The `eac` subdirectory of the Aède data directory is reserved for retained rip observations and cannot hold a backup destination.

Aède flushes the temporary archive before replacing the destination. If flushing reports a write failure, the previous backup stays in place.

If the destination folder disappears before staging, the write fails without recreating that folder.

Store and lock reservations also cover ambiguous ASCII case variants before those state files/folders exist. See the [destination rules](options.md); confirmation cannot bypass them.

The bundle contains no original audio/video, shared library artwork, lyrics sidecars or other derivative assets. Back those up separately. Managed physical-collection photographs are included since version 6. Treat the bundle as private because it can include personal history and absolute file paths. Use restore to recover stores, not export: an ordinary catalog export does not include all irreplaceable personal information.

A missing, unreadable or damaged managed photo prevents creation or replacement of the backup. Aède validates the referenced originals at capture, including for personal account backups, and refuses a detected change while opening or reading a photo.

The authoritative catalogue is read whether stored as JSON or SQLite; migration does not change the archive's portable format. A retained legacy JSON file is not used when the SQLite catalogue exists. Restoration preserves the destination's JSON/SQLite storage choice. The complete user document includes every owner's favourites, ratings, notes, histories, playlists, collections, preferred editions, exclusions, physical items and application preferences. Phémios's separate portable-preference export also holds its native podcast subscriptions, listened markers and saved articles; those native documents are outside Aède's stores.

Unlike this CLI's explicit partial-recovery workflow, the trusted installation operator's administration API refuses a complete-backup export if any existing store is unreadable. Named account sessions cannot export/import installation archives; Phémios uses the separate account-only backup route. It never silently substitutes an empty part for unreadable data.


Version 4 also includes private parental policies and listening usage. Restoring an older bundle preserves the existing parental store. These rules are administrator-owned; ordinary Phémios preference imports cannot alter them. A bundle containing parental data requires the same private permissions as account credentials.

Version 5 includes original file integrity references (MD5/SHA-256), last observations and resumable checkpoints. Older archives preserve an absent integrity store. Unreadable references refuse an incomplete backup; restoration refuses an active global check. An initial observation does not certify the original CD rip.

## Syntax and arguments

```text
aede backup <file>
```

Exactly one destination file; additional positional arguments are refused. Use the positional filename, not --output.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--yes` | Skip the confirmation when this command asks for one. Inspect the intended operation first; use deliberately for unattended execution. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede backup aede-backup.aede
aede backup "/Volumes/Backup/aede-2026-10.aede"
```

## Result and errors

Output describes the selected operation or catalog data. Read any per-item warnings and retained-work summary; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

## Related reading

[restore](restore.md), [export](export.md), [rules](rules.md).

Detailed existing guide: [operating.md](../operating.md).
