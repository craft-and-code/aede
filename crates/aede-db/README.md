# aede-db

Aède and Zénodote share the publication of pre-migration SQLite snapshots. Each application retains its own database driver, application identifier, schema versions, migration steps and transaction boundaries. The library has no SQLite dependency. Aède can use its existing `rusqlite` version while Zénodote upgrades independently.

## Contract

1. Hold the application's writer lock, identify the database and validate the source version. Keep writers excluded from the snapshot through the migration commit. When SQLite reports that read-only access requires a rollback, `schema_from_header` checks the main file signature and application ID before the host permits recovery. Read the actual version through SQLite again after recovery. Keep ordinary reads on the SQLite connection because closing a separate file descriptor may release an active writer's POSIX locks.
2. Select a destination beside the database with `Snapshots::new(stem, source_version).next_path(parent)`. Aède uses `catalog` and Zénodote uses `catalogue`. Slots run from 0 to 999. Existing entries, dangling links and names with SQLite `-wal`, `-shm` or `-journal` files are skipped. A preview reserves nothing.
3. Create an `Image` and write the standalone database at `image.path()` with the host's SQLite online backup API. This includes committed pages still in the WAL. The host checks the contents and closes the destination connection before publication.
4. Call `image.publish()` before changing the live schema. It compares the staged path with the file handle retained since creation, rejects additional hard links on Unix, refuses empty output and recovery files, syncs the private file and uses `aede-copy` to publish by hard link without overwriting an existing entry. Unix creation permissions are limited to the owner. The filesystem must support hard links.
5. Apply and verify the host's schema changes in a transaction. Preserve the published image if the transaction fails.

The snapshot contains one SQLite database. Each product's portable backup command handles additional library files.

## Verification

Run `cargo test --locked -p aede-db` in the Aède workspace for header identification, name selection, recovery files, permissions, substituted images and competing publishers. Run the storage and CLI suites in both products to check their SQLite contents and migration behaviour.
