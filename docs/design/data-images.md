# Audio files inside data images

Data ISO images are distinct from SACD images. The read-only filesystem adapter admits ISO 9660, Joliet, Rock Ridge and UDF 1.02 with 2,048-byte logical blocks. The existing audio readers determine each member's codec, metadata and native playback limits; an audio suffix alone does not establish decodability.

## Catalogue and source identity

One physical image remains one `AudioFile`. Each admitted ordinary audio member creates a separate Track/Recording with an exact internal name and its own metadata and duration. Stable track references combine the physical image identity with that internal coordinate. Internal names are never passed to the host filesystem as paths to existing files.

The format-3 catalogue retains the image filesystem metadata and member selections. Loading rejects absent, duplicate, traversing or inconsistent selections. Unchanged image snapshots can reuse their metadata; a changed unsupported image is reported rather than silently retaining stale child tracks. Whole-image analyses and measurements do not become measurements of every child. Member playback can use its own retained ReplayGain tags without learning a whole-image gain.

Track normalization keeps the selected member's own ReplayGain/R128 policy. Album normalization requires complete album-scope tags for the selected programme or catalogue edition. If a group includes an image or CUE member, missing or partial album tags leave the whole group unchanged; whole-file reports/caches do not replace member evidence and no programme capture starts. Separate editions within one image remain separate groups, while an explicit whole-selection programme remains one group. Member tags read from the catalogue are checked against their physical source before the group's gain is admitted.

Local album playback also checks the current CUE intervals for every selected member before choosing or reusing the album gain. Title edits with unchanged intervals remain admissible.

Ordinary image members derive their release date and year from their own `originaldate`, then `date`, using the earliest announced year within an edition. A missing member date stays unknown rather than inheriting a container date. CUE selections retain their explicit sheet-date priority and ordinary files retain their existing original-date precedence. Missing-tag diagnostics likewise inspect each selected member’s cached tags while keeping the physical source path, size and timestamp. Existing catalogue dates are rebuilt by the next ordinary scan, using cached member metadata for unchanged images.

## Reading and export

Playback resolves the member in the current catalogue view before opening an image or CUE source. If that view lacks the selected member, playback requests a rescan.

Metadata inspection and PCM playback stream the selected member to a private, automatically removed regular temporary file because the existing audio parsers require one. Staging has bounded memory, checks the source snapshot and supports cancellation between chunks and after the final read/flush. A pending cancellation cannot return a successful staged member. It can require temporary disk space equal to that member's encoded size. The complete image is never extracted. PCM decoding, source-relative seeks and waveform generation then reuse the ordinary codec contracts.

Original exports read the selected member's checked extents directly, retaining its complete encoded bytes and tags. Copy plans preserve internal folders beneath `<image>.files/`, keep the member's encoded size separate from the image size and remap destination playlists to individual outputs. Conversion stages only the selected member and follows the existing source-losslessness, encoder and output-format rules. Publication rechecks source identity. Verification compares original bytes directly with the selected member using bounded buffers. Checking an existing conversion still requires a fresh encode. An export must not replace its source image. Authenticated original-media requests use the selected member length and byte coordinates, with the existing access and revocation rules.

A direct library M3U cannot name a member as an ordinary host file and is refused. Network-renderer and full analysis/spectrogram capabilities do not follow automatically from member PCM playback. Source audio, tags and images remain unchanged.

## Admission limits and evidence

Bridge images select UDF when present, rather than duplicating tracks across namespaces or falling back after an unsupported UDF failure. Newer UDF revisions, nonphysical/multiple UDF partition mappings, unsupported allocation descriptors, nested optical images, symlinks, ambiguous names and out-of-image extents are not treated as ordinary audio members. Directory depth, entries, metadata allocations and internal-name sizes have explicit bounds. SACD signatures retain the separate native track reader.

Owned ISO/UDF fixtures cover independent writer output, Unicode names, bridge selection, Rock Ridge names, multiple extents, catalogue roundtrips/rescans, original PCM agreement, cancellation, stale coordinates and unsupported UDF replacement. Export regressions compare original bytes, conversion PCM and resumed outputs, including HTTP ranges crossing extent boundaries and session revocation. Fixture hashes and the generator are retained in `crates/aede-core/tests/data-images/`. These are source-level software checks; they do not establish every filesystem producer, hostile-input corpus, large-image throughput, native Windows/Linux execution, installed-App coherence or physical-output acceptance.

See [the audio format matrix](audio-format-matrix.md), [copy](../cli/copy.md) and [SACD catalogue selection](sacd-catalogue.md).
