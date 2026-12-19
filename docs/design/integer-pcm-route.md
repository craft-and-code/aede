# Shared integer PCM route

Status: shared integer reader and 32-bit source/packing admission implemented; the authenticated integer transport and shared SDK codec are implemented in source. Shared software sessions/adapters and the native integer queue/player are implemented in source. The CLI, Phémios and FlacCompagnon now select an explicit shared integer route. The initial native backend admits exclusive signed-integer USB CoreAudio only; bounded native device trials and physical digital qualification remain separate. This plan extends the [existing exact playback contract](bit-perfect.md) and its [capture acceptance protocol](../coding/bit-perfect-acceptance.md). It does not replace the DSP route or the separate original-DSD/DoP route.

## What must be preserved

The guarantee concerns the ordered, decoded integer sample values, their valid precision, channel association and source clock. FLAC file bytes and WAV packing need not match: lossless decoding and an invertible container adaptation are expected. No normalization, preamp, software volume, EQ, convolution, crossfeed, limiter, dither, resampling, downmix, overlap or control ramp may alter programme samples.

Ordinary client music playback remains f32le; the integer route is explicit and independently negotiated. Its SHA-256 proves the transferred payload, not preservation before conversion or after the receiving client. Binary32 has 24 significant binary digits; it cannot represent every 32-bit integer. The new route keeps source-depth integers in i32 containers through decoding, transport and queues. Any final representation adapter must be independently proven exact. A wider output container alone is not evidence of wider effective precision.

Source integrity, transport identity, admitted output properties and physical capture are separate evidence. A successful hash must never promote an unknown device route to a physical guarantee. Digital capture can qualify a stated measurement point; it cannot establish that an analogue output has unchanged “bits”.

## Existing pieces to reuse

| Piece | Present implementation | Required work |
| --- | --- | --- |
| Integer format and layout | `aede_audio::format::IntegerPcmFormat`, re-exported by the core | 16/24/32-bit source precision implemented; valid precision remains separate from the i32 container |
| Source-depth reader | `aede_audio::integer::IntegerFileDecoder`, native FLAC/RIFF PCM WAV 16/24/32-bit mono/stereo | Implemented; core keeps only error/API compatibility mapping. Independent 32-bit fixtures, EOF/seek/MD5 and low-bit vectors qualify the software source API. |
| Exact sessions/adapters | SDK `ExactPcmSession` and `ExactPcmAdapter`, with exact integer packing/widening and qualified software float mappings | Extracted with compatibility re-exports; existing behavior/private tests retained in the SDK |
| Queue/lifecycle | SDK strict i32 queue and native player, configurable prefill, pause/EOF, owner/epoch retirement | Implemented and checked with device-free byte/lifecycle fixtures; device load trials pending |
| File/transport evidence | Shared SHA-256 and decoder-scoped MD5/CRC evidence | Bind the integer transport's typed format, identity, epoch and range as well as its data |
| Device backends | Shared exclusive signed-integer USB CoreAudio candidate; separate legacy CLI ALSA candidate and shared DoP backends | Initial PCM backend implemented without a copied FFI/lease boundary; runtime and physical qualification pending |
| Consumers | CLI StreamOutput, Phémios NetworkOutput, FlacCompagnon FilePlayer | All use the same SDK integer queue/native engine in explicit original mode; ordinary DSP remains separate |

The i32 output representation alone does not establish effective 32-bit device precision. Preserve all existing 16/24-bit tests and public re-exports while extracting reusable modules. Core catalogue/history rules, authentication, Tauri and UI dependencies stay outside aede-audio. No new dependency or unsafe boundary is pre-approved by this plan.

## Delivery sequence

### 1. Freeze the shared contract and the qualification matrix

Define a typed exact-output intent independent of `PlaybackProfile` DSP controls. Transport settings, including bounded queue capacity, remain configurable without changing samples. Require explicit source rate, valid bits, signed representation, channel layout and frame alignment. Preserve the ordinary DSP profile separately; conflicting explicit processing requests must be refused rather than silently applied.

First scope: native integer RIFF/WAVE and FLAC, 16/24/32 bits, mono/stereo. Publish only tested rate/device cells. Preserve the source rate exactly and refuse unsupported cells; do not carry the float transport's conversion policy into this path. Float source files, surround and other lossless codecs need separate qualification. Lossy decoding cannot reconstruct the original pre-compression integer signal. DSD/DST/SACD original-bit playback stays in its existing DoP contract.

