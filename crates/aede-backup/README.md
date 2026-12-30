# aede-backup

Shared archive I/O for Aède and Zénodote. The reader checks the opened file against its original identity and length, then verifies the open handle and current path after reading. The writer reserves a private sibling through `aede-copy`, streams and syncs the payload, then publishes by explicit replacement or a no-clobber hard link.

Each host owns the archive schema, source permissions, data validation, reserved paths, restore transaction and confirmation. Aède keeps [its existing JSON format](../../docs/cli/backup.md). The two products do not read each other's archives. Concurrent replacement of ancestor directories and power-loss durability are outside the publication contract.
