# Embedded SQLite catalogue

Aède embeds SQLite through `rusqlite` with the `bundled` feature. Building Aède compiles the SQLite C source together with the Rust application. The shipped engine opens the catalogue directly. Phémios continues to use HTTP and needs no SQLite library of its own.

## Select SQLite for a data directory

```sh
aede migrate-sqlite --data /path/to/aede-data
```

Run this once with the updated Aède executable. It validates the legacy catalogue and publishes `catalog.sqlite3` in the data directory. It keeps the original `catalog.json` as a snapshot from before migration and preserves independent conclusions. The same command on an empty data directory selects SQLite before the first scan. Subsequent CLI operations and the server use SQLite for that directory. Portable JSON backup and restore use the same format for both stores. Reset clears the active SQLite catalogue while preserving the storage choice.

## Storage and track reads

The current catalogue uses schema version 2 with dedicated `STRICT` tables for files, artists, releases (editions), release groups, tracks, recordings, works, labels, genres, credits, relations and genre links. Stable scalar properties have typed columns. Ordered child tables retain aliases, release labels/tracks, release-group editions and recording/work links, including their original order and accepted repetitions. Deferred foreign keys validate the graph in one transaction. The executed schema is [schema.sql](../../crates/aede-core/schema.sql); the [PlantUML source](../design/catalogue-storage.puml) and [rendered relationship diagram](../design/catalogue-storage.svg) shows the main families.

`metadata_json` retains tags, variable image/SACD metadata, credit attributes and unknown extension properties. The small catalogue header remains JSON metadata. Per-kind codec views reconstruct the existing JSON representation for bounded presentation rows and portable backups; they do not store a second payload. Filtering and joins use typed columns and indexes. `catalog_row` is a compatibility view for the shared row writer and complete graph reader, not a physical generic JSON table.

Catalogue migration leaves personal and account data alone. The [separate personal migration](../cli/migrate-sqlite.md) moves personal data into its own database. Accounts, parental settings, external-source claims and retained conclusions stay in their independent stores. Portable JSON backup/export and restore retain their public formats and account scope.

## Scan publication

A normal scan can update a private SQLite backup of the current revision. Aède compares the new ordered rows with a single read transaction, one row at a time. The fast path accepts up to 256 differing rows with a 4 MiB budget for retained file payloads and old titles. Only file size, modification time, metadata revision, tags, track titles and recording titles or keys can vary. The scan clock advances separately. Other changes, including any moved graph edge, use a full rebuild.

Changed source tags refresh the search text of every corresponding placement. Changed titles also update full-text postings, biography aliases, initials and histogram counts. Validation includes FTS5 integrity, foreign keys and SQLite quick checks. Both paths stage the database beside the live catalogue before replacement. Scanning, graph construction, a complete row comparison in the eligible case and disk space for a second database are still required.


New publications write the graph and derived indexes into a private staging database with foreign keys enabled, check integrity and atomically publish it. The data-directory writer lock remains required. Catalogue mutations still replace the complete database: allow room for the staging file and migration backup. An external WAL connection must release the catalogue before file replacement; failure to leave WAL mode refuses replacement instead of publishing over a live WAL.

A missing main database does not make its remaining WAL, shared-memory or rollback-journal files safe to reuse. Normal catalogue saves, JSON migration and explicit restoration refuse to publish a new main file while those recovery files remain. Repair of an unreadable main follows the same rule. The retained files are left untouched for explicit recovery.

### Upgrade an existing SQLite catalogue

`migrate-sqlite` and server startup upgrade schema 1 under the writer lock. Read-only operations can still load schema 1 but do not migrate it. The upgrader first validates the complete source graph and supported portable format. It takes an immediate SQLite transaction to exclude concurrent writers, then uses SQLite's online backup API to publish a protected `catalog-v1-N.sqlite3.bak` snapshot, including committed WAL pages. Existing backups are never overwritten. Only the catalogue is copied; personal data stays in JSON beside it.

The upgrade replaces the generic rows and indexes in one SQLite transaction. It retains header/revision values, validates every canonical field, ordered list and row count against the source, and checks foreign keys and SQLite integrity before commit. Verification streams rows rather than retaining a second complete graph and two JSON trees. Foreign-key child indexes are created before bulk insertion so later parent inserts do not repeatedly scan all children. Unknown row families and future/corrupt formats are refused. A failed schema or validation step rolls back; its already-published backup remains available. Retrying is safe, and an already-upgraded database is unchanged. Earlier engines refuse schema 2. Restore the retained schema-1 snapshot only with all engine and SQLite sessions closed; it represents the catalogue before migration and does not roll back personal JSON.

