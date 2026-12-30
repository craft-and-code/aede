# aede-fingerprint

Aède and Zénodote share two decisions in their local fingerprint commands. The crate uses only the Rust standard library.

- `Selection::decide` receives the host's checks for a usable stored measurement, a trusted identifier and identifying names. `Unidentified` skips in that order. `Missing` reuses a stored result and measures everything else. `Full` always measures.
- `groups` accepts one validated key and item per selected file. It drops singletons, orders groups by key and preserves the input order within each group. Include the method in the key when comparing more than one type of evidence.

Aède defaults to `Unidentified`. Its [command](../aede-cli/src/commands/fingerprint.rs) owns scope, recording IDs, artist tags, fpcalc and persistence. Its [diagnostics](../aede-core/src/doctor.rs) group non-empty fingerprints with a positive duration. Zénodote defaults to `Missing` so identified editions also participate in duplicate review. It owns file digests, ordered comic pages, text similarity and the SQLite cache. Neither host infers permission to merge files from a match.

Run `cargo test --locked --offline -p aede-fingerprint` for precedence, forced measurement, ordering and separation of evidence types.
