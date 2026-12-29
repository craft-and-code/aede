# Catalog and data safety

Aède catalogs local music. Its separate account-private [physical collection](../server/personal.md#physical-collection) records individual copies, acquisitions and loans through the API and Phémios, independently of scanned audio. Scanning reads files and tags without rewriting originals. Copy creates separate destination files; analysis, artwork, lyrics and playlists can create explicit sidecars beside music. The [administrator tag editor](../server/library-tools.md) is a separate, explicitly reviewed write operation with original-file backups.

## The graph vocabulary

| Object | Meaning | Example |
| --- | --- | --- |
| Release / album | An edition with track positions and local files | One CD pressing of an album |
| Release group | The shared album identity across editions | The album before choosing a pressing |
| Recording | One recorded performance | The same performance on an original and compilation |
| Track | A recording’s placement in a release | Track 3 of disc 1 |
| Work | A composition | The work performed by different recordings |
| Artist / credit / relation | People, their roles and attributed links | Guitarist, producer, composer, membership |

Titles alone do not establish shared identities. MusicBrainz IDs and explicit relationships distinguish editions/performances and classical work parts. Copy the Open/Continue commands from entity pages when precision matters.

<div id="four-persistent-stores" data-legacy-anchor></div>

## Persistent data

| File | Contains | Recovery |
| --- | --- | --- |
| `catalog.json` or `catalog.sqlite3` | Tag-derived graph and watched/excluded folders | Rebuild by scan; roots must be supplied after reset |
| `conclusions.json` | Integrity, fingerprints, imported/derived analyses | Back up; changed sources make old results stale |
| `user.json` or `personal.sqlite3` with marker in `user.json` | Owner-private notes, stars, favorites, history, collections, choices, physical items and preferences | Irreplaceable personal work; back up |
| `sources.json` | Attributed external claims and review decisions | Back up; some facts can be fetched again |
| `accounts.json` | Private identities, roles and password verifiers | Private backup; restore invalidates sessions |
| `parental.json` | Administrator-owned policies and listening usage | Private backup; separate from personal preferences |
| `integrity.json` | Original file-hash references, observations and resumable checks | Back up; a new observation cannot recreate a trusted original reference |

[`migrate-sqlite`](../cli/migrate-sqlite.md) selects the embedded SQLite catalogue. A retained pre-migration `catalog.json` is then a historical snapshot, not the active catalogue. Managed physical photographs are separate private originals; the current backup includes referenced photographs, while shared library artwork remains outside that archive.

Both catalogue formats reject known properties with invalid types, including years, durations, compilation flags and credit attributes, instead of silently replacing or discarding them. Missing or null optional legacy fields keep their existing defaults. Loading a malformed catalogue does not rewrite its stored bytes.

An edition's barcode and media description can come from a later track when its first track lacks them. The first available value keeps its priority. This applies to ordinary files and image members; a normal scan rebuilds these edition fields from retained tags without requiring a full metadata reread.

External facts stay beside local tags and carry provenance/confidence. A proposed or conflicting identity requires review before it becomes a trusted graph link. Your notes preserve their Markdown text; rendering belongs to a client, not a storage rewrite.

## Folder access and consistency

The music folder needs read access for scanning/playback. The Aède data folder needs read/write access for updates and must not be writable by unrelated users/groups when serving. A sidecar-writing command also needs write access at its output location. A server executes delegated writes with its account’s permissions.

Do not delete `.aede.lock`, hand-edit live JSON, or run old writers against a current server. All current writers share a data lock. On Unix the running server coordinates compatible CLI updates through its private socket; without it they run locally. Reads of an old snapshot do not mean an update was lost.

## What a backup protects

`aede backup FILE` saves the readable catalogue and retained personal/source/analysis stores in a portable versioned document, with accounts, parental data and original integrity references. Version 6 also includes referenced physical-collection photographs. Inspect the reported parts: the CLI can omit some unreadable stores during explicit recovery, while unreadable integrity references or required physical photos refuse an incomplete archive. It does not copy original music/video, shared library artwork, lyrics sidecars or filesystem playlists. Save those separately and keep an off-machine copy. The archive is private and can contain credential verifiers and every owner's personal data. `export` is for data inspection/sharing; `rules` is for reproducible choices; neither substitutes for a complete backup plus your original files. See [backup](../cli/backup.md) for permissions and recovery limits.

Preserve the old data before an upgrade/restore. Rehearse restore into a separate empty `--data` folder. A restored catalog is a dated snapshot; a later scan reconciles actual files. See [backup](../cli/backup.md), [restore](../cli/restore.md), [sources](../cli/sources.md) and [review](../cli/review.md).