Acceptance: independent source vectors retain signed endpoints, low bits, distinct channel patterns, first/last frames and exact counts. Include values adjacent to 2^24 and i32 endpoints to expose an accidental f32 conversion. Invalid source/format requests fail before device admission.

### 2. Extract and qualify the integer source/session in Aède

Move the reusable exact reader/session/adapters to aede-audio, with compatibility re-exports and application-specific error mapping. Reuse the existing decoder factory, frame checks and original-integer FLAC MD5 verification; do not implement a second FLAC reader. Add full 32-bit source admission and packing/widening vectors. Metering receives a separate observation copy and cannot write to playback buffers.

Software extraction is implemented in `aede_audio::exact_session` and `exact_output`; the core modules re-export these same types. Existing packing/session tests move with their private state assertions; decoder-dependent and loudness-meter cases retain explicit feature gates.

Acceptance: direct integer oracles and reference-encoded files agree through decode, arbitrary block splits, seek pre-roll, natural joins and final EOF. Source error, missing tail and MD5 mismatch remain errors. Independent device-free conformance fixtures exercise the CLI and both client adapters with the same data.

### 3. Add an explicit integer transport extension

Use the existing authenticated native playback connection with a negotiated, versioned integer capability. The implemented payload is little-endian source-depth signed i32, right-justified, with explicit valid bits; this is distinct from normalized full-width device packing. Keep wire parsing, frame validation and hashing in the shared SDK.

Bind stream identity, source format/layout, epoch, first source frame and ordered complete payload coverage in one deterministic typed digest domain. Reject changed sample counts, channel maps, valid precision, stale epochs and data after terminal EOF. Source digest and wire digest retain their different byte domains. ACK/history still count actual accepted/consumed source frames, not received/preloaded bytes.

Acceptance: server-to-client fixtures catch a changed low bit, reordering, duplication, missing frames/tail, swapped channels, malformed metadata, wrong epoch and missing/mismatching final digest. An older engine refuses the requested strict route explicitly; there is no automatic f32 fallback.

Implemented wire contract (`integer_pcm_transport_v1` capability): `aede_audio::integer_transport::start_request` explicitly requests `pcm_encoding: "s32le_v1"` and normalization off on the existing authenticated playback WebSocket. A single FLAC/native PCM WAV source stays at its original rate/layout/precision. Queue edits, saved profiles, DSP, conversion/ALAC assumptions and original-DSD options conflict with this request and are refused. An interactive seek retires its epoch, requires the existing reset acknowledgement and establishes a new descriptor/range. It does not certify the discarded prefix.

The nested `format.integer_pcm` descriptor contains version, a fresh 128-bit stream identity, track, epoch, first source frame, sample rate, channels, valid bits and channel mask. Each binary message is at most 32,768 bytes: 48-byte header (`APCI`, version 1 and zero padding; 16-byte stream identity; u64 epoch; u64 first source frame; u32 frame count; reserved zero u32), then interleaved signed i32 little-endian values. All integers in the header are little-endian. Source values remain right-justified, with no normalization or full-width device scaling. The SDK validates identity, contiguous sequence, complete frames, precision and bounds before returning samples.

`integer_sha256_v1` binds canonical typed descriptor bytes, ordered PCM payload and a typed terminal frame count/source-end range. Packetization is deliberately excluded: the SDK safely reframes a partial ACK/lease window while preserving samples and final digest. The normal `eof` envelope carries the version/epoch/frame count/source-end/SHA-256 footer in `integer_pcm`. A failed or missing terminal comparison cannot certify a prefix; encoder and receiver failures latch. This proves complete received PCM for the selected transfer, independently of device consumption or the decoder’s separate source digest. FLAC source evidence reuses the original-integer reader; WAV has no invented embedded digest.

Software coverage includes signed 32-bit endpoints/low bits, precision and metadata mismatches, inter-transfer replay, corruption, order/missing/duplicate frames, stale epochs, partial windows and terminal failure. Authenticated loopback fixtures exercise real FLAC/WAV 32-bit transfer, source-frame ACK/history and interactive seek/reset. Source-only checks include the receive-only SDK feature without decoder/device features. No native App route or physical output is thereby qualified.

