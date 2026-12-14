# Native codec sources

These are upstream C/C++ sources/public headers (with the documented Musepack arithmetic patches below), compiled statically only by `aede-audio`'s `decode` feature. The approved adapter is in `../native`; no codec executable is distributed, downloaded or called. No assembly, native codec threads, filesystem filenames or Musepack ReplayGain is enabled by the adapter. The source archives contain encoders too; only the library source list in `../build.rs` is compiled, never their CLI applications. WavPack’s public library components include encoder internals; Phémios/FlacCompagnon expose only decoding through this adapter.

| Component | Source archive | Archive SHA-256 | Licence |
| --- | --- | --- | --- |
| libFLAC 1.5.0 | <https://downloads.xiph.org/releases/flac/flac-1.5.0.tar.xz> | `f2c1c76592a82ffff8413ba3c4a1299b6c7ab06c734dee03fd88630485c2b920` | BSD-3-Clause, `flac-1.5.0/COPYING.Xiph` |
| WavPack 5.9.0 | <https://www.wavpack.com/wavpack-5.9.0.tar.xz> | `b5291bc4e6d69ebbd3da3800c5bf4a70f19bb92679b23e09b3b612c1e648d1ff` | BSD-3-Clause, `wavpack-5.9.0/COPYING` |
| Musepack r475 | <https://files.musepack.net/source/musepack_src_r475.tar.gz> | `a4b1742f997f83e1056142d556a8c20845ba764b70365ff9ccf2e3f81c427b2b` | BSD-3-Clause, `musepack_src_r475/libmpcdec/COPYING`; Zlib notice retained in `common/huffman-bcl.c` |
| Monkey's Audio SDK 13.43 | <https://monkeysaudio.com/files/MAC_1343_SDK.zip> | `3fd1c60f994daba536902f30b1bebc2235099c8b8a039d8b37d9d27d4827e0ca` | BSD-3-Clause, `monkeys-audio-13.43/License.txt` |

The Musepack official archive was unavailable through its host. The identical archive was obtained from <https://pkg.mxe.cc/pkg/musepack_src_r475.tar.gz>; its MD5 also matches the official source page's `754d67be67f713e54baf70fcfdb2817e`. `sha256.json` records each retained original upstream file's SHA-256. The separately recorded patched-file hashes are in `patches/sha256.json`. Compare against freshly verified archives before upgrading; do not patch vendor files silently. Updates require native reference/malformed-input/cancellation tests and platform release checks.

The Rust APE decoder is the separately locked `ape-decoder` 0.3.2 dependency (MIT OR Apache-2.0), not vendored here. `../THIRD_PARTY_NOTICES.txt` retains these licences for redistribution. Include that file with all binary distributions that enable decoding; clients can also access it through `aede_audio::native::THIRD_PARTY_NOTICES`. This does not replace the dependency inventory of the rest of an application.

## Dependency qualification