An interrupted index transaction may leave a hot rollback journal. Protected preparation and replacement recover only SQLite's `SQLITE_READONLY_ROLLBACK` case through a writable connection, then repeat validation. Pure readers remain read-only. Independent analysis evidence is preserved through the existing conclusions store rather than being folded into catalogue tables. An existing `conclusions.json` is validated but kept byte-for-byte unchanged, including results waiting for a different file version, missing-media analyses and unknown fields. Only a missing conclusions store is initialized from legacy inline evidence. Storage migration never treats an older catalogue snapshot as a newer measurement. The publication date and revision types are checked before upgrading, using the same metadata admission as indexed reads.

A negative publication revision is refused on catalogue reads, ordinary replacement and migration. This preserves the decimal-string revision contract shared with Phémios. Direct track pages and presentation readers check the header format, scan date, revision and final track ID in the same read transaction as their results. Confirmed restoration can still repair the database.

Protected preparation restores missing track-navigation indexes and [track search tables](../../crates/aede-core/track_search.sql) atomically, preserving the catalogue revision and media metadata. A missing FTS5 index is rebuilt from the stored search text. If that text table is missing too, Aède regenerates it from the validated catalogue without rescanning audio. Schema 1 upgrades also regenerate these tables. This presence check does not verify each existing index entry on every startup.

Album and artist pages reuse prepared queries across each batch of related rows. Alias matching, disc counts, edition selection and composer links use the ordered child tables directly. Each search phrase must match within an individual field. Case-insensitive MusicBrainz artist UUID lookups have a partial index on non-null identifiers, while opaque legacy identifiers retain their case-sensitive lookup.

The server opens the catalogue header and starts without decoding the full graph. The library summary, presentation pages for artists, albums and global tracks, and label reads select their rows from SQLite. They use the existing presentation rules, including live artwork availability and source evidence. Other routes still load the graph on demand where required, including supervised-account projections.

Phémios uses the existing track API and keeps a small cache of visible pages. A track probe tells the native and Web synchronization code when to leave tracks out of its full snapshot. The snapshot marks tracks as available on demand so a reconnect can resume paging without expecting a full track cache. The catalogue revision keeps a synchronization from mixing pages from different writes in the same scan second. Without a server connection, that source cannot browse the complete track list. The track filter histograms still derive their counts from cached tracks.

For a catalogue that advertises `catalogue_on_demand`, the native and Web clients probe one artist row, keep the totals, year range and publication revision, then discard the row. The Artists, Albums, Compilations and Boxsets views read bounded pages, and artist and label details read their album pages separately. Direct album and artist links can request one row by reference. Phémios retains a bounded set of recently requested cards for presentation. Older servers and supervised accounts retain their existing synchronization contracts and budgets. Independent stores for accounts, annotations, conclusions and source data are outside the catalogue migration. The shared local DSP preset library uses its own `library.json`. Portable JSON imports and exports retain their formats.

The Tracks view reads its page and initial counts from the same SQLite revision. A derived year/initial table supplies the counts for an empty text query; a text-filtered aggregate keeps the existing browsing-rule semantics. Biography lookups use a derived name-prefix index and read only matching entities and their context. Exact album/artist track pages, booklets, lyrics and waveforms also avoid full graph hydration. The indexes are built by the next server start or catalogue publication; there is no audio rescan and no change to the portable JSON format.

A single private collection definition reads the account store alone. A private Listen Later queue with no entries also needs no catalogue. For an unrestricted account with only tracks queued, one SQLite snapshot supplies their sources and album references. Queues containing albums still need the artist-discography and performing-credit graph for their artist selection state.

## Inspect with DB Browser for SQLite

