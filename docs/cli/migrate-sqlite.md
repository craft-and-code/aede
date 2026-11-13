# migrate-sqlite — Select the embedded SQLite catalogue

```sh
aede migrate-sqlite --data "/path/to/aede-data"
```

Aède creates `catalog.sqlite3` from the library in the selected data directory and keeps the original `catalog.json` as a snapshot from before migration. The command also works on an empty data directory to select SQLite before its first scan. Repeating it reports the current choice.

The scan and server use the selected catalogue for later operations. Portable [backup](backup.md) and [restore](restore.md) work with either catalogue format. See [embedded SQLite and storage measurements](../coding/sqlite-track-prototype.md).