Musepack r475 is old and unmaintained: VLC [removed its libmpcdec integration](https://mailman.videolan.org/pipermail/vlc-commits/2026-April/073041.html) citing library quality. This candidate's successful SV8/reference/bounds/cancellation tests do not constitute a complete C security qualification. Before publication, require malformed-packet sanitizer/fuzz evidence and native target qualification, or replace this backend. No unproven adapter vulnerability is inferred from VLC's decision.

## Musepack include compatibility

Only the BSD libmpcdec source/public headers and its required CRC/Zlib helper are retained. Unused common encoder sources and LGPL generic math headers from the larger Musepack archive are omitted. The decoder's two `mini` call sites operate on byte/enumeration counts. An original, independently written integer minimum/standard-absolute-value helpers in `../native/mpc/minimax.h` supply that include name; it is not copied from or derived from the upstream generic math header. The admitted reader already caps these counts within its signed-32-bit file profile. This keeps the build from importing the archive's unrelated encoder/math licensing surface. The approved codec implementation remains upstream code under its retained BSD notices.

`python3 tools/native_codec_tests.py` checks retained-source/fixture hashes and verifies the original minimum/absolute-value compatibility helpers. The root gate and CI call this test; Windows runs provenance checks while the standalone POSIX C probes are explicitly skipped. Native Rust fixture tests still compile/use the platform codec libraries.

## Musepack word assembly

`patches/musepack-unsigned-word.patch` marks three operands in the legacy bit reader as unsigned **before** shifting. UBSan reported signed-left-shift overflow while assembling a byte with its high bit set into a 32-bit word, including on the original healthy SV8 fixture. The mask for a 31-bit read had the same signed-literal issue. The local BSD-preserving patch changes integer types, not the decoder algorithm or PCM. `tests/native-c/musepack-bits.c` exercises 31-bit reads across all bit offsets with independent unsigned expected values, and the offline Python gate compiles/runs it under UBSan. The retained source manifest still records the original archive header; `patches/sha256.json` records the exact patched header.

The Rust preflight also rejects seek exponents that cannot form a positive signed 32-bit reference stride, duplicate SH headers, and SO pointers into encoded payload rather than validated packet boundaries. These checks precede C context construction; they do not claim that arbitrary legacy libmpcdec code is now fully qualified.

`patches/musepack-unsigned-enum.patch` also makes the one-bit literal unsigned before constructing enumerative masks. Two mutations of the SV8 reference's audio payload reached a signed `1 << 31` under UBSan. Position 31 is part of the decoder's 32-band mask domain; it needs defined unsigned arithmetic rather than an artificial profile rejection. The independent `tests/native-c/musepack-enum.c` regression verifies all 32 one-of-32 ranks and their exact masks under UBSan. The final header hash includes both patches; upstream hashes and PCM references remain unchanged.

## Musepack demux arithmetic

`patches/musepack-demux-arithmetic.patch` replaces negative signed alignment-mask shifts with typed complements and evaluates seek-table residual scaling in signed 64-bit arithmetic. ASan/UBSan checks reproduced the alignment issue in the SV7 path and the residual issue in a longer valid SV8 stream; the short reference has only one seek entry and did not exercise that loop. The separate `tests/native-c/musepack-demux.c` regression checks alignment, positive/negative residuals and a residual whose fourfold scaling exceeds signed 32-bit range, against independently calculated seek positions. The offline Python gate runs all five cases under UBSan. The patch retains the existing decoding/seek algorithm and original upstream source hash; its exact patched-file hash is recorded separately. These checks do not replace the remaining full libmpcdec/platform qualification.

## Native compiler compatibility

`patches/musepack-portable-linkage.patch` leaves the requantization tables defined only in `requant.c` and gives the private bit-count table a name distinct from the standard C `log2` function. This prevents duplicate symbols under ELF linkers and a declaration conflict under MSVC. The existing native C probes exercise strict table linkage and compile with the standard math header visible.

On Windows, libFLAC's own upstream build includes `src/share/win_utf8_io/win_utf8_io.c`. Aède also compiles this exact release file on Windows because libFLAC's compatibility headers reference its UTF-8 I/O symbols. Aède still uses only the callback-based audio interface.

## WavPack integer arithmetic

WavPack is compiled as its own static archive, with `-fwrapv` where the C compiler supports it. Corrupt but structurally admitted predictor metadata reproduced signed addition/multiplication overflow under UBSan before CRC rejection. The flag defines that integer arithmetic as modulo operations while leaving shifts, memory accesses and other undefined behavior checked; it is deliberately not applied to Musepack or libFLAC. The offline public-API regression uses the production WavPack source/flag selection and requires an ordinary CRC failure for the retained mutated cases. Independent integer, floating and hybrid PCM references remain unchanged. Native target/compiler qualification remains required.

## Historical APE SDK

The explicitly approved SDK supplies pre-3.99 decoding that `ape-decoder` 0.3.2 cannot reconstruct correctly (a real 3.97 input fails in its range coder). The retained `Source/MACLib` and `Source/Shared` files are byte-identical to the official 13.43 archive; console/UI sources are omitted. `build.rs` compiles the library, with architecture-specific SIMD flags confined to individual dispatched units and signed-wrap arithmetic for this dependency. No vendor algorithm is copied into the Rust adapter. `native/ape.cpp` is an original read-only public-interface bridge; no file path reaches the SDK. One decoding thread is required, and complete codec frames are staged through CRC checking before publication. The SDK is a native dependency, not a process sandbox.

The archive hash also matches the [Homebrew 13.43 recipe](https://github.com/Homebrew/homebrew-core/blob/ec23cb79f659be7aa35a416349c4c7da0d849ee6/Formula/m/mac.rb). Per-file upstream hashes and the complete licence are retained. A C++11 compiler/runtime is required in addition to C11; musl needs a matching C++ toolchain and statically linked standard library. Normal Cargo decoding never downloads a compiler or SDK. Windows/Linux and architecture release jobs remain separate qualification.

## FLAC and AAC follow-up

Without `flac-encode`, the approved libFLAC 1.5.0 source list compiles only its in-memory decoder dependency. `native/flac.c` consumes original encoded frames and bounded synthetic STREAMINFO, without filenames or subprocesses. Rust retains original-integer MD5 verification before f32 conversion. The local Symphonia 0.5.5 frame/parser patch admits 32-bit headers and preserves incomplete/corrupt CRC framing as errors; it is documented in `../../../vendor/symphonia-bundle-flac-0.5.5/AEDE-PATCH.md`. The separately documented Matroska patch adds the registered ALAC codec identity and unsigned eight-bit PCM mappings.

The approved `rusty_aac` 1.1.0 dependency is pinned, Apache-2.0, with default features and SIMD disabled. It has no runtime dependency. Its configuration, output dimensions, finite PCM and packet budgets remain validated by the Rust adapter. See [format qualification](../../../docs/design/native-audio-qualification.md). Speex source, shims and positive tests have been removed; one encoded input remains solely as a refusal fixture.

## Vorbis reference review

The existing Symphonia Vorbis 0.5.5 dependency is retained at the same version
with a local MPL-2.0 patch in `../../../vendor/symphonia-codec-vorbis-0.5.5`.
It reverses dependent inverse-coupling steps, bounds residue classifications
to the active block/channel rather than spare vector capacity, and refuses
packet crops exceeding produced PCM. The direct optional path dependency
ensures downstream shared-codec users get the correction without relying on
a parent workspace patch. Original and patched hashes, source attribution and
regression evidence are retained alongside the source. The root MPL licence
also applies to these files; this is no additional codec/backend dependency.

## Optional live FLAC encoding

The `flac-encode` feature compiles four additional, unchanged libFLAC 1.5.0 units (`bitwriter`, `stream_encoder`, `stream_encoder_framing`, `window`) alongside the existing scalar decoder support. `native/flac_encoder.c` is the bounded application-owned adapter, not an upstream patch: no files, device access, sample-rate conversion or channel remapping. It accepts one final PCM24/PCM32 grid and refuses nonzero discarded bits before consumption. The native Phémios regression links the actual Cargo-produced archive, includes this ABI's header, decodes every output word independently and checks frame count/clock/layout through its real fMP4/HLS mux. Default decoder-only consumers do not enable the encoder. The retained upstream source hashes and BSD notices are unchanged.
