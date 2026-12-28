# restore — Restore a previously saved Aède backup

restore reads an Aède backup bundle and explains each store it can replace before asking for confirmation. A readable included store replaces its current counterpart. A store absent from the bundle or unsupported by this build is left untouched, never deleted. This is replacement, unlike notes/rules imports that merge.

A personal part must fit its 64 MiB input and normalized persistent budgets before it is considered readable. Defaults added for legacy documents count too. An oversized part is reported as unreadable and leaves the current personal store untouched; other supported parts remain independently restorable.

For personal SQLite, the preview lists `personal.sqlite3`. It checks the Aède application header when a rollback journal is present and leaves recovery to the confirmed restore. The personal database is prepared before any other store is replaced.

A supported catalogue in the backup can replace a corrupt selected SQLite file without switching the destination back to JSON. A pending rollback journal from interrupted index work is recovered before replacing the main database; a failed recovery refuses replacement rather than applying the old journal to the restored file. Other unreadable targets without that pending recovery retain the explicit replacement policy.

If the archive includes a catalogue and SQLite recovery files remain while the main database is missing or its header lacks the Aède application identifier, restoration reports the conflict before asking for confirmation. Archives without a catalogue can still restore other stores. When both the catalogue and integrity references are included, the catalogue is replaced first. A failed replacement, including an active SQLite WAL reader, leaves the current integrity references intact.

An archive that changes while Aède opens or reads it is refused. On Unix this includes detectable in-place edits that preserve the archive length and modification time.

Aède also refuses an archive with duplicate JSON keys, including within a store and when equivalent keys use different escape sequences. This check runs before any store is replaced.

Stop the server first for a production recovery. Save the current data directory/bundle before restoring so you can go back. For a rehearsal, use a separate empty --data directory and inspect its contents before touching production. --yes skips the confirmation deliberately.

Restoring accounts preserves their stable owners and password verifiers, but rotates the credential epoch to invalidate all previous sessions. Versions 1 and 2 contain no accounts and leave existing credentials untouched. Account destinations and credential archives must have private Unix permissions. [Reset](reset.md) also preserves accounts.

A credentials-only backup can repair an unreadable account file when no parental rules are configured. An existing empty parental store is preserved.

Version 4 can also restore administrator-owned parental policies and listening usage. This part replaces `parental.json` only when present and supported; older bundles or an absent/unreadable parental part preserve the current restrictions and usage. A valid restored policy takes effect on the next authenticated admission; restoration never starts audio. Existing reservations remain conservatively charged, and account sessions are still governed by the separate account-restoration rule above. Parental destinations and bundles require the same private permissions as credentials.

The catalog is the snapshot taken on the backup date. Run scan afterward to reconcile added/removed music, with all original roots reachable. Restore cannot recover missing audio because audio is not in the bundle. An unreadable bundle or one with no supported restorable store is refused.

Version 5 includes original file integrity references (MD5/SHA-256), last observations and resumable checkpoints. Older archives preserve an absent integrity store. Unreadable references refuse an incomplete backup; restoration refuses an active global check. An initial observation does not certify the original CD rip.

A supported integrity part can be restored on its own. The preview names the actual destination of each included store, including integrity references. Managed physical photographs are described separately because they span several files; they do not shift the store destinations or hide the final part.

Starting with archive version 6, every photograph original must match a photo reference in the same archive's physical inventory. Missing or extra originals or different photo metadata stop restoration before any store is replaced.

An empty photograph list contributes no restorable part.

An integrity part that would exceed the 64 MiB persistent limit is reported as unreadable during preview. The current references stay in place, and the catalogue and other supported parts can still be restored.

## Syntax and arguments

```text
aede restore <file>
```

Exactly one existing ordinary Aède backup file; not a music folder, special file, CSV or FlacCompagnon report. Additional positional arguments are refused.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--yes` | Skip the confirmation when this command asks for one. Inspect the intended operation first; use deliberately for unattended execution. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede restore aede-backup.aede --data "/path/to/rehearsal-data"
aede restore aede-backup.aede
```

## Result and errors

Before confirmation, each store says whether it will replace current data, create a missing store or be left untouched. Every included destination is checked first: final links and non-regular files are refused, and the input archive cannot be one of the stores being replaced. A known-invalid later destination therefore leaves all current stores intact. Invalid or unsupported parts remain individually skippable; supported parts can still be restored.

Completion counts restored stores, reports the catalog snapshot date and lists watched paths that are unavailable as folders on this machine. This includes a path occupied by a regular file. Make those folders available before scanning so their entries can be refreshed. A scan retains a temporarily unavailable root without refreshing it. Refusing confirmation returns “nothing was restored”; an unreadable bundle or no compatible stores is an error. Each store is replaced atomically on its own, but an unexpected I/O failure after one publication may still leave part of the restoration applied. Keep a backup of the current data and stop concurrent writers first; this is not a single transaction across every store.

## Related reading

[backup](backup.md), [scan](scan.md).

Detailed existing guide: [operating.md](../operating.md).