The shared `ExactReceiver` bridges wire admission to that exact session without a decoder or device feature. It validates a whole packet, splits it into session-sized blocks (including mono packets larger than 4,096 frames), and emits source integers plus exact encoded bytes/occurrence spans. A callback rejection poisons the transfer; only accepted submissions advance its submitted-frame counter. Completion is emitted only after full EOF comparison and accepted coverage. These counters describe callback submission, never hardware consumption. Authenticated FLAC/WAV32 loopback also checks its encoded output against the independent integer reference.

### 4. Route all three consumers through the same exact player

Status: implemented in the three native source adapters for the initial shared macOS USB backend. Source verification does not qualify installed Apps or hardware.

Add one exact-session/device adapter in the SDK. The CLI keeps its existing policy selector; Phémios and FlacCompagnon select that shared route. Do not pass integer playback through their f32 mixer or DSP session. Use shared capability/refusal descriptors in the canonical UI, including unavailable software volume, normalization, DSP and crossfade.

A user can explicitly leave strict mode to regain those controls. Do not silently downgrade while leaving a bit-perfect label visible. Buffer-size changes are scheduling choices. A programme underrun, route change, ambiguous device state or insufficient precision terminates strict verification; it must not recover by substituting programme silence and claim uninterrupted exact playback. Startup/idle/verified final padding stays outside programme coverage. Pause/seek/stop must use their documented exact lifecycle without fades over programme samples.

Acceptance: both clients and the CLI exercise the same conformance matrix, including stale requests and late cleanup, bounded-load starvation, short programmes, seeks and compatible/incompatible joins. No application owns copied integer conversion or integrity logic. WebAudio must not inherit native output admission; it remains unsupported for this guarantee without its own qualified route.

### 5. Qualify the native PCM backends

Qualify one platform at a time, beginning with the macOS development environment, then Windows and Linux. Software backends may progress independently; no untested platform inherits another platform's qualification.

- macOS: evaluate direct CoreAudio PCM I/O, owned-device access, actual physical/virtual format, nominal clock, channel association and unity software controls. Hog mode alone is insufficient. A float-only or insufficient-precision device must be refused for unqualified 32-bit output. If an exact final float adapter is later admitted, it needs its own complete conversion and downstream-precision evidence.
- Windows: qualify WASAPI exclusive PCM, actual opened format, valid/container bits, channel map, clock and control/enhancement state. Do not rely on a shared mixer or allow automatic format conversion to satisfy the request.
- Linux: extend/reuse the direct ALSA `hw:` route and read back effective precision, exact rate, layout and controls. `default` and `plughw` are not substitutes for a qualified hardware path.

Reuse appropriate DoP device leases/lifecycle, not its framing or PCM eligibility assumptions. Unknown runtime facts cause refusal. Read digital controls rather than forcing full volume to obtain admission. New unsafe FFI needs explicit justification and discussion; a new dependency needs repository approval before implementation.

Acceptance: executed platform tests cover startup, short EOF, hardware pause, drain, device removal, driver Xrun and changed route/control readbacks. Existing synthetic software tests do not satisfy this platform gate.

### 6. Establish the physical guarantee at a stated digital point

Run the existing digital-capture protocol on each claimed hardware/driver/format combination, idle and under a fixed bounded load. Compare every ordered canonical sample and every introduced padding bit; keep first/last samples and joins. Retain source manifest, build revision, actual route readbacks, complete digital captures, comparison results and underrun logs. Do not trim unexplained differences or treat an inadequate capture interface as proof of success.

Expose distinct states for source checked, integer transfer checked, exact output admitted and the specific hardware configuration qualified. A session remains pending/partial/failed when its relevant evidence is incomplete. Qualification is conditional on the tested device, driver and controls; changes require revalidation. No queue promises uninterrupted playback under arbitrary load.

## Recommended first implementation slice

Deliver steps 1–3 as a device-free shared integer path and real authenticated loopback, preserving the existing strict CLI tests. Then add the shared native player and macOS qualification in steps 4–5, followed by physical capture in step 6. Windows/Linux qualification and additional codecs follow as individually reviewable series. This order provides a useful exact software transport without prematurely promising a DAC guarantee.

## Primary references

