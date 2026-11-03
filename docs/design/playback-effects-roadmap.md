# Shared playback improvements

Source status (2026-11-02): shared playback/profile/session, local-user presets, parametric and graphic 10/15/31-band EQ, independent L/R, analytical curves, frequency/gain/Q point editing, local AutoEq import and explicit cached catalogue access are implemented. Advanced crossfeed including delay/slope, rate-adapted IR inspection, guided relative-magnitude correction with optional microphone capture, produced-PCM feedback, configurable LUFS/output clock/resampling quality/buffering and scoped source/PCM/file integrity are implemented in the common DSP/profile boundary and canonical client UI. Shared native PCM supports conventional layouts through eight outputs, while the explicit original-integer route has an initial exclusive USB CoreAudio backend. Final device quantization/dither is shared across the CLI and clients. The [processing contract](playback-effects.md) describes exact semantics; source availability does not establish installed-App coherence or physical hardware qualification.

| Area | Remaining work |
| --- | --- |
| Equalization | Q width gestures and compatible live transitions implemented; additional bundled recipes remain optional |
| Crossfeed | Delay and slope implemented; additional phase/transient and hardware qualification remains |
| Convolution | Compatible prepared IR transitions and guided relative-magnitude PEQ import/capture implemented; multi-position and phase/IR correction remain future work |
| DSP feedback | Driver callback/playback delay estimate implemented; physical/acoustic calibration remains separate |
| Exact integer route | Shared 16/24/32-bit reader, authenticated integer transport and exact player implemented, with an initial exclusive USB CoreAudio backend; see [integer PCM route](integer-pcm-route.md). Physical output remains separate qualification. |

The following sections retain the design rationale and broader targets. Local-user preset ownership supersedes the initial account-private-storage proposal; a shared local library was selected explicitly.

## 1. Finish the shared playback contract first

Aède owns the filter mathematics in `aede-dsp` and progressive audio/device primitives in `aede-audio`. Sharing a dependency does not activate its optional operations. The `aede-audio::playback` profile/session contract owns reusable parsing, source attribution and final volume/filter sequencing. The CLI, Phémios and FlacCompagnon's profiled `MinimalPlayer` use these shared APIs; hosts supply catalogue/account evidence and lifecycle adapters. Source-only validation and immutable consumer pins are recorded in current-state documentation.

| Responsibility | Target owner | Consumer responsibility |
| --- | --- | --- |
| Equalizer, crossfeed, convolution, peak detection/protection and response calculations | `aede-dsp` | Render returned values; do not implement filters or response curves again in JavaScript |
| Versioned playback profile, output preparation, rate/tone/post-mix sequencing, latency/tail counters and discontinuity handling | `aede-audio` | One session adapter for local decoded input or remote PCM, device selection and transport events |
| Catalogue evidence, owner-private album corrections and authorized source selections | `aede-core` | Supply selected identity/account; no copied catalogue or gain-selection rules |
| Shared local-user preset persistence and profile admission | `aede-presets` / `aede-audio` | Invoke the shared library and render canonical controls; no application-specific preset parser/store |
| Authenticated profile/capability/preset delivery | `aede-server` | Existing connection and typed transport; no second effects-specific service |
| Widgets, file picker, keyboard shortcuts and OS lifecycle | Each client | Present the common controls and errors; no DSP or preset parser per application |

Introduce one versioned `PlaybackProfile` and one prepared-session entry point, with typed capability/control descriptors and a shared codec for persisted/imported settings. Keep the numeric validation in Rust, including validation before narrowing to f32. Generate or consume frontend field metadata rather than maintaining independent range/default tables. The user approved optional reuse of the existing locked `serde_json` library for this implementation. Shared typed descriptors now supply controls, ranges, response data and renderer settings to the canonical UI. The whole-profile boundary accepts these controls without per-effect IPC.

Migrate Phémios' reusable settings/post-mix bookkeeping into that contract, then adapt the CLI and the FlacCompagnon minimal player. Do not move account, Tauri, HTTP or catalogue dependencies into the low-level audio/DSP crates. Preserve minimal/decode-only builds. Different backends can retain a thin transport/device adapter; a future effect must not require a new per-effect native command and processing branch in each application.

Local/remote input must identify which gain/stages were already applied. In particular, server normalization and client protection must not be applied twice. Device/headphone settings belong to the actual renderer, not to every listener of a remote server. Preserve legacy profiles, bypassed sample identity, DoP refusal of PCM effects and explicit capability refusal on old engines.

Acceptance: the same profile and source frames produce the same post-processing frames in a common conformance harness for all three consumers; natural joins preserve state; seek/replacement resets it; delayed output/FIR tails retire exactly once without extending source/listening time. No analysis, source tags or original-byte exports are modified. One initial client adapter remains necessary, and specialized graphical widgets still require UI work: automatic feature availability is not automatic UI generation.

