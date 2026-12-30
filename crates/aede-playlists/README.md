# aede-playlists

Shared Rust rules for Aède's private playlists and Zénodote's ordered reading lists. Version 0.1.0 uses only the standard library.

- Each owner can keep 128 lists. A list can hold 2,000 entries, including repeated occurrences. Names require nonblank text and accept up to 256 UTF-8 bytes. Comments accept up to 2,048 bytes. Neither field accepts NUL.
- `Update::apply` validates the proposed fields before changing any of them. Missing fields are preserved, an empty comment clears it and an explicit empty sequence removes all entries.
- `without` removes distinct zero-based positions from the original order in one operation. Use `try_without` with a lazy iterator when parsing positions can fail. The first invalid, duplicate or unparseable position stops the edit in request order.
- `insert` accepts a block and `move_entry` uses the destination's final index. The host converts its public position convention at the boundary.

Aède keeps its playlist IDs, owner checks, track references, global store limit, timestamps and backup formats. Subsonic positions are zero-based. Zénodote keeps owner-scoped SQLite rows, edition expansion, revision checks, one-based public positions and JSON exports. Both hosts keep unavailable references.

Run `cargo test --locked --offline -p aede-playlists` in the Aède workspace.
