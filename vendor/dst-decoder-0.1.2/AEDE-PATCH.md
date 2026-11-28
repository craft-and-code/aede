# Reviewed scalar DST dependency

Published dst-decoder 0.1.2 archive SHA-256: `0d22ef63dfde0eac89eca20926f8bb64eec4bf12016647274a51d3bb11f6147c`. Source: https://crates.io/crates/dst-decoder/0.1.2.

The local Cargo manifest pins anyhow 1.0.103 (fixing RUSTSEC-2026-0190) and makes the upstream x86 SIMD implementations opt-in behind `simd`. Aède never enables this feature, including in its all-features profile: the scalar implementation is compiled on every target. The scalar build also forbids unsafe Rust at the crate boundary. No decoder algorithm is changed. The upstream Apache-2.0 license and the ISO/Philips notice in README.md are retained. The notice applies in addition to the declared crate license; no patent clearance is asserted.

Original and patched file hashes are verified by tools/native_codec_tests.py.
