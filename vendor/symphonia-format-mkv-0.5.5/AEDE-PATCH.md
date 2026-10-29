# Matroska ALAC codec identity

Source: symphonia-format-mkv 0.5.5 from crates.io, MPL-2.0.
`UPSTREAM-SHA256.json` records the unmodified files.

Recognize the registered `A_ALAC` codec identifier so the existing demuxer
retains the original ALAC cookie and packets. Shared ALAC admission validates
that cookie, its canonical Apple speaker order and its allocation budget.
The real `format-parity/surround-alac.mka` fixture covers the previous missing
codec identity and compares every decoded sample with independent source PCM.
No other demuxer behavior or dependency version changes in this patch.
