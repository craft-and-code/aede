# aede-convert

Aède and Zénodote share the lifecycle of a derived export. The only runtime dependency is [aede-copy](../aede-copy/README.md). Each application chooses its sources, checks permissions and watched roots, estimates space, assigns the final filenames and supplies its own format-specific encoder.

## Calling the library

1. Supply an existing canonical base and a relative output path. Use the same portable placement and volume checks as an original copy.
2. Call `run` with the source, paths, options, an admission function and an encoder. Admission runs inside the source snapshot even on a fast resume. Use `run_with_input` to pass validated properties or an opened container from admission to the encoder. Rejection precedes directory creation. The encoder receives a fresh private staging path with the final extension. Its verification flag is set for either kind of checked operation. Return an error if generation or format verification fails.
3. On success, report `Wrote::Copied` or `Wrote::Skipped`. Only `replace` authorizes replacement of a regular file. New outputs use exclusive hard-link publication. Errors leave the source and any previous export alone.

A plain resume accepts a nonempty regular file without running the encoder. Aède also applies `resume` after its own catalogue preflight so an already completed audio export needs no encoder or second read of the source. Zénodote checks the scanned digest before accepting any resume.

With `verify_existing`, regenerate privately and compare the actual bytes of the derivative against the previous export. This requires a reproducible recipe, including timestamps and encoder settings. A mismatch fails and retains the old file. The source must still match its original snapshot after comparison. Aède can use the same `check_existing_derivative` with a separate source guard for disc images and SACD selections.

Replacement checks the observed target again after encoding. A competing write or a removed target causes an error. Checked resume validates the original staging directory before accepting a match, then checks the destination again after confirming the source. It may accept an identical output published concurrently when there was no previous target.

Keep source and destination trees under trusted control. The shared [staging limitations](../aede-copy/README.md#transferring-originals) apply. This crate has no catalogue, network client, external command launcher, audio codec or book parser.
