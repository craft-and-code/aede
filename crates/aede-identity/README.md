# aede-identity

Both catalogues need to decide whether a name identifies one person. `Names<K, I>` indexes canonical spellings and aliases under keys supplied by the caller. Repeating the same claim for the same ID has no effect. A canonical spelling wins over aliases. Conflicting claims of equal priority return `Match::Ambiguous`, even if the same ID is seen again later. A missing spelling returns `Match::Missing`.

Use `resolve` when the caller can explain a conflict. Use `unique` to accept only a single supported match. The index borrows strings or owns keys and has no dependencies.

Aède handles artist spelling normalization, MusicBrainz evidence, filing decisions and catalog rebuilds. Zénodote stores local people, pen names and explicit file and role choices in SQLite. Neither host infers a relationship between two people from a shared alias.

Run `cargo test --locked --offline -p aede-identity` from the workspace. Version 0.1.0 is shared through local Cargo paths.
