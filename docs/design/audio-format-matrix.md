# Audio decoding and external-tool removal

## Scope and source of truth

This is the step-1 inventory for the shared audio work across Aède, FlacCompagnon and Phémios. It separates catalogue recognition, PCM decoding, spectral rendering and device output. A filename extension or successful tag read is not evidence that its audio is decodable. The [DSD design](native-dsd.md) defines the first native DSD profile; [shared audio](shared-audio.md) defines the ownership boundary and [spectrograms](../spectrograms.md) defines image publication.

The tables describe the **local source candidates**, not the currently installed Apps. The DSD APIs and Rust spectrogram integration are committed locally but not yet published together. Stable-source build preparation still selects published Aède 0.7.5; the existing dependency pins have not been replaced by sibling-checkout paths. Publication must follow the order described in the DSD design.

The follow-up includes removing the experimental CLI player's `ffplay` dependency while preserving local output on the shipped musl targets. Conversion/encoding, acoustic fingerprinting, downloading, enrichment and operating-system media tools remain outside the decoder-removal criterion. They must not be mistaken for playback/spectrogram dependencies.

## File formats and codecs

**Native** means in-process decoding, not native DSD output, strict bit-perfect output or physical gapless acceptance. **Compatibility** means an optional FFmpeg subprocess. **Unsupported** means an explicit error; it does not mean a new compatibility path should be invented. FlacCompagnon's preview uses the shared reader, whereas its original-integer analysis remains separate.

