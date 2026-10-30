# CLI documentation review — latest 50 commits

Review date: 2026-10-30. Source range: `f8108596` through `df872fdc`, inclusive, exactly the latest 50 commits at the start of this task. The current lyrics/booklet working tree and this review's CLI indicator changes are additional uncommitted work, not entries in that range. History is read only.

## Method and findings

Inspect the complete commit/file inventory, the net CLI argument/help changes, current decoder/processing paths and the current bilingual CLI/DSP/integrity manuals. Historical intermediate capabilities are not treated as current support: the current format/admission matrix supersedes them. Forty-six commits touch documentation, and seven touch the CLI source surface; those counts locate the review, but do not prove semantic completeness.

| Contract | Current documentation check and correction |
| --- | --- |
| New playback arguments | `--dsd-output`, `--assume-alac-layout`, `--ramp-ms` and `--dsd-pcm-rate` appear in current argument validation, command help and both CLI play pages. Conflicts with strict/DoP/device-list modes remain explicit. |
| Native format support | The current bilingual DSP format pages distinguish FLAC32 decoding from the narrow 16/24-bit strict output profile, original DoP from DSD PCM clocks, native admitted sources from explicit external fallback, and current codec qualification from historical additions. |
| Optional DSP exposure | The shared filters are real, but the CLI exposes normalization/tone and the minimal preview exposes volume/mute, not the full Phémios effect profile. Both CLI play pages now state that boundary directly; the shared integration plan records how to remove it. |
| Integrity and FLAC32 | Both integrity pages still described the older Symphonia FLAC decoder and refused correlated FLAC32/new frame headers. Corrected to the admitted shared reference decoder and its retained original-integer MD5. CRC, decoded MD5, complete source EOF and actual device output remain separate evidence. |
| Album booklets | The server contract existed in the working tree, but the CLI had no marker. Human album views now use the same core album discovery; both album command pages document live `📄`/unknown hints and undecorated machine titles. No automatic PDF launch is added to the terminal. |
| Analysis/spectra and image selections | Current guides retain explicit analysis/spectral commands, report/cache provenance, per-track/member selection and original exports. Decoding support does not make FLAC-specific checks meaningful for every format. The DSP integration plan must preserve original-source analyses. |

This is a source/contract review with targeted corrections, not a proof that every prose sentence or every platform/provider behavior has been exercised. The authoritative gate additionally checks command/route documentation coverage, links and the current behavioral suites. Installed Apps, published client pins and hardware behavior require their own acceptance.

## Commit inventory

Each row was considered against the latest contract, not just documentation committed alongside it. Internal fixes and source integration do not invent new CLI controls. Superseded editorial-only changes do not add current format guarantees.

| Commit | Reviewed scope | CLI source touched | Documentation touched |
| --- | --- | --- | --- |
| `df872fdc` | DSD metadata reuse | No | Yes |
| `dd4c5d0b` | Unrounded EQ validation | No | Yes |
| `2f3fde97` | Waveform final-packet/EOF budget | No | Yes |
| `593b11ac` | Shared waveforms and disc analysis | No | Yes |
| `7a9dee9b` | Shared selectable parametric EQ | No | Yes |
| `87aa0a4d` | Consolidated format documentation | Yes | Yes |
| `322b7fd3` | Cancellation PID framing | No | No |
| `f263d0fc` | Qualification boundaries | No | Yes |
| `d9730eca` | Image-member cancellation | No | Yes |
| `62268a65` | Native profiles and data-image exports | Yes | Yes |
| `32419821` | SACD selections/exports and CLI clocks | Yes | Yes |
| `db66578d` | Shared ramp API | No | No |
| `c93852fe` | Ogg FLAC, DST and SACD decode | No | Yes |
| `0da5573f` | Superseded editorial notes | No | Yes |
| `cba0c742` | Container-origin admission | No | Yes |
| `676bb6cb` | Recoverable device underruns | No | Yes |
| `0d4e8d31` | Surround roles and representation | No | Yes |
| `c98d7223` | AAC timing and FLAC completion | No | Yes |
| `0245461f` | Packet/completion checks | No | Yes |
| `9306a2ee` | Cache provenance invalidation | No | Yes |
| `744b74d9` | Expanded native format profiles | No | Yes |
| `26b7d34e` | Optional preventive gain/FIR/crossfeed/protection | No | Yes |
| `82cefccf` | Continuous shared PCM processing | No | Yes |
| `d8b2930f` | Native PCM start ramps | No | Yes |
| `01f11a05` | DoP restoration and retirement | No | Yes |
| `62826f9a` | CLI DoP controls before admission | Yes | Yes |
| `651891e1` | Reviewed audio source integration | No | No |
| `222c1bd5` | DoP preparation rollback | No | Yes |
| `c12581b2` | DoP seek target preservation | No | Yes |
| `1ead6f11` | Authenticated original-DSD transport | No | Yes |
| `b99eecc7` | Bounded native original-DSD output | No | No |
| `c5b41b67` | Measurement caches and spectral commands | Yes | Yes |
| `1850e14b` | Float WavPack/ALAC/terminal packet checks | No | Yes |
| `ca97b2a2` | CLI native DoP support | Yes | Yes |
| `2170d170` | Surround consumer integration | No | Yes |
| `d88c6870` | Native multichannel Opus/ALAC | No | Yes |
| `f61035ed` | Aligned audio source integration | No | Yes |
| `f9648781` | DSD catalogue facts vs PCM admission | No | Yes |
| `371543af` | Native codec/platform qualification | No | Yes |
| `e8331151` | Historical APE source integration | No | Yes |
| `faadbee4` | Historical APE decoder admission | No | Yes |
| `e0ba6614` | Locked source integration | No | Yes |
| `660a1fed` | Exact APE PCM16/CUE API | No | Yes |
| `2ca18dc8` | Native AAC-LC MP4 admission | No | Yes |
| `c832f86f` | WavPack/Musepack and historical Speex admission | No | Yes |
| `066888fd` | ALAC boundaries | No | Yes |
| `e4112e0d` | DSD filter boundaries | No | Yes |
| `1c915334` | Native Opus and qualification | No | Yes |
| `b30ea563` | Rust DSD spectral inputs | Yes | Yes |
| `f8108596` | Shared native DSD decoding | No | Yes |

## Canonical references and verification

- [CLI playback](../cli/play.md) and [French playback](../fr/cli/play.md).
- [Supported formats](../dsp/formats.md), [optional effects](../dsp/effects.md), [current shared profile](../design/playback-effects.md) and [planned integration](../design/playback-effects-roadmap.md).
- [Integrity](../integrity.md) and [French integrity](../fr/integrity.md).
- [Albums](../cli/albums.md), [album details](../cli/album.md) and [booklet contract](../design/album-booklets.md).

The new CLI end-to-end regression first failed because human album views omitted the PDF marker, then passed with shared core discovery. It checks additions/removals without rescanning, unrelated PDFs, album/artist/list views, unchanged source PDF bytes and raw JSON/CSV titles. Shared core/API tests retain multi-disc/exclusion/identity/access behavior. The complete root gate passed 3,424 Rust cases, Clippy, Rustdoc, helper/terminal checks, command/route coverage, bilingual site validation and the optimized CLI build; evidence is recorded in [current state](current-state.md); no newly proposed DSP or universal hash feature is described as implemented.
