# Correct Vorbis coupling, residue classes and packet crops

Source: symphonia-codec-vorbis 0.5.5 from crates.io, MPL-2.0.
`UPSTREAM-SHA256.json` records unmodified file hashes.

Apply mapping-zero inverse coupling from the last declared step to the first,
as required by Xiph Vorbis I section 4.3.5. The previous forward iteration
produced incorrect PCM when coupled pairs depend on earlier pairs.
Owned libvorbis 1.3.7 three-, four- and eight-channel Matroska references
exercise speaker roles and compare every sample against FFmpeg.
No version or public API changes are introduced.

Bound each residue classification slice to the current block and channel, not
its reusable vector capacity. A long-to-short block transition previously
could interpret stale spare capacity as additional partitions. Owned real
multichannel fixtures fail before this correction and match independent PCM
afterwards (maximum absolute difference below 8e-8).

Reject crops exceeding a decoded packet instead of clamping away the error.
The factory guard permanently retires that codec failure. Mapping-zero role
resolution stays in the shared adapter, separate from this vendor patch.
The sibling `src/aede_tests.rs` independently verifies dependent inverse
coupling with exact original vectors. Run `cargo test --offline -p
symphonia-codec-vorbis` from the root workspace; no separate dependency
resolution or version upgrade is needed.
