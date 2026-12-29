# aede-history

Shared, dependency-free history rules for Aède and Zénodote.

- `HISTORY_LIMIT` is the maximum recent event count per owner and journal. `retain` trims an oldest-first vector without changing equal-time ordering or evicting another owner. Zénodote applies the same limit in SQLite with an owner predicate and stable sequence.
- `Counts` updates visits and completions independently of the bounded journal. Undo requires a retained event. The host resolves the owner, records elapsed time and persists the counters and event atomically.
- `ago` formats elapsed seconds for the two CLIs. Each host supplies its own clock.

Aède keeps its native play, scrobble and audio evidence formats. Zénodote keeps reading statuses, page and EPUB anchors, and bookmarks. The initial local version is 0.1.0.

Run `cargo test --locked --offline -p aede-history` from the workspace.
