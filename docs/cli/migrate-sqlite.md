# migrate-sqlite — Select the embedded SQLite catalogue

```sh
aede migrate-sqlite --data "/path/to/aede-data"
```

Aède creates `catalog.sqlite3` from the library in the selected data directory and keeps the original `catalog.json` as a snapshot from before migration. The command also works on an empty data directory to select SQLite before its first scan. Existing schema-1 SQLite catalogues are upgraded to dedicated typed tables in one transaction after a protected `catalog-v1-N.sqlite3.bak` online snapshot is published. An occupied snapshot name is skipped even if it is a link whose target is unavailable. The upgrade retains catalogue identifiers, keys and ordering, and preserves personal and account JSON files.

On schema 2, the command can repair missing derived indexes while preserving graph data and the publication revision. If an index transaction was interrupted, this command and server startup let SQLite roll back its pending journal under the data writer lock after verifying the Aède application identifier in the main file. They validate the catalogue before rebuilding indexes. Pure read-only operations do not perform this recovery.

If the main SQLite file is missing and WAL, shared-memory or rollback-journal files are still present, migration refuses before initializing `conclusions.json` from the legacy catalogue.

With recovery files present, catalogue operations keep the SQLite path selected and report the missing database instead of scanning or editing the retained JSON snapshot. On an ordinary JSON-to-SQLite migration, Aède prepares the new database before extracting the legacy conclusions into their independent store.

The scan and server use the selected catalogue for later operations. Portable [backup](backup.md) and [restore](restore.md) work with either catalogue format. See [embedded SQLite and storage measurements](../coding/sqlite-track-prototype.md).
