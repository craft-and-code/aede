# Embedded SQLite catalogue

Aède embeds SQLite through `rusqlite` with the `bundled` feature. Building Aède compiles the SQLite C source together with the Rust application. The shipped engine opens the catalogue directly. Phémios continues to use HTTP and needs no SQLite library of its own.

## Select SQLite for a data directory

```sh
aede migrate-sqlite --data /path/to/aede-data
```

Run this once with the updated Aède executable. It validates the legacy catalogue and publishes `catalog.sqlite3` in the data directory. It keeps the original `catalog.json` as a snapshot from before migration and preserves independent conclusions. The same command on an empty data directory selects SQLite before the first scan. Subsequent CLI operations and the server use SQLite for that directory. Portable JSON backup and restore use the same format for both stores. Reset clears the active SQLite catalogue while preserving the storage choice.

## Storage and track reads

Aède writes versioned catalogue rows and search and association indexes into a private staging file. A single SQLite transaction commits the graph and indexes together before publication. Current graph writes replace the complete database. Allow room for the original JSON and a second SQLite file during publication. Existing SQLite catalogues install the additional association indexes once, through `migrate-sqlite` or at startup.

The server opens the catalogue header and starts without decoding the full graph. The library summary, presentation pages for artists, albums and global tracks, and label reads select their rows from SQLite. They use the existing presentation rules, including live artwork availability and source evidence. Other routes still load the graph on demand where required, including supervised-account projections.

Phémios uses the existing track API and keeps a small cache of visible pages. A track probe tells the native and Web synchronization code when to leave tracks out of its full snapshot. The snapshot marks tracks as available on demand so a reconnect can resume paging without expecting a full track cache. The catalogue revision keeps a synchronization from mixing pages from different writes in the same scan second. Without a server connection, that source cannot browse the complete track list. The track filter histograms still derive their counts from cached tracks.

For a catalogue that advertises `catalogue_on_demand`, the native and Web clients probe one artist row, keep the totals, year range and publication revision, then discard the row. The Artists, Albums, Compilations and Boxsets views read bounded pages, and artist and label details read their album pages separately. Direct album and artist links can request one row by reference. Phémios retains a bounded set of recently requested cards for presentation. Older servers and supervised accounts retain their existing synchronization contracts and budgets. Independent stores for accounts, annotations, conclusions and source data are outside the catalogue migration. The shared local DSP preset library uses its own `library.json`. Portable JSON imports and exports retain their formats.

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

Before indexed presentation, Aède hydrated the full graph at startup. Apple M2 Pro, 16 GB RAM, macOS 27.0.1, local SSD. Two runs per format used the same release executable and synthetic catalogue (1,000,000 tracks, 83,334 albums and 8,334 artists). All four requests returned the expected total and the same first 50 rows in the same order.

| Catalogue | Run | Catalogue loaded, HTTP status | First 50-track page | Peak RSS |
| --- | ---: | ---: | ---: | ---: |
| JSON | 1 | 38.376 s | 38.388 s | 7.93 GiB |
| JSON | 2 | 39.576 s | 39.651 s | 8.20 GiB |
| SQLite | 1 | 47.456 s | 47.462 s | 7.04 GiB |
| SQLite | 2 | 46.665 s | 46.687 s | 6.85 GiB |

The one-time migration took 137.94 s. It retained the 2.20 GB source JSON and produced a 3.94 GB SQLite file including the search index. SQLite reduced peak resident memory in this run but took about eight seconds longer to start. Both formats still build the complete in-memory graph before the server accepts requests. The SQLite reader also reconstructs the intermediate JSON tree before decoding that graph. These timings do not qualify a NAS, a real audio library, a full Phémios synchronization or concurrent playback. Peak RSS does not measure compressed or swapped memory.

## Indexed presentation at one million tracks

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