## 2. Shared presets and complete equalizer views

The shared local-user preset library and common selector are implemented through `aede_audio::playback::PresetStore`; see [the contract](shared-audio.md#shared-local-preset-library). Account-backed storage is not part of the selected local-user library. Response views and expanded equalizer modes are implemented.

Define versioned named presets with stable IDs, filter configuration, preamp/headroom policy, optional channel mode and optional IR resource identity. Support explicit save, duplicate, rename, reset, import and export. Separate bundled read-only defaults, attributed imported data and user-owned edits. Handle malformed/unknown versions, conflicts, cancellation and migration without deleting an existing profile. Local-only clients need portable profiles without an account/server dependency; server-backed storage remains account-private. IR assets require bounded portable resources, not machine-specific absolute paths in shared presets.

Keep the current 1–32-band parametric mode, eight neutral initial bands. Add independent left/right profiles with a linked default. First expose a logarithmic frequency-response view with individual/summed curves, gain/Q handles, precise numerical entry and keyboard access. Rust computes the actual response at the admitted output clock, including aggregate gain/headroom information.

Add a distinct fixed-frequency graphic mode, initially 10 and 31 bands, with a 15-band layout if useful. Reuse the same filter engine with explicit center/Q definitions. Preserve separate graphic/parametric states; arbitrary parametric filters cannot in general be represented exactly by fixed graphic bands. Any fitting conversion must report its approximation and require an explicit action. Reject unsupported output-rate/band combinations rather than silently clamping frequencies.

Acceptance: frontend values/curves agree with the executed Rust profile; left/right linking and restoration preserve edits; lowering the band count preserves hidden bands; changing modes does not silently refit or erase a profile. Show the selected preamp, preventive attenuation and measured limiter reduction distinctly. Keep the conservative transient bound until a replacement has its own evidence.

## 3. More useful crossfeed controls

Retain the current 700 Hz/4.5 dB model and dry/wet behavior as the migrated default. Add bounded cutoff and opposite-channel feed strength, clearly distinguishing feed attenuation from dry/wet amount. Derive or link direct-path compensation so normal settings retain a predictable mono level. Provide a few explicitly described strength presets, built from the same parameters.

Consider an optional fractional delay only after the basic model is qualified; label it as a separate model extension rather than headphone virtualization. Qualify numerical ranges against admitted output clocks before fixing them in the profile schema. Do not copy another implementation or infer HRTF behavior.

Acceptance: zero amount is an exact bypass; left/right exchange is symmetric; DC/mono level, frequency/phase behavior, finite input, extreme clocks, split blocks and continuous album transitions are covered. The headroom calculation includes every new setting. Profile changes use controlled reopening initially; a later live-update API must avoid clicks and unstable filter interpolation.

## 4. AutoEq compatibility, then an optional catalogue

Start with explicit local import of supported AutoEq-style parametric text and preamp data into the shared profile, with a preview of filters and gain. Parse once in shared Rust code, with bounded input, exact supported shapes/units, no silent truncation beyond the band limit, and explicit refusal of unsupported lines. Retain headphone/model, measurement source, target, source URL, data version and user edits when supplied. Save/import belongs to all clients through the common contract.

After file import is reliable, add optional explicit search/download of compatible headphone profiles, with a local cache. Browsing an album or starting playback must not contact that service. Pin imported data to a reviewed version; verify data redistribution/attribution conditions independently of the upstream code license. A preset derived from a headphone measurement is not a measurement of the user's own headphone or room. Applying parametric and FIR versions of the same correction together must be explicit, not an automatic doubled correction.

The [official AutoEq documentation](https://github.com/jaakkopasanen/AutoEq) describes the available correction data; it is a format/data integration reference, not an implementation to copy. An automatic optimizer or a room-measurement workflow is a later, separately scoped project, not a dependency required to apply prepared coefficients.

Acceptance: fixture imports reproduce the requested shared coefficients/preamp, fail without replacing a valid profile, and survive portable export/import. An offline application remains fully usable; cache misses and unsupported records are visible.

## 5. Convolution and live feedback

Add a shared IR summary: original/adapted rate, channels, duration, intentional delay, causal tail and gain bound, plus impulse/frequency-response data for the UI. Presets must retain their selected IR or explain a missing resource. Keep existing byte/tap budgets until memory/CPU/latency measurements support a deliberate change. Guided magnitude correction and source-channel processing are now described in [room correction](room-correction.md); native speaker PCM output now shares one up-to-eight-channel route, with physical qualification pending.

Make the loudness reference configurable in the common profile while retaining the current −18 LUFS migration default. Present the desired target, available measurements, applied gain and any ceiling/headroom shortfall separately. A selected target is not a promise that every protected programme can reach it. Keep album consistency and unknown/stale measurement handling in the existing shared evidence rules.

For resampling, expose explicit output-clock/quality choices only through shared, measured profiles. Qualify frequency response, aliasing, phase/latency, CPU and memory for the admitted rate ratios before offering a setting. Preserve natural-join histories and explicit refusal in original-bit/strict routes; a quality selector must not silently alter DoP or original-source analyses. Do not claim a sound-quality ranking from an algorithm label alone.

Expose shared input/output meters, true-peak ceiling, actual gain reduction, guard interventions and processing latency with documented units and bounded refresh. Keep source-analysis metrics separate from processed listening metrics. For seamless live changes, prepare immutable processors outside the callback and qualify a bounded state transition/crossfade; do not interpolate arbitrary IIR coefficients without stability evidence.

## 6. General integrity reporting alongside playback

Introduce a shared report with separate evidence kinds: embedded decoded-audio digest, container/frame checksum, structural/playable-length validation, and comparison against a previously recorded or externally supplied file digest. Record scope (file, logical stream or selected image track/member), expected-reference origin, algorithm, covered range, completion and decoder provenance where relevant. Missing/unsupported/pending/partial evidence must never become a verified source checksum because `finalize().verify_ok` only proved expected frame counts.

FLAC already has an incremental original-integer MD5 comparison at complete decoded EOF in Aède's verified path. First extend embedded digest handling to qualified lossless WavPack when a reference exists. Its float exponent adaptation and hybrid/correction modes need the correct original-byte domain; hashing normalized f32 output is not equivalent. Retain APE/WavPack/Ogg/DST checks only where the admitted reader actually implements them, and audit their exact coverage before exposing a common success label. Review whether each consumer enables verification: constructing a shared decoder with default options does not automatically enable FLAC MD5 verification.

For any supported file format, an explicit recorded SHA-256 file baseline can detect later byte changes; it cannot prove that the initial file was uncorrupted or authenticate a rip. Tag/artwork changes also change that file hash. Decoders can seek, skip metadata or decode one selected ISO track, so ordinary playback may not read the whole file in order. Full file comparison then needs a separate explicit/background audit, or must remain partial. Do not silently add a second complete read to every playback. Lossy PCM fingerprints additionally depend on decoder/version and are not original-audio reference digests.

Acceptance: present/missing/mismatching references, cancellation, early stop, progressive seek, truncated tails, tag-only changes, image selections and changed sources have independent cases. Never claim a verified DAC signal or a verified whole ISO from one decoded track. See [current integrity behavior](../integrity.md), [FLAC STREAMINFO](https://www.rfc-editor.org/rfc/rfc9639.html#section-8.2) and the [WavPack library contract](https://www.wavpack.com/WavPack5LibraryDoc.pdf).

## Delivery order

1. Shared profile/session/control schema and three-consumer conformance harness.
2. Migrate existing Phémios controls; expose the shared profile in CLI and preview without changing analysis.
3. Portable preset library and parametric response/channel view.
4. Fixed-band graphic mode and extended crossfeed.
5. Local AutoEq import, then explicit optional catalogue access.
6. IR feedback/live transitions and the independently scoped integrity extensions.

Each step is a separate reviewable series of commits after its checks. Run the locked source gates in all affected repositories, feature-isolation/conformance tests, frontend accessibility/behavior checks and measured release profiling. Keep publication/source pin updates coordinated. Rebuilding installed Apps, native Windows/Linux/DAC acceptance and perceptual preference require their own explicit work; this plan does not certify them.

## Current DSP inventory and next priorities

This inventory describes implemented library/source capabilities, not a claim that every host or installed App exposes every control. Exact integer and original-DSD routes exclude modifying DSP. Analysis/report/spectrogram services retain their source-domain evidence separately from processed playback observations.

| Capability | Implemented scope | Boundary / follow-up |
| --- | --- | --- |
| Shared execution | Typed versioned profile, source gain admission, continuous source processing and one post-mix protector | Original-integer playback shares a separate exact player and excludes modifying DSP |
| Volume and transitions | Software volume/mute, controlled ramps, source mixing/crossfade, compatible 20 ms prepared EQ/FIR/crossfeed transitions | Source/clock/protection changes reopen; transitions add no duplicate final limiter |
| Tone | Broad bass/treble controls | Parametric/graphic EQ supplies detailed correction |
| Parametric EQ | 1–32 slots, eight by default; bell, low/high shelf, low/high pass and notch; linked or independent L/R | Frequency 10–96,000 Hz subject to clock/Nyquist admission, gain ±24 dB, Q 0.1–20 |
| Graphic EQ / editor | 10/15/31 bands; analytical coefficient response; draggable frequency/gain and Q width; keyboard/cancel controls | Further recipes/targets are optional |
| Presets | Shared local-user library, built-ins, named save/replace/copy/rename/delete, portable import/export with IR and attribution, conflict refusal | Library registry/version policy is independent of App releases |
| AutoEq | Prepared parametric-text import, preamp, attribution/edit status, explicit pinned-catalogue search/download/cache | No on-device measurement or automatic optimization is implied |
| Crossfeed | Stereo headphone model, amount, 300–2,000 Hz cutoff, 3–15 dB feed attenuation, linked/manual 0.5–3 dB direct compensation; three recipes | Optional 0–2,000 µs delay and 6/12/24 dB/octave head shadow implemented; no HRTF/room virtualization |
| Convolution | Rate-adapted mono/stereo WAV IR, up to 65,536 taps/channel, partitioned FFT, causal tail accounting, gain bound and impulse/frequency inspection | Guided relative-magnitude PEQ and source-channel mono IR are available; no full phase inversion; native PCM supports up to eight output channels with physical qualification pending |
| Loudness normalization | Off/track/album, target −30 to −9 LUFS (default −18), priority to current attributed analysis, common programme measurement/cache and fallback | Album loudness integrates the programme; headroom may prevent reaching the target |
| EQ level matching | Optional fixed stereo-linked pink-response estimate from actual coefficients, bounded ±12 dB | Not programme LUFS/perceived-loudness certification; headroom/protection can prevent the estimate |
| Headroom / safety | Preventive bounds for actual adapted filters, guard counts, whole-output-bus-linked true-peak limiter with 8× reconstruction, 5 ms lookahead, 100 ms release, adjustable ceiling and 0.5 dB internal reserve | Attack/release/model choices remain fixed; observations do not measure the DAC |
| Channel adaptation | Shared speaker-role-aware stereo downmix for admitted conventional 2.1–7.1 layouts; unknown layouts refused | Optional routing/gain/polarity/delay/EQ/mono IR before fold-down; LFE remains omitted by the default downmix. Native PCM supports up to eight outputs; bass management and physical qualification remain future work |
| Playback visualization | Shared 24-band smoothed display primitive, 2,048-frame Hann/FFT window | Display levels are not calibrated loudness; host visualizers and static source spectrograms retain their stated measurement points |
| Resampling | Continuous Rubato conversion, standard/high quality, anti-aliasing and tested rate ratios, explicit supported output clocks | Qualification covers stated ratios; original-bit routes do not resample |
| Conversion | Shared exact source-depth integer packing/widening and qualified float mappings; TPDF quantizer primitive used by DSD-to-PCM conversion | Final device conversion now shares explicit exact-preserving/processed TPDF policies and digital-zero gating across the CLI/clients; no dither in exact routes |
| Meters / scheduling | Generated input/output RMS/peaks, gain reduction, tails/processing delay, driver callback-delay estimate, queue/shortage/xrun counters; 250–4,000 ms output queues | Measurement point and unsupported true-peak estimates stay explicit; physical/acoustic calibration remains separate |
| Integrity around DSP | Decoder-scoped MD5/checksums, optional file baseline SHA-256, float wire comparison, context/epoch/range-bound integer wire proof | Received PCM, source integrity, output admission and physical capture remain distinct |

Priority order for further work:

1. Qualify the implemented exact native playback route with digital captures. Add a repeatable objective quality/performance matrix: passband/stopband/phase, impulse position/tails, intersample limiting, clipping, quantization noise, CPU/memory, callback deadlines and bounded-load starvation. Publish measured cells and regressions instead of a market-ranking claim.
2. Qualify the shared final DSP quantization/dither, high-quality conversion, bypass identity and numerical/latency behavior at supported clocks and physical destinations. Add level-matched comparison controls and auditable diagnostics where they improve decisions.
3. Qualify the delivered source-channel routing/gain/polarity/delay/EQ/mono IR and native 7.1 routes on real devices. Add crossover/subwoofer management and any extended convolution matrix only after memory/CPU/latency budgets pass.
4. Extend the delivered guided single-speaker magnitude import/capture and PEQ design to multi-position measurements or phase/IR correction only with explicit calibration, provenance and acoustic validation. Retain headroom, maximum boost and phase/latency constraints; prepared AutoEq does not claim personalized measurements.
5. Consider dynamic EQ, compressor/multiband dynamics, additional limiter timing/character options and optional noise shaping only with a defined listening purpose and numerical/quality evidence. Spatial/headphone virtualization requires its own model/measurements. These are proposed capabilities, not current controls.

The objective is reliable, measurable processing and clear user control. No comparative listening/capture study currently establishes a universal superiority ranking.
