# Output stages, meters and diagnostics

The sound you hear includes Aède's processing, the output backend, the operating system and the device. Diagnostics identify the part Aède can observe rather than calling the whole path transparent or bit-perfect.

## Native output and fallback

Ordinary `aede play` uses native CPAL when a compatible channel/sample format is available, otherwise ffplay. Without-effects is the local default and prefers the source rate; DSP keeps floating-format preference. Strict bit-perfect requires an explicit eligible hardware device: direct ALSA on glibc Linux or the shared exclusive integer USB CoreAudio backend on macOS. Windows and static musl strict routes remain refused; device runtime and physical capture qualification remain pending. Qualified Opus, AAC and ALAC decode natively; compatibility outside those profiles is separate. See [formats](formats.md). To explicitly choose an ordinary backend for a command:

```sh
AEDE_AUDIO_BACKEND=native aede play /path/to/song.flac
AEDE_AUDIO_BACKEND=ffplay aede play /path/to/song.flac
```

`native` requires that route rather than silently falling back; ffplay must be installed for its route. Aède sends processed `f32le` blocks to ffplay. The native path receives processed samples through a preallocated frame-aligned ring; its Aède callback does not allocate, lock or log. It can still have queue shortages or host errors. Aède records listens asynchronously so history writes do not block the decode loop.

