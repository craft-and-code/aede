# migrate-sqlite — Select the embedded SQLite catalogue

```sh
aede migrate-sqlite --data "/path/to/aede-data"
```

Aède creates `catalog.sqlite3` from the library in the selected data directory and keeps the original `catalog.json` as a snapshot from before migration. The command also works on an empty data directory to select SQLite before its first scan. Existing schema-1 SQLite catalogues are upgraded to dedicated typed tables in one transaction after a protected `catalog-v1-N.sqlite3.bak` online snapshot is published. Aède skips occupied snapshot names, including dangling links and names with leftover SQLite `-wal`, `-shm` or `-journal` files. The upgrade retains catalogue identifiers, keys and ordering, and preserves personal and account JSON files.

When `catalog.json` is a symbolic link to a readable catalogue, the link and target stay in place. If the target is missing or unreadable, migration stops before creating the SQLite catalogue or extracting inline conclusions.

JSON and indexed SQLite reads refuse empty paths and paths containing a NUL character in roots and exclusions. When an old catalogue has no recording table, each reconstructed recording takes the first known ISRC from its placements.

On schema 2, the command can repair missing derived indexes while preserving graph data and the publication revision. If an index transaction was interrupted, this command and server startup let SQLite roll back its pending journal under the data writer lock after verifying the Aède application identifier in the main file. They validate the catalogue before rebuilding indexes. Pure read-only operations do not perform this recovery.

If the main SQLite file is missing and WAL, shared-memory or rollback-journal files are still present, migration refuses before initializing `conclusions.json` from the legacy catalogue.

With recovery files present, catalogue operations keep the SQLite path selected and report the missing database instead of scanning or editing the retained JSON snapshot. On an ordinary JSON-to-SQLite migration, Aède prepares the new database before extracting the legacy conclusions into their independent store.

The scan and server use the selected catalogue for later operations. Portable [backup](backup.md) and [restore](restore.md) work with either catalogue format. See [embedded SQLite and storage measurements](../coding/sqlite-track-prototype.md).

## Personal data

Run these commands with a compatible Aède executable and the same data directory used by the server. Stop older engines first. The default command above only changes the catalogue. Personal storage is a separate choice for an existing `user.json`.

```sh
aede migrate-sqlite personal --data "/path/to/aede-data"
```

Aède validates the document under the writer lock, prepares `personal.sqlite3`, checks its integrity and compares all reconstructed personal data before activation. It preserves the original bytes in a private `personal-before-NNN.json.bak`. The active `user.json` then contains a format marker that older engines reject. Keep both active files together. Occupied snapshot names are skipped. Keep the snapshots private too. Account credentials and parental controls stay separate.

The switch refuses duplicate JSON keys, including escaped spellings of the same key, before activating a database or writing a migration snapshot.

To return to JSON before running an older engine, use the newer executable again.

```sh
aede migrate-sqlite personal-json --data "/path/to/aede-data"
```

This exports the **current** personal data and retains a `personal-before-NNN.sqlite3.bak` snapshot. The filesystem must support hard links. If a switch is interrupted with two matching copies, repeat the same command. A mismatch or missing active database stops the operation. Preserve all files for recovery. Portable backups still contain personal data in the existing JSON format.

## Subsequent scans

Small changes to file metadata or track and recording titles can update a temporary copy of the selected SQLite catalogue. Aède compares the ordered graph, updates affected search and navigation indexes, and checks the new database before publication. Membership changes, reordered identifiers and changes outside that scope use a full rebuild. Allow space for a second database in both cases.