- [Rust binary32 precision](https://doc.rust-lang.org/std/primitive.f32.html#associatedconstant.MANTISSA_DIGITS).
- [Microsoft exclusive-mode streams](https://learn.microsoft.com/en-us/windows/win32/coreaudio/exclusive-mode-streams).
- [Apple CoreAudio device ownership property](https://developer.apple.com/documentation/coreaudio/kaudiodevicepropertyhogmode), with actual PCM format/clock/control qualification still required.
- [ALSA PCM interface and hardware/plugin distinction](https://www.alsa-project.org/alsa-doc/alsa-lib/pcm.html).

## Native integer source integration (2026-11-01)

`aede_audio::integer_output::{StreamOutput,FilePlayer,NetworkOutput}` owns the strict `PcmProducer<i32>`/consumer pair, bounded prefill, callback frame mapping, owner admission, fail-closed starvation, pause, validated EOF and native drain/restoration. Local CLI/preview sources use the shared decoder; network sources use the shared authenticated receiver. Network completion requires both the terminal proof and completed device retirement; received bytes never substitute for consumed source-frame counts. The SDK owns the acknowledgeable-frame count, including seek/stop: its last network frame is withheld until verified EOF, native drain and successful restoration. A late owner/device/cleanup failure revokes completion in the shared snapshot. A callback rechecks an earlier empty read after acquiring successful producer closure, so a final frame published between those observations cannot be mistaken for EOF. A seek closes the previous visit before admitting a new source range/epoch.

A successfully drained stream retains its completion and consumed-frame count after close. The CLI can check that result while moving to a different source format. Polling still checks owner admission, and the next track opens its own stream when required.

A local file player's repeated close returns the original retirement error and leaves it in the final snapshot. On the network route, an input, owner or native-output failure discards any pending packet and preserves the same diagnostic in subsequent operations and snapshots.

The native backend reuses the existing owned-device lease, tokenized callback lifetime and restoration machinery with DoP. The PCM callback stays separate from DoP carrier rendering. It admits the original source rate/channel order and sufficient effective signed integer precision, with zero-padded widening only. Float-only, mixed, reduced-precision, remapped and changed-clock routes are refused. The current profile requires one physical USB output stream on macOS, an explicit `coreaudio:` ID and supported mono/stereo FLAC/native PCM WAV. The one interleaved hardware stream can expose up to eight channels: source channels occupy its first slots unchanged, and every spare slot contains exact zero. Stereo still requires the hardware front-left/front-right association `[1, 2]`. Other native hosts remain unavailable through this shared backend. Software volume/mute, normalization, DSP, resampling, overlap and dither are absent from this route. Normal playback remains independently available.

Read-only integer discovery excludes structural refusals shared with native lease health checks: non-USB or inactive devices and outputs without one explicitly ordered active stream. PCM also admits one distinct input stream, explicitly disabled and read back for this output IOProc only; it never captures input or writes input-format/control properties. The device's shared nominal clock can also change the input rate while the exclusive lease is held. Multiple input streams and ambiguous input/output identities remain unsupported. DoP retains its output-only topology and unity/unmuted control requirements. PCM preserves valid existing hardware listening controls, including attenuation and mute. Its exact-sample claim ends at the submitted integer HAL buffers; it does not certify a downstream gain stage or the analogue output. No control is forced to full volume to obtain admission.

Opening an integer output reads these route facts before creating its queue; it does not acquire a lease, change a format or start a callback. Source-specific rate, precision and channel association still require the existing later admission. Physical non-mixable formats are preferred when advertised. Clock, physical format and virtual format changes are staged, requiring both the HAL property-change notification and exact readback; unchanged setters are skipped. Original settings are restored and checked before releasing exclusive ownership. CoreAudio or other applications can subsequently select their own clock after ownership is released. Listener tokens contain no borrowed storage, so a late old notification cannot acknowledge a later write. A transient `EAGAIN` Start failure is explicitly stopped before one renewed attempt with the same verified lease. Other failures, failed Stop, cancellation and ownership/format changes remain errors; there is no unbounded retry or float fallback. A failed native factory retains its own cause when dropping the source queue; queue closure must not replace it or turn a failed rollback into confirmed retirement.

Device-free tests cover real 32-bit WAV source/seek suffixes, network payload backpressure and proof, exact callback bytes, owner retirement before admission, pause/EOF, starvation and cleanup. They qualify software boundaries only. No product App or embedded engine is rebuilt by source verification. Real USB device trials, clock/format/control disruption, restoration under load and digital capture at a named output point remain required before a hardware claim. An actual DAC is useful for device trials; a suitable digital capture interface is needed for physical bit comparison. Analogue capture and ordinary software loopback do not qualify the physical digital output.