`aede play --list-devices` lists native names and IDs without opening playback. An explicit `--output-device` disables automatic substitution/fallback; strict mode also refuses forced ffplay. See [playback policies](../cli/play.md#playback-policies-and-strict-output) for admission and static Linux archive limits. Neither a listed device nor successful software route admission proves physical digital identity.

Direct ALSA has software simulation and synthetic Linux-configuration API checks; native Linux compilation, linking, runtime and digital-capture acceptance remain unverified. Those checks must succeed on the target platform before its hardware output can be advertised as validated.

## Shared single-file preview

In automatic PCM mode the shared player tries the decoded source rate first. If the device cannot open it, playback can use the default device rate and resample. An explicit profile rate remains mandatory. Clients can read both rates in Hz with `MinimalPlayer::pcm_rates()`. Stopping or replacing playback cancels any pending retry.

When seeking, the player prepares a replacement queue before switching streams. The wait is bounded by the configured buffer duration and can end early for a short remaining passage. A paused track remains paused.

## Read the stage report

Look for the playback policy, device/backend and format, source/output rate and channels, normalization source and gain, normalization/tone reserves, and any required conversion. Without-effects reports adaptations and any precision-reducing integer conversion rather than claiming strict output. Strict reports source preservation separately from unmeasured physical capture. A disabled stage differs from an unavailable one. Dynamic gain reduction remains unavailable without a limiter; the CLI does not invent a limiter meter from the hard guard.

## Output peak snapshot

The output meter observes complete guarded PCM submitted to the sink. It reports submitted frames, sample peak before/after the guard, an oversampled true-peak estimate when available, and the number of samples changed by the guard. A sample peak of 1 corresponds to 0 dBFS; smaller amplitudes are below full scale. Unknown/unavailable true peak must not be read as zero.

At 192 kHz and above, true peak is unknown because the current meter no longer oversamples. Meter failure can also make it unavailable. Incomplete output-span statistics are explicitly unavailable rather than claimed complete. Measurements precede native dither/device conversion and do not measure physical sound. [Source loudness](measurements.md) is measured separately before processing.

## Shortages, host errors and drain

Consumed-frame counters, bounded queue occupancy, queue shortages and host xruns distinguish late decoded data from driver scheduling/output problems. An **underrun** means the output needs samples before they arrive; exact silence may be emitted. Not every recoverable route/scheduling notification is a fatal error, but it remains visible as a warning.

Strict output treats programme underruns, route changes and unknown output errors as terminal preservation failures, with no automatic recovery. Ordinary and strict native history count output consumption and require successful source EOF before completion. Interrupted ffplay history estimates listening from submitted frames and active time. Remote history follows client acknowledgements. Physical DAC playback requires a separate measurement.

Final drain and output-format changes keep transport controls usable. Native drain treats five seconds without consumed-frame progress as an error. Ordinary CPAL adds an approximately 100 ms host allowance in active time, not while paused; direct ALSA uses reported hardware delay and successful nonblocking drain instead. Neither is physical proof that a sample emerged from the DAC. These limits do not certify latency, seamless joins or NAS performance.

If playback fails, keep its diagnostic message, verify backend dependencies and file/layout compatibility, and compare with flat tone/normalization off. Do not delete original files or data stores to repair an audio-device error. [Continuity](continuity.md) separates tested PCM joins from unmeasured physical playback.

## Bit-perfect acceptance evidence

| Check | Evidence and current scope |
| --- | --- |
| FLAC source MD5 and independent PCM reference | A present FLAC audio digest is compared at complete source EOF. An independent PCM reference supplies the source oracle for FLAC/WAV tests; WAV has no FLAC digest. Neither alone validates downstream output. |
| Exact adapters, queue and transport tests | Establish software sample/frame behavior for the implemented scope. Simulations and synthetic captures do not establish native Linux or hardware behavior. |
| Native Linux compile, link and playback | Must run on the actual GNU/Linux host and direct ALSA device. Synthetic Linux-configuration API checks are insufficient; native acceptance remains pending. |
| Complete digital capture comparison | Requires exact programme samples after documented packing/widening and one fixed latency offset, with route/format/load records. Actual hardware capture acceptance remains pending. |

The [strict acceptance protocol](../coding/bit-perfect-acceptance.md) defines the reference, capture provenance, trial matrix and retained evidence. A software loopback validates its observed software path; a hardware digital return validates only its recorded boundary. Do not use analogue correlation, gain fitting, resampling, drift correction or a sample-error tolerance to turn a difference into an identity pass. Accept only the route/settings and format cells actually measured.

The [native Phémios effects](effects.md) have separate preventive-gain and true-peak reduction telemetry. CLI meters and the default sample guard do not acquire limiter measurements from sharing the DSP library. Explicit `--ramp-ms` uses the native CLI callback and refuses forced ffplay, DoP and strict bit-perfect.

## Shared renderer settings

The shared preview player seeks directly to the containing packet in native FLAC files with a known length, then discards only the leading frames of that packet. It keeps the PCM output and DSP preparation required for a seek. Other formats, targets at or beyond the declared end, and failed packet positioning fall back to progressive decoding. A skipped FLAC prefix leaves full-stream integrity evidence partial.

During a seek, the previous preview remains active while the replacement stream starts paused and buffers the target position. The handoff waits for a device callback and the normal startup reserve, or for a short suffix to finish decoding. If the replacement fails to fill within the configured buffer duration, the normal startup buffering path still applies. Device stream replacement can still have host-dependent latency.

The preview cursor starts on a decoded source frame. If the requested position is beyond the end, progressive decoding sets the cursor to the actual end of the source. Once confirmed, that source end also bounds the cursor when the last resampled frame rounds up. Muting keeps the selected volume and prepared audio in the queue. The device callback emits silence while playback advances, and unmuting restores the queued programme on the next callback.

Live preview filter changes are checked against the DSP speaker layout before queuing. A multichannel programme rejects headphone crossfeed, independent left/right output EQ and stereo output IRs while the current audio continues. Stereo DSP on a device with spare outputs still accepts stereo filters.

Version-one playback profiles accept an optional `render` object: `target_lufs` (−30 to −9, default −18), `output_rate` (null/automatic or an admitted clock), `quality` (`standard`/`high`) and `buffer_ms` (100–4000, default 500). Normalization remains off/track/album. All validation, gain ownership, conversion and JSON merging live in Aède; clients only edit the shared document. Defaults preserve existing profiles. `high` doubles the sinc filter budget from 256 to 512 frames when conversion is needed; it uses more worker CPU and does not imply a measured audible improvement. Requested clocks fail explicitly if the device cannot supply them. Original-bit routes refuse PCM renderer settings.

Native PCM queues reserve one fifth of their capacity at startup and recovery, with a 50 ms minimum. At 48 kHz a 100 ms capacity holds 4,800 frames versus 24,000 at the 500 ms default. A shorter reserve reduces the amount of already processed audio before a live change and increases sensitivity to worker scheduling delays. Phémios requests a bounded 1–5 second server ACK window when necessary; the default remains one second. ACKs still count consumed source frames, never prebuffered audio or inserted silence. Driver Xruns are counted and remain recoverable; other terminal output faults retire playback. No buffer guarantees deadlines under arbitrary load. DSP, decoding, HTTP, hashes and UI polling stay off the device callback.

When the callback requests more frames than the configured startup or recovery reserve, output waits for a complete callback up to the queue's capacity. A full queue can still deliver frames to a larger callback. Closing input releases any remaining audio below the reserve.

## Shared final PCM quantization

`aede-dsp::OutputQuantizer` owns the final float-to-integer policy, endpoint saturation and continuous TPDF sequence. `aede-audio::device_samples::DeviceSample` owns CPAL word packing once, including signed/unsigned 24-bit formats. CLI native output, Phémios callbacks and FlacCompagnon preview use that same adapter. Clients no longer implement final rounding/exactness tests or device-word packing. No new dependency is required. Device-free/decode-only builds retain their feature isolation.

Without-effects/plain PCM uses `PreserveExact`: an exactly representable sample is retained without dither; a necessary reduction uses TPDF. Processed profile playback uses `Tpdf`. Floating sinks retain finite sample values and never consume dither. Non-finite values become counted silence before any integer conversion. This float route cannot recover 32-bit source information already lost during decoding to f32; original integer playback retains its separate exact session.

The device adapter gates exact zero (including negative zero) to the format's digital silence, keeping mute, padding and pause/EOF tails silent without consuming dither. It is explicitly a silence-gated device policy, not an unconditional noise-floor guarantee. Paused/starved output never consumes source frames. The callback owns one converter through ordinary block/track boundaries; switching policy does not reset its sequence. Final dither is applied after processing/protection, not on the wire or in analysis. The existing produced-PCM meters remain before this conversion; a last-LSB change after those meters is not a new measured true-peak guarantee.

Tests cover every PCM16 word and widening, endpoint packing, invalid input, sub-LSB mean/variation, floating identity, continuous callback splits, exact control silence and wide-interface unused speakers. Original integer/DoP tests remain authoritative for their separate routes. Physical noise, DAC behavior and other-platform runtime acceptance remain unqualified by source-only checks.

Native preview EOF now requires both an exhausted closed PCM queue and the final callback’s predicted host-playback deadline. `aede_audio::output_tail` shares that deadline observation with Phémios suspension. A later zero-only callback cannot shorten or indefinitely postpone already queued audio. Missing/implausible driver timing uses a 100 ms scheduling allowance plus the final block duration; this remains an estimate rather than physical DAC acknowledgement.

A pause after the last programme frame still lets the callback observe the producer closing an empty queue. Completion retains the final host-playback deadline. PCM device negotiation excludes DSD-only candidates before ranking compatible channel counts and sample formats at the selected clock.

For 64-bit integer destinations, integral sample magnitude and one-LSB dither are combined in integer arithmetic: adding that noise to a large f64 magnitude would erase it before conversion. This preserves the intended low-level noise without increasing the precision of the f32 source signal.

## Live source controls and aggregate curve editing

`PlaybackProfile::live_source_controls` prepares bass/treble/preamp changes against captured source evidence and album corrections, without reapplying normalization. Normalization, source routing, render settings and protection retain their ordinary lifecycle. The shared `PcmSession::update_controls` retains absolute targets per pending track; the front target crossfades shelves and ramps gain over 10 ms, frame-linked across channels. Converter history, frame attribution and final completions are preserved. Repeated shelf edits retain one latest prepared target. These transitions happen in the producer, without device-callback allocation.

`equalizer_curve_point` edits the selected filter against the sum of the other native transfer functions; `equalizer_add` explicitly adds one parametric band up to the existing 32-band limit. Curve handles carry optional aggregate `curve_y`; legacy raw parameter handles/operations stay valid. Both operations enforce channel linking, parameter limits, effective clock and native profile admission. The analytical response designs coefficients once per active band, not once per display sample.

The initial parametric layout has six neutral bands. Strict `equalizer_remove` removes one selected parametric slot, retains hidden slots and the other channel, and refuses the final remaining band. Strict `equalizer_reset` restores the complete initial EQ only; preamp, normalization, convolution and crossfeed remain unchanged. These operations return drafts through the same JSON editor and advertise `band_actions` to compatible renderers. Existing explicit eight-band or other retained profiles are not migrated or truncated implicitly.