Use a current [DB Browser for SQLite](https://sqlitebrowser.org/dl/) build. The engine bundled in the tool must support STRICT tables (SQLite 3.37 or newer). After rebuilding and starting the updated Aède engine, stop it before inspecting its catalogue, or inspect a coherent offline copy. Open `catalog.sqlite3` with **Open Database → Read Only**. Do not copy only the main file while an engine owns active WAL pages; stop the engine first or use its online snapshot.

The **Database Structure** tab shows the physical `artist`, `release` (album editions), `release_group`, `track`, `recording`, `file`, `label` and `genre` tables and their ordered links. `catalog_row` and `catalog_*` are compatibility views. In **Browse Data**, choose a physical table. In **Execute SQL**, run the [read-only inspection queries](sqlite-inspect.sql) one statement at a time. `PRAGMA user_version` returns 2 after migration; version 1 still uses generic rows. Integrity checks return `ok` and no foreign-key violations. Never change `user_version` by hand to select a schema.

Account credentials, parental settings, preferences, notes and favourites remain separate JSON stores; their absence from these SQL tables is intentional. Close DB Browser before restarting a writer so its transactions cannot delay recovery or catalogue publication. Confirmed repair of an unreadable catalogue refuses pending WAL/rollback/shared-memory sidecars instead of replacing the main file beneath them. Such files must be recovered by SQLite with all competing connections closed; they must not be deleted to force restoration.

## Normalized storage qualification, 2026-12-09

A synthetic fixture from `catalog_bench generate 10000` contains 10,000 tracks, 834 editions and 84 artists. Upgrading an existing indexed schema-1 snapshot with the development CLI completed in about 25 seconds in one local run while other verification was active. This is a functional volume check, not a release-performance target. No music, user account, installed App or real library was used.

An optimized CLI follow-up used a fresh copy of the same indexed schema-1 fixture, with no concurrent compilation. Migration completed in 5.471 seconds and reached 242,384,896 bytes (231.2 MiB) maximum RSS, measured by macOS `time -lp`. Seven subsequent no-op CLI invocations on the migrated directory had a median of 9.363 ms (maximum 11.194 ms); this is a storage-preparation/CLI measurement, not Phémios UI startup.

A separate development process was killed after the main database had changed with a hot rollback journal present. The optimized engine recovered and completed migration in 5.183 seconds. An independent SQLite reader compared all 115,954 canonical rows and the complete header/revision against the original; retained schema-1 snapshots also matched. Personal/account/source/conclusions JSON bytes remained identical. This exercises process interruption and SQLite recovery, not a physical power-loss or drive-failure campaign.

Read-only SQL probes used the same SQLite 3.54.0 runtime for both databases, 30 warm samples per query and exact canonical JSON/result hashes. All six result hashes matched. Plans seek the typed primary keys or named indexes rather than extracting the filtering scalar from a stored row payload.

| Probe | Schema 1 median | Schema 2 median |
| --- | ---: | ---: |
| Last 50 track JSON rows | 0.017 ms | 0.080 ms |
| Exact artist JSON row | 0.006 ms | 0.008 ms |
| Four artist edition JSON rows | 0.009 ms | 0.032 ms |
| Exact source-file JSON row | 0.007 ms | 0.010 ms |
| Edition count for a year interval | 0.686 ms | 0.029 ms |
| Track count joined to edition years | 10.235 ms | 0.407 ms |

Reconstructing JSON adds work to simple row reads; these results do not claim every request is faster. Typed filtering avoids repeatedly decoding row JSON. The fixture used 41,533,440 bytes before migration and 30,003,200 bytes of live pages afterwards (about 28% less). The in-place upgrade retained free pages: its physical file was 44,380,160 bytes, including 14,376,960 reusable bytes. The next normal atomic catalogue publication creates a fresh database; migration itself does not run an expensive post-commit `VACUUM`. Allow disk space for the retained backup and upgrade pages.

These SQL probes exclude HTTP, UI rendering, cold caches, NAS and million-track acceptance. Historical measurements below retain their original scope and schema version.

## Larger-library and native-client qualification, 2026-12-09

The follow-up uses 100,000 synthetic tracks, 8,334 editions, 834 artists and 1,159,204 catalogue rows, ten times the preceding fixture's track count. No installed application data or actual media files are opened. The optimized current CLI serves both legacy JSON and schema 2; the same development build of Phémios' existing native `probe --snapshot-only` client connects to both. The HTTP listener is restricted to loopback and uses disposable named account sessions. Three fresh server/client processes per storage mode run in interleaved order. OS caches are not purged; these are local software measurements, not cold-disk or WebView rendering timings.

### Data and personal references

Independent SQLite/Python reads compare every catalogue row, including its ordinal and all canonical JSON fields, against the source JSON. Both direct JSON-to-schema-2 conversion and schema-1 upgrade match all 1,159,204 rows and the complete header. The schema-1 revision and its retained online-backup snapshot also match. `quick_check` and `foreign_key_check` pass. The 50 targeted SQLite regressions pass, including refused commits, interrupted recovery, retained conclusions and all personal entity-reference families.

The large fixture also contains nine shared artist/edition/track targets near the beginning, middle and end of the catalogue, with different private notes and ratings for two accounts and a favourite on every target. Authenticated `/api/me/v1/annotations` reads recover all 18 owner-scoped records with their exact notes, stars, favourite flags, tags and dates in every measured run. An unavailable track's note remains stored without becoming a visible current card. Independent account/personal JSON, including an unknown personal extension, remains byte-for-byte unchanged through both migrations and the API/client reads. The six first/last 50-row artist, album and track API projections have identical contents in every storage mode. All 167 focused personal-server regressions also pass; their loopback sockets require execution outside the network-restricted sandbox.

One-time optimized migration takes 43.419 seconds from JSON (1,743,536,128 bytes peak RSS) and 57.484 seconds from schema 1 (1,480,949,760 bytes peak RSS). These costs are not paid on ordinary launches. The preserved source JSON occupies 218,106,795 bytes. Schema 1 occupies 419,557,376 bytes; migrated schema 2 occupies 450,953,216 physical bytes, including 148,209,664 reusable free bytes. Its 302,743,552 live bytes are about 28% fewer than schema 1, but exceed the raw JSON because the database includes indexes and search/navigation data. Allow room for the original, online backup and rollback/staging pages during migration.

### What Phémios gains

Medians of the three runs:

| Operation | JSON without a database | Current schema 2 |
| --- | ---: | ---: |
| Engine start to listening HTTP socket | 3.288 s | 0.016 s |
| Native Phémios probe, including login, snapshot, cache publication and logout | 23.674 s | 0.032 s |
| Snapshot HTTP synchronization alone | 22.263 s | 0.003 s |
| Private catalogue-cache publication | 1.268 s | 0.003 s |
| Native catalogue-cache size | 51,401,059 bytes | 283 bytes |
| Median of server peak RSS values | 1,230.5 MiB | 49.3 MiB |
| First 50 artists, authenticated HTTP request | 77.4 ms | 64.5 ms |
| First 50 albums, authenticated HTTP request | 88.9 ms | 56.7 ms |
| First 50 tracks, authenticated HTTP request | 2.8 ms | 5.0 ms |

The millisecond synchronization means that Phémios is ready to request catalogue pages, not that it has downloaded all 100,000 tracks. JSON sends the complete catalogue and publishes a large local snapshot; indexed SQLite negotiates a tiny summary and defers rows until needed. The measured first/last page requests confirm that those deferred rows remain available with the same contents. This is a substantial startup/synchronization and engine-memory benefit. It does not imply a 740-fold improvement in scrolling, cover loading, playback startup or the full visible application startup, none of which this probe measures. The legacy JSON track projection is already in memory and remains slightly faster for these small page requests.

An additional historical schema-1 release executable has a 39 ms median native probe and a 283-byte cache on the same fixture. It is a secondary reference, not an isolated comparison of code outside storage. The large JSON-to-SQLite benefit therefore comes principally from indexed/deferred access; normalization is not responsible for all of that gain.

Separate read-only SQL probes use the same SQLite 3.54.1 runtime for both schema versions, 30 warm samples per query and identical canonical result hashes:

| SQL operation | Schema 1 median | Schema 2 median |
| --- | ---: | ---: |
| Last 50 track JSON rows | 0.020 ms | 0.078 ms |
| Edition count for a year interval | 6.991 ms | 0.217 ms |
| Track count joined to edition years | 111.034 ms | 4.376 ms |

Typed filtering is roughly 25–32 times faster in these probes. JSON reconstruction adds overhead to simple row reads; for example, the measured first album HTTP page costs 56.7 ms in schema 2 versus 36.1 ms with the historical indexed schema-1 executable. These results support the transition without claiming a universal speedup. Full-graph operations, supervised catalogue synchronization, scans, personal-JSON rewrites, physical disk failures and million-track schema-2 acceptance remain separate workloads.

To reproduce, build the release CLI and `catalog_bench`, generate `catalog_bench generate 100000 <disposable-json-directory>/catalog.json`, initialize two disposable accounts, and retain separate source/candidate directories. Run `migrate-sqlite` with the updated executable, compare ordered canonical rows/header and personal-file hashes, and then run the native Phémios probe against each loopback server. Supply the disposable credentials on stdin as described below, never in arguments. Repeat fresh processes in alternating storage order and measure paginated HTTP requests separately from deferred synchronization; do not time the one-time migration as ordinary startup.

## Reproduce a complete server startup measurement

Use a disposable directory on a local disk. Allow space for both catalogues, the migration's staging files and the operating system's swap. This exercises the release CLI and its HTTP server; it does not scan music or build a desktop app.

```sh
cargo build --locked --release -p aede-cli --bin aede
cargo build --locked --release -p aede-core --example catalog_bench
fixture=$(mktemp -d "${TMPDIR:-/tmp}/aede-server-million.XXXXXX")
target/release/examples/catalog_bench generate 1000000 "$fixture/catalog.json"
python3 tools/benchmark-server-start.py target/release/aede "$fixture" --tracks 1000000
target/release/aede migrate-sqlite --data "$fixture"
python3 tools/benchmark-server-start.py target/release/aede "$fixture" --tracks 1000000
```

Each run starts a fresh server on loopback and reports elapsed time from process launch to the listener announcement, to a successful `/api/v1/status` response with the catalogue loaded, and to the first 50-track page. The page must report the expected total, and its row hash can be compared across runs. Peak RSS is for the server process through the first page and shutdown. No filesystem cache is cleared between runs.

## Complete server measurements, 2026-11-12

These historical measurements use schema 1; they do not measure normalized schema 2.

Before indexed presentation, Aède hydrated the full graph at startup. Apple M2 Pro, 16 GB RAM, macOS 27.0.1, local SSD. Two runs per format used the same release executable and synthetic catalogue (1,000,000 tracks, 83,334 albums and 8,334 artists). All four requests returned the expected total and the same first 50 rows in the same order.

| Catalogue | Run | Catalogue loaded, HTTP status | First 50-track page | Peak RSS |
| --- | ---: | ---: | ---: | ---: |
| JSON | 1 | 38.376 s | 38.388 s | 7.93 GiB |
| JSON | 2 | 39.576 s | 39.651 s | 8.20 GiB |
| SQLite | 1 | 47.456 s | 47.462 s | 7.04 GiB |
| SQLite | 2 | 46.665 s | 46.687 s | 6.85 GiB |

The one-time migration took 137.94 s. It retained the 2.20 GB source JSON and produced a 3.94 GB SQLite file including the search index. SQLite reduced peak resident memory in this run but took about eight seconds longer to start. Both formats still build the complete in-memory graph before the server accepts requests. The SQLite reader also reconstructs the intermediate JSON tree before decoding that graph. These timings do not qualify a NAS, a real audio library, a full Phémios synchronization or concurrent playback. Peak RSS does not measure compressed or swapped memory.

## Indexed presentation at one million tracks

These historical measurements use schema 1.

Same synthetic catalogue, Mac and loopback protocol as above. Aède ran from the release CLI. All three first-page hashes matched the JSON and previous SQLite runs.

| Run | Catalogue loaded, HTTP status | First 50-track page | Peak RSS |
| ---: | ---: | ---: | ---: |
| 1 | 2.240 s | 2.250 s | 15.20 MiB |
| 2 | 0.015 s | 0.017 s | 15.23 MiB |
| 3 | 0.014 s | 0.017 s | 15.16 MiB |

The first run launched a freshly compiled binary. The operating system's cache was not cleared. The updated SQLite file occupies 4.04 GB, compared with 3.94 GB before the association indexes and 2.20 GB for the legacy JSON. Installing those indexes on the existing test database took 28 s and was measured separately.

The Phémios native client synced 83,334 albums, 8,334 artists and 20 labels. It probed the track list and left the million tracks on the server for paging. The `phemios-core` probe took 67.32 s for HTTP synchronization and 4.60 s to publish the 132,991,873-byte cache. Total process time including login and logout was 72.23 s. The first attempt under the previous 100 MiB limit was rejected by the client. This measurement uses the native client's actual snapshot and cache code from a development build of the probe. UI rendering and Web synchronization are separate from this measurement.

To reproduce the native measurement, initialize a disposable account in the fixture, run `aede serve --data <fixture> --bind 127.0.0.1 --port 0`, and use `cargo run -p phemios-core --example probe -- --snapshot-only` in the Phémios workspace. Supply a JSON document on standard input with the loopback address in `server` and the disposable account's `username` and `password`.

## Native and Web synchronization with deferred catalogue pages

The same synthetic catalogue was generated directly into SQLite on the Mac M2 Pro (1,000,000 tracks, 83,334 albums, 8,334 artists and 20 labels). The final database with reference indexes occupied 4.05 GB. Aède ran from the release CLI. The development native client probe and the Web session module both authenticated against the same loopback server. Timings exclude login/logout and start before requesting the catalogue.

| Client, three runs | Summary request and validation | Cache or summary |
| --- | ---: | ---: |
| Phémios native | 99–128 ms for HTTP, plus 4–7 ms to write the cache | 286 bytes on disk |
| Phémios Web | 101–104 ms | 259 bytes of JSON in memory |

Both clients kept the totals, known year interval and revision, and retained zero album, artist, label or track rows during synchronization. The Web session ran through the source Vite module loader using real HTTP, outside the graphical interface. On that run the last album page took 279 ms, the last artist page 49 ms, the label page 8 ms and the last track page 3 ms. Those requests checked the revision and expected lengths. Direct artist and album references and a label's album page were checked against the same server.

The reported snapshot sizes exclude the single artist row used by the negotiation probe, later pages, artwork and personal data. The 72.23 s result above measured the older contract, which copied all album, artist and label records.

### Countries, genres and composers

The `catalog_bench generate-facets` fixture gives the million-track catalogue 83,334 albums, 8,334 principal artists, two composer-only artists, 12 genres and trusted origins for 834 artists. Native and Web HTTP probes compare each page against the generated identity order and check for duplicates, missing rows and revision changes. Both clients return 8,334 artists in each unfiltered artist view, 834 for France and the United Kingdom together, 694 for the selected genre, and 209 albums in Composers, of which 105 are credited to the selected composer. The country selector also includes all 7,500 artists of unknown origin. The fixture has no audio or artwork downloads, and the probes run outside the packaged graphical apps.

With 50 rows per result page and the server on loopback, the full Countries traversal took 5.59 s in the native probe and 4.08 s in Web, over 167 requests each. The full Genres traversal took 4.36 s and 4.13 s. The selected genre took 0.34 s and 0.31 s across 14 requests. The Composers traversal took 1.53 s and 1.18 s across five requests. These are cumulative traversal times, measured once per client after login and catalogue negotiation.

With the bundled SQLite 3.53.2, the planner could flatten the credit existence checks into joins and scan all credits for each track while publishing the derived composer associations. A targeted SQLite probe with 3,000 tracks and 3,000 performer credits measured 4.48 s and 90.08 million VM instructions for the two recording/work inserts. Checking the corresponding credit kinds first reduced those inserts to 60 instructions combined. The same inserts took 1.44 s combined on one million track rows with 106 composer credits for recordings and 106 for works, producing the expected 212 album–composer associations.

The artist-genre insert now reads release genre links through the existing index. In a separate probe with one million track genre links and 83,334 release genre links, its work fell from 7.25 to 2.17 million VM instructions and from 319 to 102 ms, with 83,334 associations in each run. These probes measure individual SQL statements on synthetic rows with the production schema. Catalogue scanning, complete publication, server startup and client rendering were outside their scope. Existing derived tables remain compatible.

### Track identity and credits

SQLite can compare an indexed numeric JSON value directly with an integer ID once the joined column's type affinity is removed. An exact ordinary-file check against the last of one million synthetic tracks then took 37 VM instructions (1 ms), down from 12 million instructions (653 ms) for the original query. This lookup is used when resolving listening-history references. Image members and SACD tracks still require their explicit references.

The same fix lets a text search use the track-credit index for each candidate. A single credit-only match among 3,000 synthetic tracks reduced the filtered count from 81.29 million to 312,027 VM instructions (2.97 s to 9 ms). This measures the SQL count with SQLite's lowercase function and an ASCII search term. The application still applies its usual accent folding, and unindexed tag matching may still visit all candidate tracks.

## Account reads and remaining graph costs

An authenticated HTTP regression starts with SQLite and no resident graph. Reading a saved collection definition or a Listen later list leaves the graph unloaded, even when that account or another account has pending albums. For an unsupervised account, Listen later reads exact file and edition rows and the relevant performing artists' album associations through SQLite indexes. Ranked tracks and Listen later tracks include their album reference for clients that no longer preload Tracks.

SQLite is authoritative for a migrated catalogue; the retained legacy catalogue and portable backups are not read to fill missing browse rows. Personal records still use Aède's separate store. Native history writes fetch only the current sources, pending Listen Later entries and completion evidence needed for the owner through SQLite. Normal catalogue publication continues global personal-data reconciliation. The legacy JSON history path retains the full read. Standard Home requests use [targeted evidence](#home-statistics-targeted-evidence); graph-dependent searches, supervised accounts and old references that need reconciliation can still require the full catalogue.

## Reproduce acknowledged history persistence

Generate a disposable SQLite fixture containing one million track placements in 83,334 editions. The first track uses a synthetic WAV and its nanosecond modification time. The fixture uses the production catalogue row schema and expression indexes for history lookups. It omits full-text search and other derived catalogue views. The timing therefore applies to the history writer and not to complete server startup.
```sh
fixture=$(mktemp -d "${TMPDIR:-/tmp}/aede-history-million.XXXXXX")
python3 - "$fixture/selected.wav" <<'PYTHON'
import struct
import sys
import wave

with wave.open(sys.argv[1], "wb") as source:
    source.setparams((1, 2, 8000, 0, "NONE", "not compressed"))
    source.writeframes(struct.pack("<h", 5000) * 8000)
PYTHON
python3 tools/benchmark-history-fixture.py "$fixture"
AEDE_HISTORY_BENCH_DIR="$fixture" cargo test --locked --offline --release -p aede-server --lib persist_million_track_catalogue -- --ignored --nocapture
```

The ignored test calls the actual persistence handler for an authenticated, fully acknowledged one-second track. Each of three runs starts without a personal history file. The timer includes lock acquisition, source validation, authentication rechecks and atomic persistence. Post-write assertions check the exact owner, track, duration and completion. Catalogue generation, connection, decoding, streaming and verification after each write are outside the timer.

The November 14, 2026 run used the same database (993,345,536 bytes) with two separate release test executables on an Apple M2 Pro, 16 GiB RAM, macOS 27.0.1, local SSD. The previous handler was taken from `d7621b96`. The operating system's file cache was left as-is. Peak resident memory measures the whole test process across its three runs, using macOS `/usr/bin/time -l`.

| History persistence | Run 1 | Run 2 | Run 3 | Median | Peak resident memory |
| --- | ---: | ---: | ---: | ---: | ---: |
| Full SQLite catalogue read | 17,095.848 ms | 18,010.677 ms | 18,249.587 ms | 18,010.677 ms | 3.51 GiB |
| Indexed source and owner evidence | 4.985 ms | 0.731 ms | 0.627 ms | 0.731 ms | 30.63 MiB |

The median fell by about 24,600× on this fixture. Larger personal histories, pending albums and concurrent writers can change write latency. The benchmark measures a newly initialized personal store and one track without a retained conclusions document. Indexed history keeps the stored fingerprint from playback preparation when the same file size and precise modification time are confirmed. An analysis finished during playback supplies evidence from the next opening. Only relocation based on a known fingerprint needs to read conclusions again while saving history. The benchmark does not include playback setup or complete App performance.

### Populated history and concurrent writes

Use the same fixture and run another ignored test in release mode. Each of three rounds per scenario starts from an identical personal store with 10,000 distinct track counters and matching file identities. Of those tracks, 6,667 have a completed listen and the most recent 500 listens remain in the event log. One scenario uses one writer. The other releases four independent sessions for the same account together. All sessions record a fully acknowledged one-second listen of the fixture WAV with distinct timestamps.

```sh
CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=8 \
AEDE_HISTORY_BENCH_DIR="$fixture" cargo test --locked --offline --release -p aede-server --lib persist_populated_million_track_catalogue -- --ignored --nocapture
```

Per-writer time includes waiting for the data-directory lock. Round time starts when the workers are released and ends once they all return. Seed generation, authentication setup, streaming and verification are outside the timer. Each round checks that all successful writes, and only those writes, appear in the bounded event history and update the shared aggregate counter. It also checks that all original counters are retained. A writer that exceeds the lock wait is counted separately. Durable writes may take longer than the WebSocket's confirmation deadline because this test calls the writer directly.

Both release harnesses used the compiler overrides above. The populated seed occupies 6,942,687 bytes.

| Scenario | Full SQLite catalogue read | Indexed source and owner evidence |
| --- | --- | --- |
| One writer, median time to save | 15.711 s | 161.5 ms |
| Four concurrent writers, median round time | 16.292 s | 689.2 ms |
| Four concurrent writers, writes saved across three rounds | 3 of 12 | 12 of 12 |
| Four concurrent writers, lock waits that expired | 9 | 0 |

In each concurrent round, the first write with the old code held the data-directory lock beyond the roughly five seconds the other writers could wait. The updated code returned after 157–689 ms per concurrent request, including lock wait. Each write that reported success produced its expected history row and aggregate totals.

## Historical prototype measurements on the Apple M2 Pro

These figures measure the earlier read-only prototype and its system SQLite CLI. The production catalog reader uses embedded SQLite and has a different storage layout. One fresh process per reader and size, five reads per workload, local disk and 16 GB installed RAM. The host also ran development checks during the experiment. All timings are milliseconds and all complete-page hashes matched across the two readers, including the total and row order.

| Tracks | Reader | First page after opening | First page, median | Last page, median | Search, median | Peak RSS (MiB) |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 100,000 | JSON | 2,392.2 | 0.45 | 0.36 | 2,137.6 | 2,307.5 |
| 100,000 | SQLite | 4.6 | 3.27 | 3.21 | 41.9 | 12.4 |
| 500,000 | JSON | 15,395.9 | 2.39 | 2.29 | 10,924.4 | 5,570.4 |
| 500,000 | SQLite | 19.3 | 3.04 | 2.91 | 228.8 | 12.5 |
| 1,000,000 | JSON | 38,665.8 | 4.99 | 4.86 | 22,682.7 | 5,424.4 |
| 1,000,000 | SQLite | 8.5 | 3.44 | 3.11 | 429.5 | 12.6 |

At one million tracks, the source JSON file was 2.20 GB and the SQLite projection was 1.84 GB. Building that projection from the JSON source took 121 s and reached 5.26 GiB peak RSS. The projected SQLite reader used about 13 MiB; this is the memory of the reader workload and cannot be extrapolated to an Aède server that still loads the JSON graph. The first unfiltered page can be faster from a warm in-memory catalogue at smaller sizes, while SQLite gives faster exact search and avoids waiting for the graph on first read. macOS memory pressure and compression can affect peak RSS, as illustrated by the two largest JSON runs.

An independent 1,200-track HTTP fixture exercised the actual Aède route with SQLite enabled, verified nine exact windows or searches against JSON, and rejected a stale index after changing the source file's timestamp. Phémios tests verified one track probe during native and Web synchronization, a jump directly to the final page, bounded eviction and refusal of mixed revisions.

## Home statistics: targeted evidence

On the disposable one-million-track history fixture, the optimized build produced identical Home JSON for an empty account and for 10,000 track counters and 500 retained visits. In three repetitions (median; no HTTP or rendering), a warm full-graph projection plus reconciliation took 383 ms without history and 748 ms with history. The targeted SQLite read plus the same projection took 0.41 ms and 150 ms respectively. Loading the full graph separately took 13.84 s on this run; the indexed path does not do that load. Paths needing legacy reconciliation and supervised accounts still use the full rules.

The opt-in Aède server test `home_statistics_million_track_catalogue` reproduces this comparison with `AEDE_HISTORY_BENCH_DIR` pointing to the same disposable fixture as the acknowledged-history benchmarks above.

## Library browsing: bounded reads

The track browser now counts an empty-text query over the existing year/initial histogram cells, including unknown years if selected. Text searches continue to count from matching tracks. In an isolated in-memory SQLite measurement with one million synthetic tracks, both paths returned 73,556 matches for the same year and initial range. Counting from track rows took about 34 ms; reading the histogram cells and summing the matches took about 0.13 ms. These figures exclude selecting the displayed tracks, server transport and interface rendering.

The completed-only album listening endpoint avoids paging the entire album catalogue for the unplayed ribbon. It uses the same rule as the full endpoint: every track placement must have completion evidence. The indexed fast path reads only the relevant editions and track evidence; supervised sessions and unresolved legacy moves keep the existing filtered reconciliation path.
