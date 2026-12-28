# Matroska codec identities and unsigned eight-bit PCM

Source: symphonia-format-mkv 0.5.5 from crates.io, MPL-2.0.
`UPSTREAM-SHA256.json` records the unmodified files.

Recognize the registered `A_ALAC` codec identifier so the existing demuxer
retains the original ALAC cookie and packets. Shared ALAC admission validates
that cookie, its canonical Apple speaker order and its allocation budget.
The real `format-parity/surround-alac.mka` fixture covers the previous missing
codec identity and compares every decoded sample with independent source PCM.
The PCM integer mappings also recognize unsigned eight-bit samples for both
`A_PCM/INT/LIT` and `A_PCM/INT/BIG`, as required by the Matroska codec mappings.
Byte order does not change a one-byte sample. Owned eight-bit PCM references
cover recognition, normalization, exact length and unchanged source bytes.
`A_AC3` and `A_EAC3` map to Symphonia's shared AC-3 identity. The shared decoder
takes the syntax, speakers and clock from the first frame, not the container.
No other demuxer behavior or dependency version changes in this patch.
