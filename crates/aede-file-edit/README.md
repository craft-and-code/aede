# aede-file-edit

Aède and Zénodote use this Rust library to publish a reviewed, verified file while retaining its exact predecessor. Each replacement is atomic for one file.

The host resolves an authorised canonical source, prepares an isolated staged file on the same filesystem and verifies that the format-specific changes preserve the media. It owns the lifetime of the staging area, account checks, UI confirmation, recovery records and catalogue consistency.

- [`batch::Batch`](src/batch.rs) accepts 1–256 distinct canonical paths in review order. It refuses to publish an incomplete preflight and stops on the first failure. The caller keeps completed results. Aède holds prepared media files. Zénodote holds per-book approvals and regenerates one verified sibling at a time. Selection, receipts and the decision to resume or restore stay with the host.
- `digest` streams a regular file into SHA-256. It rejects symlinks and noncanonical paths.
- `checked_backup` inspects existing originals without creating the directory or any file. It distinguishes missing entries from damaged and linked entries. Unix originals must have a single link and no access for group or other users. The backup directory must exclude group and other write access.
- `backup` rechecks the source and stores its bytes under the expected digest in the caller's private directory. An existing backup must match. A new copy is synced and published without replacing an earlier one.
- `publish` verifies the backup and staged digest, copies permissions, syncs the output and runs the caller's final admission callback. After that callback, it rechecks the original, the backup and the staged output before a single rename. A read-only source or a change to the expected file permissions during admission prevents replacement. A cancelled operation can leave a verified backup and a prepared receipt.
- `publish_reviewed` follows the same steps and holds the prepared record through the rename. Its admission callback returns the record or a reference to it. After the last media checks, the library verifies the private path and exact bytes again. On Unix it also verifies that the name still points to the locked device and inode. A missing, altered or detached record stops replacement.

## Recovery records

Both hosts use [`recovery::PreparedRecord`](src/recovery.rs) to persist a new private `prepared-<operation-id>.json` file for each attempt, including a retry of the same original/proposed pair. The generated ID is an identity, never an authorization token. The host supplies the versioned payload and keeps the returned handle alive until the operation, including any compensation, finishes. Use `PreparedRecord::payload` for the exact journal bytes and `PreparedRecord::verify` to check the evidence again during recovery. The handle owns a process lock. An abrupt exit releases it without removing evidence.

`PreparedRecord::claim` takes the journal's operation ID and expected bytes. A live publisher returns `None`. Mismatched, missing or unsafe evidence is an error. `recovery::observe` checks the verified backup and classifies current bytes as original or proposed. An unrelated digest is an error. Neither API writes the source. Never discover pending work by replaying every prepared file in the backup directory.

Zénodote reserves an attempt in SQLite and can finish an interrupted catalogue transaction automatically. Aède keeps its named-administrator admission, encoded media checks and manual recovery policy. Audio tag publication has no corresponding SQLite operation journal.

A rename does not commit the caller's database transaction. An abrupt shutdown may leave a prepared receipt without a committed catalogue record. Use the actual digests to determine which bytes are present. Hosts must prevent untrusted changes to their private folders and the source directory during publication. The library does not lock external editors out of the filesystem or preserve ACLs and extended attributes.