| Container / codec | Catalogue in Aède | Aède / Phémios catalogue PCM playback | FlacCompagnon minimal preview | Spectrograms: Aède / FlacCompagnon | External dependency still relevant |
| --- | --- | --- | --- | --- | --- |
| Native FLAC, ordinary integer precision | Native tags, STREAMINFO duration | Verified native reader, original-integer MD5 at complete EOF | Shared native reader | Native / native | None for qualified profiles |
| Ogg FLAC | Native STREAMINFO/comments/artwork indication | Shared native reader, independent PCM16/24/32 references | Shared native reader | Native reader admitted in Aède / FC extension/adaptor qualification remains separate | Bounded metadata windows; no decoder subprocess for shared playback |
| FLAC 32-bit independent channels | Native tags | Native reference decoder with original MD5 | Shared libFLAC | Native / native shared PCM | No decoder subprocess |
| FLAC 32-bit correlated stereo (33-bit side channel) | Native tags | Native reference decoder with original MD5 | Shared libFLAC | Native / native shared PCM | No decoder subprocess; real original-PCM regression |
| WAV PCM, AIFF/AIFC PCM | Native readers | Native integer and float PCM | Shared reader | Native / native | Six-channel 16/24/32 integer and float32/64 reference coverage; unsupported compression stays explicit |
| MPEG layers I/II/III | Native tags; codec follows actual layer | Native for admitted streams | Shared native reader | Native / native | No decoder subprocess for qualified profiles |
| Ogg Vorbis | Native first-link tags and aggregate duration | Shared native sequential-link reader | Shared native reader | Native / native | Sequential complete links, unique serials, unchanged clock/layout; bounded full compressed-page validation at opening |
| Ogg Opus | Native tags and pre-skip | Shared native family-zero/family-one profile first; compatibility outside it | Shared native family-zero/family-one profile, 1–8 channels | Native first / native for the admitted profile | Multistream is native; chained/unknown-length and other unqualified mappings retain explicit boundaries |
| AAC-LC in ADTS or MP4/M4A | Native MP4 or Lofty ADTS metadata; known LC config supplies layout | Native for qualified MP4 edits; compatibility on other open failures | Shared native reader for the admitted profile | Qualified native MP4/ADTS first / shared native analysis | MP4 mono/44.1 kHz and stereo/48–96 kHz references include explicit delay/padding, counted duration and native seek; unknown/complex edits retain Aède compatibility |
| HE-AAC v1/v2 in M4A | Native configuration metadata | Scalar rusty_aac, shared priming/padding | Shared native reader | Native / native shared PCM | Real AudioToolbox stereo references; implicit format changes/unknown layouts/complex edits stay explicit |
| AC-3 / E-AC-3 in MP4 or Matroska | Codec identity and speaker count from MP4 configuration. Matroska metadata requires `experimental-ac3`. | With `experimental-ac3`, shared openjoc frame decoder from mono through 5.1, with checked frames and exact declared trimming | Experimental feature required | Native shared PCM in experimental builds | Atmos objects, 7.1 substreams, dual mono and Blu-ray AC-3 remain unsupported. See [AC-3 admission](native-audio-qualification.md#ac-3-and-e-ac-3). |
| ALAC in MP4/M4A | Native tags/configuration | Mono/stereo and explicit Apple 3–8-channel chan layouts; default-off option to assume Apple standard order only for missing multichannel declarations during playback | Shared reader | Native / native shared PCM | Original PCM16 3–8 channels and new PCM24 six-channel references; explicit contradictions refused |
| Monkey's Audio / APE | Lofty plus virtual MACF signature metadata | Shared native reader | Shared native reader | Native / native shared PCM | Historical mono/stereo; modern integer/float/multichannel with original WAV mask; bounded CRC staging |
| WavPack, integer/float/hybrid | Lofty, true source losslessness | Shared native 1–8-channel PCM | Shared reader | Native / native shared PCM | Explicit .wv/.wvc pair supported by library; no automatic catalogue discovery or WavPack DSD |
| Musepack SV7/SV8 | Lofty metadata | Shared native mono/stereo | Shared reader | Native / native shared PCM | Independent SV7 and SV8 references; reference reader below 2 GiB |
| DSF or uncompressed DFF, DSD64/128/256/512, 44.1-kHz family, one through six named channels | Native source clock/one bit/exact duration | Native listening → 88.2-kHz PCM by default; optional 176.4/352.8 kHz | Same listening profile | Native measurement profile / same | DoP framing verified in software; device/platform acceptance separate |
| Other uncompressed DSD clocks/layouts | Container admission and metadata are separate from native capability | Explicit native refusal | Explicit native refusal | No general Aède spectral promise / existing optional compatibility profile | FFmpeg remains optional for applicable FC analysis/spectrogram profiles |
| Matroska / WebM audio | Native EBML signature, selected audio codec and tags | Shared native reader with codec delay/discard handling | Shared reader | Native / native shared PCM where admitted | FLAC/ALAC/AAC/PCM/Vorbis/Opus references; unsupported codecs explicit |
| DST-compressed DFF | Native one-bit source metadata and counted duration | Shared scalar DST64/128/256, one through six named channels | Shared reader | Shared measurement PCM available; legacy FC metadata adapter qualification is separate | No decoding executable; optional original-bit CRC verified |
| SACD ISO, raw DSD / DST | Separate preferred-area tracks over one physical image | Checked native per-track PCM/DoP, source-relative seeks and queues | Shared native reader | Measurement reader available; whole-image reports are not child-track measurements | Individual original-bit DFF exports/copies, explicit PCM24 FLAC/WAV conversion plans at 88.2/176.4/352.8 kHz and destination playlists; direct library M3U and renderer transport refuse; native platform/hardware acceptance remains separate |
| Blu-ray folder, LPCM | Playlist chapters as separate tracks over one physical playlist | Shared native reader, 48/96/192 kHz, one through eight channels, exact chapter boundaries | None | Chapter waveforms available; no spectrogram or whole-file analysis route | Individual exports are refused; AC-3, TrueHD and DTS programmes are reported as unsupported; see [Blu-ray programmes](bluray-programmes.md) |
| Data ISO 9660 / Joliet / Rock Ridge / UDF 1.02 | One physical image with separately identified ordinary audio members | Selected member staged privately for its existing native PCM decoder | No shared image-filesystem preview route | Member waveforms available; whole-image measurements are not member analyses | Direct original-member byte exports and ordinary conversion recipes; newer UDF revisions, nested images and native-platform acceptance remain separate; see [data images](data-images.md) |

Ordinary PCM readers validate the actual sample rate, channel count/layout and finite complete frames. They do not promise all profiles a codec specification could encode. Native FLAC's MD5 verdict is about original integer samples; f32 spectral/preview PCM must not replace that integrity path. DSD duration is based on source bits, while transport/seeking uses the derived PCM frame rate.

### Analysis is a separate contract

FlacCompagnon's original-integer FLAC path and its admitted Symphonia PCM paths provide full analysis without FFmpeg. Codecs outside native admission do not gain FC analysis support merely because Aède can decode them externally for playback or images. The candidate shared Opus factory now supplies the admitted complete mono/stereo profile to analysis as well as preview and spectral paths. AAC-LC MP4 analysis uses the shared admitted edit window and counts its playable frames; ADTS without original-length metadata retains coded PCM length. See [AAC admission](shared-audio.md#candidate-aac-lc-mp4-input) for its explicit profile and compatibility boundaries. Native DSD analysis uses the shared **measurement** profile; other applicable uncompressed DSD profiles retain the existing optional FFmpeg visitor. Header-only reports and codec recognition are not successful complete decodes. Checks such as original FLAC MD5, effective precision, stereo and lossy/transcode detection each retain their existing applicability rules; no table entry makes every check applicable to every format.

Explicit Opus/MP3 exports in FlacCompagnon reuse the shared `RateConverter` when their codec rate differs from the source. This filters before decimation, preserves the ceiling of the resampled frame count and admits the existing 8–384 kHz converter profile; outside it the export fails explicitly. The file conversion adapter is in FC services; its filter remains in Aède's DSP crate. Encoding and whole-file conversion memory remain outside the progressive playback/spectrogram contract.

## Other Phémios sources

| Source | Decoder / transport | FFmpeg or FFprobe | Boundary |
| --- | --- | --- | --- |
| Physical CD-DA; CUE/BIN | `phemios-cd`, exact stereo PCM16 at 44.1 kHz | Neither | Temporary local sources, bounded sector reads, existing transport/output |
| CUE/WAV PCM16 or CUE/FLAC | Symphonia in `phemios-cd` | Neither | Stereo 16-bit 44.1 kHz, integral 588-frame sectors, total ≤120 minutes |
| CUE/APE | Pinned read-only descriptor, shared native PCM16 reader | None for admitted APE 3.80–4.10, including prefixes up to 1 MiB; pre-3.80/out-of-budget profiles are explicitly unavailable | Same CD-quality contract; conversion is not implicit |
| Radio and podcast streams | Existing Phémios media-element/Web Audio transport; stream formats depend on the browser/webview | Neither launched by this transport | Platform codec availability is separate from catalogue/native-file capability |
| Web demo / WebAssembly | Browser decoding plus the existing Rust DSP adapter | Neither | WASM DSP is not a native file decoder; it grants no CD/device or codec parity |
| UPnP/OpenHome/Cast/SlimProto originals | Aède selected-original transfer | No host decode implied | Renderer codec support, account leases and device acceptance remain separate |
| HQPlayer output | Existing explicit external output route | Not an FFmpeg replacement | Receiver capabilities and source/owner cancellation contracts remain authoritative |

## Executable call sites

| Owner and source | Purpose | Removal decision |
| --- | --- | --- |
| Aède `playback/decoder.rs`, `decoder/ffmpeg.rs` | Optional Opus/AAC/ALAC PCM | Replace codec by codec, preserving delay, padding, channels and progressive cancellation |
| Aède `spectrum.rs`, `spectrum/legacy.rs` | Unsupported-codec PCM; Rust performs FFT, labels and PNG | Reuse new shared/native decoders before dropping each compatibility selector |
| FC `decode/dsd.rs`, `pipeline/dsd.rs` | Existing non-native DSD measurement profiles | Extend shared DSD admission only after filter/layout qualification; never substitute the listening low-pass for measurements |
| FC `spectrogram.rs`, native `commands/analysis.rs` and `spectrogram.rs` adapters | Lazily resolve FFmpeg only for applicable DSD compatibility | Ordinary PCM and admitted native DSD already avoid discovery/spawn |
| Phémios `phemios-cd/src/ape.rs` and `ape_header.rs` | APE characteristics and exact CUE PCM | Native descriptor gate plus shared original PCM16; no external probe/decoder. Historical 3.80–3.98 uses the approved shared SDK; out-of-profile sources remain explicit refusals |
| Aède `playback/output.rs` | Experimental CLI `ffplay` output | Follow-up includes native musl output and packaging; do not remove this fallback before its replacement is qualified |
| Aède copy/fingerprint tools and explicit conversion workflows | Encoding or acoustic fingerprint extraction | Excluded; no claim that every use of FFmpeg in the repositories is removed |

No FFprobe is needed by Aède's spectral fallback: the external decoder emits a bounded self-describing float WAV header. It establishes actual rate/channel count rather than trusting catalogue hints. Phémios CUE/APE no longer invokes FFprobe or FFmpeg; profiles outside the shared native gate are explicit refusals. Decoder executables are never automatically downloaded.

An external decoder failure retires the playback or spectral reader. Later reads return an error, and successful EOF stays repeatable only for a cleanly completed stream.

## Corpus and acceptance checklist

Keep existing original fixtures and generators; extend them rather than adding redundant container copies. A listed fixture is software coverage, not acceptance of every stream using that codec. The matrix is complete as an inventory; the global qualification corpus is **not yet complete**.

| Family | Existing evidence | Required before deleting compatibility |
| --- | --- | --- |
| FLAC/WAV/Vorbis/MPEG | Original-integer CRC/MD5 and playback tests plus correlated FLAC32 and six-channel PCM integer/float references | Additional compressed WAV/AIFC codecs and native-platform/hardware acceptance |
| ALAC | Original mono/stereo and Apple 3–8-channel PCM16; six-channel PCM24 with explicit Apple layout | Additional depths/rates/CAF/legacy cookies; explicit contradictions remain refused |
| AAC | Original LC MP4 edit/seek/cancellation coverage, six-channel LC, indexed 7/11/12/14 surround (including front-wide and height), independent HE-AAC v1/v2 stereo | PCE/other height layouts, implicit format changes, independently encoded 960-frame streams, other timing conventions and platforms |
| Opus | Complete original 1–8-channel families zero/one and WebM timing references | Chained/unknown-length streams, other mappings and physical/device acceptance |
| APE | Historical 3.80–3.98 and modern PCM16 references; six-channel PCM24/32/float and stereo big-endian wrapper | Pre-3.80, unrepresented source layouts, broader historical compression/precision corpus and native platforms |
| WavPack/Musepack | Integer/float/hybrid, non-default float exponent, six-channel channel groups and explicit correction pair; independent SV7/SV8 | Automatic companion selection with complete cache identities, WavPack DSD, large-file Musepack backend and platforms |
| DSD | DSD64/128 original references and DSD256/512 exact bits/counts/DSF-DFF agreement/filter/DoP framing | Other layouts/clock families; independent ultrasonic measurements and physical throughput/DAC/platform acceptance |
| Matroska/WebM | Real FLAC/ALAC/AAC/PCM/Vorbis/Opus, delay/padding, lacing, structural truncation and track-specific admission | Other codecs, content encoding/CodecState support, broader muxer/multitrack corpus and platforms |

For every replacement, test ordinary and mislabeled inputs, truncation, huge/inconsistent metadata, exact EOF/duration, channel ordering, cancellation after read/before publication, pause/Stop/seek, source replacement, account/logout retirement and changes of rate/layout between tracks. Keep source-stamped caches and atomic spectral publication. The original file must remain unchanged. A failed or cancelled decoder must not publish a completed analysis/image or start another source.

Require tests that prove the affected native path never calls an external resolver, including with no FFmpeg/FFprobe installed; a resolver spy or isolated child environment avoids mutating global PATH in parallel tests. Keep separate compatibility-reference tests where executables are intentionally present. Verify bounded memory and playback priority before broad performance claims. Native macOS/Windows/Linux execution, Linux musl/ARM64 toolchain acceptance and hardware audio remain separate gates. No App rebuild or release is performed by completing this inventory.

## Next replacement order

1. Native CUE/APE descriptor inspection and shared exact PCM16 are connected for the admitted 3.80–4.10 profile; versions outside that profile are explicitly refused.
2. Shared Opus mono/stereo decoding is implemented in the source candidate after approval to reuse `audiopus`/libopus. Aède playback and both spectral/analysis paths reuse it. Qualify additional Opus profiles separately; retain compatibility meanwhile.
3. Shared AAC-LC/HE-AAC MP4 edit handling and canonical ALAC cookie/timeline admission are implemented in the candidate for the qualified profiles above. Expand the independent corpus before removing compatibility for additional encoders, edits or layouts.
4. Qualify remaining native APE/WavPack/Musepack profiles/platforms, including unqualified historical compression levels/precisions. Shared PCM16 CUE integration now removes its FFmpeg/FFprobe calls; publication and native-platform acceptance remain separate.
5. DSD256/512 are now source-admitted. Qualify remaining layouts/clocks separately, then run the common lifecycle/cross-platform matrix and publish in dependency order.

## Expanded source follow-up

The [2026-10-29 qualification](native-audio-qualification.md) supersedes the narrower historical corpus/next-step entries above. It records the approved AAC/libFLAC integrations, PCM/ALAC/APE/WavPack/Musepack references, DSD256/512, Matroska timing and Speex withdrawal. Safety, source identity and actual hardware acceptance remain independent requirements.
