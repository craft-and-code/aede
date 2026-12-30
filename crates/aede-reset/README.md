# aede-reset

Both catalogues require an explicit full-word confirmation and provide a copyable rescan command with the absolute data directory. This crate owns the prompt, shell argument quoting and rescan arguments. Each host chooses when to prompt, which data to preserve and how to commit. Aède keeps [its storage-specific reset](../../docs/cli/reset.md). Zénodote reserves book identities and integrity evidence in SQLite.

`Target` records file metadata before review. Validate it again under the application's writer lock before a destructive change. SQLite checks include recovery journals and reject linked sidecars before opening a connection. An empty WAL may appear during a read. Changes to a nonempty log invalidate the review. Callers supply their existing file identity comparison and retain responsibility for locking and transactions.
