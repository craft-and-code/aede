# DSP product proposal and research notes

Status: research and product proposal, not an approved product contract. Researched on 2026-09-29; implementation status reconciled on 2026-10-03. The research estimates below are retained, not new quality measurements. Scope: local music playback and optional playback processing, not recording, mastering, DAW effects, or network transport. Prices and entitlements remain to be decided.

The earlier proposal tables and implementation baseline below are historical scope estimates. The [current DSP inventory](playback-effects-roadmap.md#current-dsp-inventory-and-next-priorities), [shared effects](playback-effects.md) and [guided correction/speaker output](room-correction.md) describe delivered source features, including presets/AutoEq, guided magnitude correction and native 7.1. They do not settle pricing or certify every proposed premium feature.

## Implementation baseline (2026-10-03)

At that baseline, `aede-dsp` has a decoded interleaved `f32` PCM contract, a continuous gain stage, optional broad bass/treble shelves, integrated LUFS and true-peak measurement, sample-peak and over-full-scale reporting, a conservative headroom cap, an explicit final sample ceiling, a stateful bandlimited device-rate converter, and a 24-band spectrum visualizer. `aede-core` can select ReplayGain and Opus R128 gains from metadata. Its `PcmTrack` layer supplies processed `f32le` blocks and format metadata to local playback or the authenticated native PCM transport through the shared processing session. `aede play` sends PCM with optional ReplayGain/Opus R128 metadata gain to a CPAL device stream when a supported floating-point or integer channel format is available, converting the sample rate if necessary, or to the ffplay fallback. Both retain their output across consecutive files with the same selected output format and reopen it when that format changes. The shared `PcmSession` retains EQ and compatible conversion state at natural file joins, attributes delayed output to its original track/gain, and rounds boundaries cumulatively; interruptions or incompatible processing formats start fresh state. MP3 delay/padding and Opus pre-skip/end trimming are tested against real fixtures; matching-format FLAC-to-MP3 output has no inserted PCM frames. The native callback uses a preallocated `rtrb` PCM ring and receives original processed samples, preserving complete-frame order across track boundaries and backpressure. Driver-side counters distinguish queue shortages from host xruns; callback work avoids Aède heap operations, mutexes and logging. An underrun is still possible if file opening or decoding exhausts its bounded queue; physical gapless output has not been measured on hardware. Native Vorbis prefix/final granules now retain exact playable frames and reference boundary samples without ffmpeg; output-format changes and native final drain keep transport controls usable. The native host-buffer allowance remains approximate. F5 reuses current FlacCompagnon track LUFS/true peak, tags and caches without predecoding a playback selection. Missing source measurements are captured from the ongoing playback decode for a later listen, with a fixed gain and complete-programme album semantics. `aede-core` publishes results by file identity outside the decode loop; version 4 invalidates older derived caches with potentially underestimated EOF peaks or incorrect Vorbis frame bounds while keeping imported analyses. Source and output true-peak snapshots resolve their delayed final interpolation without padding LUFS or playback. Reference-signal and release profiling results are recorded in the [DSP review](../coding/dsp-review.md#reference-signal-validation); physical output and NAS budgets remain unverified. F3/F4 apply the selected gain and output headroom policy. F6 adds flat-bypassable 120 Hz/4 kHz tone shelves with a conservative boost preamp. F7 preserves source speaker masks and downmixes known multichannel layouts to stereo for the local player, omitting LFE and refusing unknown layouts. F8 negotiates a compatible native device rate and converts only when needed. F9 prefers floating-point output, and otherwise quantizes native integer output with TPDF dither. The visualizer is an approximation of data entering the selected output, not device output. The [native PCM route](../server/playback.md) transmits one processed track with client acknowledgements; it uses existing gains without learning new loudness or joining successive remote tracks. The [Subsonic/OpenSubsonic adapter](../server/subsonic.md) instead transfers original encoded audio without this DSP. See [current state](../coding/current-state.md), [playback design](playback.md), and [`aede-dsp` README](../../crates/aede-dsp/README.md).

F10 measures the guarded PCM before dither and device conversion. Its true-peak estimate is unavailable at 192 kHz and above because the current `ebur128` meter does not oversample those rates; it does not claim to measure the analogue output or enforce a true-peak ceiling. The CLI names the actual stages and static headroom reserves. The native PCM route shares processing but does not expose the output-meter snapshots in v1; its client owns device-side conversion and diagnostics.

The [DSP review](../coding/dsp-review.md) records a source-backed quality audit, startup correction, the shared continuous processing session, and the validation still required before claiming reference-level or physical gapless output.

## DSP library choices

| Need | Library | Decision |
| --- | --- | --- |
| Integrated LUFS and true peak | [`ebur128`](https://github.com/sdroege/ebur128) | Used inside `aede-dsp::loudness`. It is a Rust port of C `libebur128` and provides gated measurements across multiple meter histories, including programmes with format changes. |
| Broad bass/treble shelves (F6) | [`biquad`](https://docs.rs/biquad/0.6.0/biquad/) | Used in `aede-dsp` for W3C Audio EQ Cookbook shelf coefficients and per-channel filter state. Flat playback bypasses the filters. |
| Device-rate conversion (F8) | [`Rubato`](https://github.com/HEnquist/rubato/) | Used in `aede-dsp::rate` for bandlimited FFT conversion on ordinary rate pairs and sinc conversion on unusual ratios, with explicit delay trimming and tail draining. |
| PCM building blocks | [`dasp`](https://github.com/RustAudio/dasp) | Available if a specific later stage benefits from its sample/frame primitives; no dependency is needed for the current gain and meter. |

Keep decoding, metadata precedence and persisted measurements in `aede-core`. Put processing and measurements that need only PCM in `aede-dsp`, so CLI and native PCM playback reuse the same signal code. Original-file adapter transfers remain outside the processing path.

## Meaning of confidence

The percentages below are *planning estimates*, not measured probabilities. They indicate confidence that Aède can implement and validate an excellent production-quality version using the present architecture and public references, without a specialist or licensed technology. They combine algorithm clarity, cross-platform integration, testability, and perceptual validation. They are not a claim that the feature is already implemented, or that every listener will prefer its sound. Anything below about 75% merits specialist review, measured reference material, or both.

The order within each table is the proposed development order. An item marked "conditional" only applies when the corresponding output format or device is supported. Numbers are independent within each tier; Premium begins after the free foundation, although some Premium controls can be developed in parallel.

## Free foundation

| Priority | Capability | User meaning and completion criterion | Confidence | References |
| --- | --- | --- | ---: | --- |
| F1 (implemented) | Persistent output and format negotiation | One output stream across tracks; choose a supported device format and explicitly handle sample rate and channel layout changes. Required foundation for all processing. | 85% | [1], [7] |
| F2 (software implemented; physical validation pending) | Exact gapless playback | Remove encoder delay and end padding when declared, preserve sample-continuous album transitions, and test with known PCM joins. This is playback engineering adjacent to DSP. | 82% | [2], [3] |
| F3 (implemented) | Metadata loudness normalization | Actually apply selected ReplayGain/Opus R128 gain; choose album or track scope, with an off switch. Preserve Opus header gain semantics. | 93% | [3], [4], [5] |
| F4 (implemented) | Output headroom and clipping policy | Track gain throughout the chain, provide safe attenuation when needed, and make clipping/limiting decisions explicit at output. Do not silently clip floating PCM. | 90% | [4], [5], [6] |
| F5 (implemented) | Measured loudness fallback | Reuse current FlacCompagnon integrated track LUFS and true-peak analyses when available; measure missing tracks and album programmes separately, caching derived results without modifying files. Do not average track LUFS to estimate an album. | 83% | [4], [5] |
| F6 (implemented) | Basic sound controls | Optional broad bass/treble EQ with reset and safe preamp; keep a clean bypass path. A small usable EQ is a fair free capability. | 94% | [8] |
| F7 (implemented) | Robust channel handling | Mono/stereo handling and standards-based multichannel downmix with documented LFE choices; preserve channel labels. | 84% | [9] |
| F8 (implemented) | Device-rate conversion, conditional | Use a stateful bandlimited resampler when the selected output rate differs from the source; validate bandwidth, aliasing, latency, and transitions. Current native negotiation prefers floating formats before rate distance. | 78% | [7] |
| F9 (implemented) | Final integer conversion and dither, conditional | When an integer PCM sink is used, apply controlled quantization and TPDF dither; bypass this for a floating-point sink or an untouched compatible path. | 91% | [10] |
| F10 (implemented) | Honest metering and diagnostics | Show submitted sample peak, estimated true peak where oversampling is available, pre-guard peak, hard-guard count, static headroom reserves and actual CLI stage status. Dynamic gain reduction is unavailable because there is no limiter. The spectrum visualizer remains an optional display rather than an audio effect. | 90% | [4], [11] |

The implementation labels describe the software foundation, not completed hardware acceptance or an approved commercial tier. The CLI uses F1–F10; native PCM v1 reuses the applicable processing stages, but does not choose a server audio device, apply final integer conversion, learn new source loudness or expose output-meter snapshots. The [DSP review](../coding/dsp-review.md#remaining-work-in-priority-order) records the remaining acceptance work.

## Premium processing

| Priority | Capability | User meaning and completion criterion | Confidence | References |
| --- | --- | --- | ---: | --- |
| P1 | Parametric equalizer | Multiple adjustable bell, shelf, high-pass and low-pass filters with frequency, gain, Q, bypass, presets, and click-free parameter changes. | 91% | [8] |
| P2 | Per-device profiles and preset import/export | Separate headphone/speaker/output settings and portable profiles. Validate values and make the active profile obvious. | 95% | [8] |
| P3 | Convolution engine and user impulse responses | Apply user-supplied FIR room/headphone filters with bounded latency, resampling policy and safe transitions. This is the engine, not automatic room correction. | 82% | [12] |
| P4 | Headphone model EQ | Provide opt-in correction profiles based on identified headphone models; quality depends on measurements, fit, and licensing of profile data. | 72% | [13] |
| P5 | Crossfeed | Blend a delayed/filtered portion of each stereo side into the opposite headphone side to soften hard-panned stereo; include strength and bypass. Listening validation matters. | 77% | [14] |
| P6 | True-peak limiter | Optional look-ahead ceiling after EQ/convolution, with oversampled true-peak check, latency disclosure and gain-reduction meter. It must not serve as a hidden fix for unsafe gain. | 78% | [4], [15] |
| P7 | Gentle dynamic-range compression / night mode | Reduce loud/quiet spread for noisy rooms or late listening; expose a simple preset first and avoid claiming fidelity improvement. | 79% | [15] |
| P8 | Crossfade / transition curves | Blend unrelated tracks with configurable duration and curve; automatically disable for gapless album sequences unless requested. This is a playback/processing hybrid. | 89% | [1] |
| P9 | Channel trims, balance, delay and polarity | Calibrate individual channels, correct left/right imbalance, and align speakers within bounded delay and level ranges. | 87% | [9] |
| P10 | Crossover and bass management | Route bass to a subwoofer with configurable cutoff, slope, polarity and timing. Requires suitable multichannel outputs and listening measurements. | 72% | [9], [16] |
| P11 | Measurement-assisted room correction | Calibrated microphone sweeps at several listening positions, target curve, conservative low-frequency correction, and before/after validation. A specialist should review the acoustics and user workflow. | 55% | [16] |
| P12 | Dynamic EQ / loudness compensation | Change tonal balance with level or content; requires calibrated listening level and careful validation, otherwise results are arbitrary. | 65% | [17] |
| P13 | Mid/side and stereo width | Adjust centre-versus-side content, with mono-compatibility and gain safeguards; useful as a creative control, not an objective quality upgrade. | 84% | [12] |
| P14 | Time stretch and pitch shift | Change playback speed without changing pitch (or change pitch separately), preserving transients and acceptable CPU/latency. Useful for practice/listening, not central to hi-fi. | 68% | [18] |
| P15 | Binaural/spatial rendering | Render supported multichannel material over headphones with HRTFs, optional head tracking, and SOFA data handling. High research and listening-test burden. | 52% | [19] |

## Boundaries and release gates

1. The free tier must retain transparent playback, format compatibility, normalization, and clipping protection. A bypass that performs no EQ/effects should be available. "Bit-perfect" may only be claimed for a proven untouched compatible signal path; enabling gain or EQ changes samples.
2. Keep file decoding, DSP, and device output separate. Avoid allocations in the real-time processing call, and make sample rate, channel layout, processing latency, and tail handling explicit. Preserve Aède's rule of never modifying files or tags.
3. At minimum, test a filter's frequency/phase response and stability, resampler aliasing and passband, sample and true-peak handling, album/track loudness, gapless joins, block-size invariance, and preset serialization. Listening claims need blinded tests; ITU-R BS.1116 covers small impairments and BS.1534 covers intermediate differences [20].
4. Room correction needs acoustic measurement expertise and real rooms. Headphone profiles need rights and measurement provenance. Spatial rendering and time stretch need perceptual review. These are partnership candidates rather than promises for the first Premium release.
5. Keep optional creative effects (reverb, exciter, saturation, multiband compression, noise reduction, source separation, upmix) outside the committed roadmap until a concrete user case and listening protocol exist. They are technically possible but do not define a high-quality music player.

## Source library

The links below are standards, original research, maintainers' technical documentation, and identified technical community references. A paywall is noted where applicable.

1. Aède [playback design](playback.md) and [`aede-dsp` README](../../crates/aede-dsp/README.md).
2. Hydrogenaudio, [Gapless playback](https://wiki.hydrogenaudio.org/index.php?title=Gapless) (technical community reference for encoder delay/padding).
3. IETF, [RFC 7845: Ogg Encapsulation for the Opus Audio Codec](https://www.rfc-editor.org/rfc/rfc7845.html) (pre-skip, end trim, output gain, R128 gain).
4. ITU-R, [BS.1770-5: Algorithms to measure audio programme loudness and true-peak audio level](https://www.itu.int/rec/R-REC-BS.1770-5-202311-I).
5. AES, [TD1008: Recommendations for Loudness of Internet Audio Streaming and On-demand Distribution](https://aes.org/wp-content/uploads/2024/01/20210924_TD1008_v3.13.pdf); EBU, [R 128 S2: Loudness in Streaming](https://tech.ebu.ch/publications/r128s2); Hydrogenaudio, [ReplayGain 2.0 specification](https://wiki.hydrogenaudio.org/index.php?title=ReplayGain_2.0_specification).
6. AES, [Loudness Normalization](https://aes.org/resources/audio-topics/loudness-project/loudness-normalization/).
7. libsamplerate, [FAQ](https://libsndfile.github.io/libsamplerate/faq.html), [full streaming API](https://libsndfile.github.io/libsamplerate/api_full.html), and [quality discussion](https://libsndfile.github.io/libsamplerate/quality.html).
8. W3C, Robert Bristow-Johnson, [Audio EQ Cookbook](https://www.w3.org/TR/audio-eq-cookbook/).
9. ITU-R, [BS.775-4: Multichannel stereophonic sound system](https://www.itu.int/rec/R-REC-BS.775-4-202212-I).
10. Lipshitz, Wannamaker & Vanderkooy, [Quantization and Dither: A Theoretical Survey](https://aes.org/publications/elibrary-page/?id=7047), *JAES* 40(5), 1992 (full paper paywalled).
11. ITU-R, [BS.1771-1: Requirements for loudness and true-peak indicating meters](https://www.itu.int/dms_pubrec/itu-r/rec/bs/r-rec-bs.1771-1-201201-i%21%21pdf-e.pdf).
12. FFmpeg, [Audio filter documentation](https://ffmpeg.org/ffmpeg-filters.html), notably `afir`, `equalizer`, `crossfeed`, `alimiter`, `acompressor` (implementation reference, not a recommendation to add FFmpeg as a new DSP dependency).
13. Olive, Welti & McMullin, [Listener Preferences for In-Room Loudspeaker and Headphone Target Responses](https://aes.org/publications/elibrary-page/?id=17042), AES Convention Paper 8994, 2013 (full paper paywalled).
14. FFmpeg, [crossfeed filter documentation](https://ffmpeg.org/ffmpeg-filters.html#crossfeed).
15. Giannoulis, Massberg & Reiss, [Digital Dynamic Range Compressor Design—A Tutorial and Analysis](https://eecs.qmul.ac.uk/~josh/documents/2012/GiannoulisMassbergReiss-dynamicrangecompression-JAES2012.pdf), *JAES* 60(6), 2012.
16. miniDSP, [Room Correction 101](https://www.minidsp.com/applications/digital-room-correction/drc-basics) and [measurement guidance](https://docs.minidsp.com/product-manuals/shd-studio/dirac-live/measure.html) (vendor documentation; independent acoustic validation remains necessary).
17. FFmpeg, [dynamic equalizer](https://ffmpeg.org/ffmpeg-filters.html#adynamicequalizer) (implementation reference).
18. Signalsmith Audio, [Signalsmith Stretch](https://git.signalsmith-audio.co.uk/Signalsmith-Audio/signalsmith-stretch/src/branch/main/README.md) (original implementer documentation).
19. AES69 / SOFA, [Spatially Oriented Format for Acoustics](https://www.sofaconventions.org/) (HRTF and spatial impulse-response interchange).
20. ITU-R, [BS.1116-3: Small impairments](https://www.itu.int/rec/R-REC-BS.1116-3-201502-I) and [BS.1534-3: Intermediate audio quality (MUSHRA)](https://www.itu.int/rec/R-REC-BS.1534-3-201510-I).
