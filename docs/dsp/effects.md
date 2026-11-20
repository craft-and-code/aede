# Optional effects in native Phémios

Aède owns the shared profile, algorithms, presets and validation used by native Phémios and FlacCompagnon preview. The CLI loads the same document with `--dsp-profile FILE` or a saved profile with `--dsp-preset ID`. Optional effects require a profile enabling them and an application/engine containing the corresponding source changes; this does not update installed Apps or settle future Premium pricing.

## Available controls

| Control | Behavior |
| --- | --- |
| Equalizer | 1–32 parametric bands, six neutral bands initially, or graphic layouts with 10/15/31 bands. Linked or independent L/R, individual bypass and frequency/gain/Q controls. The common editor includes movable frequency/gain points and Q-width handles. Active frequencies must remain below output Nyquist. |
| EQ level compensation | Optional fixed, stereo-linked estimate based on the filter response, bounded to ±12 dB. It is not programme loudness measurement; preventive gain and protection take priority. |
| Preventive gain | Uses current source peak evidence from FlacCompagnon when available, with conservative reserves for tone, parametric equalization, impulse response and crossfeed. Missing evidence remains explicit. |
| True-peak protection | One linked gain across the admitted output bus, default ceiling −1 dBTP, adjustable from −24 to −0.1 dBTP. Uses 8× peak reconstruction, 5 ms preview and 100 ms release. This preview is separate from the transport ramp. |
| WAV convolution | Local mono or independent stereo PCM/float impulse response, up to 1 MiB and 65,536 taps per channel after adaptation. Preserves its gain, leading delay and final tail; no automatic room measurement or normalization. |
| Headphone crossfeed | Stereo headphone feed with strength, cutoff, opposite-channel attenuation, direct compensation, 0–2,000 µs extra delay and 6/12/24 dB/octave slope. Light/reference/strong recipes are available; zero strength bypasses it exactly. It is not binaural/HRTF rendering or automatic headphone detection. |
| Track overlap | Optional native DSP crossfade, 0–10 seconds. Zero retains natural compatible joins without overlap. |

The common editor also searches/downloads prepared AutoEq profiles explicitly, imports local text and manages a shared local preset library with import/export. Guided room correction accepts imported REW/FRD magnitude or an explicit selected-speaker microphone capture, optional calibration and a preview before Apply. It designs relative-magnitude parametric EQ, not a measured room IR or phase correction. See the [shared correction contract](../design/room-correction.md).

Choose DSP before activating these effects. Without-effects, original-bit DoP, Audio CD and HQPlayer retain their separate routes. Normalization, bass/treble and preamp are captured for each prepared visit; the advanced effect profile is captured when the native output opens. Compatible EQ/FIR/crossfeed changes use prepared live filter transitions. Broad bass/treble/preamp edits use a separate coupled live source transition against captured normalization/routing; normalization, I/O and limiter configuration require reopening when changed. Already queued PCM plays before an admitted update.

Convolution and peak preview add bounded processing delay; they do not insert fake source frames. Compatible natural joins preserve processing history and programme EOF drains the impulse response tail. The source position does not advance through that tail.

## Measured response during playback

In Phémios stereo playback, the main reserve stores decoded PCM upstream of the adjustable effects. The player maintains a short queue of processed audio for the device. The source reserve can absorb delivery delays while the equalizer and preamp respond during playback. The player temporarily renders more audio ahead before preparing a costly filter, such as a long impulse response.

| Reserve | Control | BlackHole, before → after | Apogee Duet 3, before → after |
| --- | --- | --- | --- |
| 100 ms | Equalizer | 107.0 → 47.6 ms | 110.7 → 49.4 ms |
| 100 ms | Preamp | 150.4 → 57.6 ms | 158.6 → 61.4 ms |
| 500 ms | Equalizer | 508.1 → 46.9 ms | 509.3 → 49.4 ms |
| 500 ms | Preamp | 551.8 → 57.2 ms | 557.0 → 59.7 ms |

The table gives median time from command dispatch to the native player until the first 1% of a 6 dB amplitude change. The bench used a 2 kHz carrier at 96 kHz, with digital capture through BlackHole and analog loopback through the Duet 3. On the Duet, all 16 changes reached 99% in 66 to 73 ms. Interface interaction time is outside the measurement.

## What the bench verifies

See [the REW measurement bench](bench-rew.md) for the three waveforms at the source, DSP output and analog return, and for the repeatable capture method.

- **Control response.** On the Duet at 48 kHz, the largest difference between measured analog and digital responses relative to neutral was 0.005 dB from 20 Hz to 20 kHz across the tested tone, gain, and EQ profiles. This measures how closely the loopback follows the intended correction.
- **Neutral playback.** Through BlackHole at 96 kHz and unity gain, 9,216,000 values from the 24-bit stereo PCM source were reproduced exactly. Measurements of active profiles compare the intended changes. The [strict bit-perfect mode](output.md#bit-perfect-acceptance-evidence) has a separate output contract.
- **Track joins and rapid control changes.** At a fixed 96 kHz output rate, both joins in a 48 → 96 → 48 kHz queue matched the reference render through BlackHole. The sets of 242 rapid changes on BlackHole and on the Duet finished without missing frames or detected gaps.
- **Convolution.** Four BlackHole captures after optimization verify the activation and removal of a 65,536-tap unit impulse at both reserves. This impulse allows a sample-by-sample comparison with the original PCM at the maximum convolution length.

These results come from one Mac and two measurement paths, one virtual and one analog loopback. They apply to builds containing the revised processing path. The [continuity measurements](continuity.md) complement player counters. On the Duet, fifteen captures at a settled 96 kHz showed no phase step, including ten from Phémios with fixed settings. Direct CoreAudio playback reproduced the step after a 48-to-96 kHz switch, including runs with the Apogee utilities closed. This locates the phenomenon in the Duet path while leaving the USB driver and converters unresolved.

## PCM command ramps are independent

The CLI's `--ramp-ms N` and Phémios's PCM transition setting accept integer 0–100 ms, default 5. Zero disables command ramps. They affect explicit start/resume/pause/stop edges, including without-effects PCM and local CDs in Phémios. They do not add a fade at compatible natural joins, process DoP words or change strict bit-perfect admission. An explicit CLI ramp requires the native output; forced ffplay, DoP and strict bit-perfect refuse that option.

Phémios applies a changed ramp to the next output opening; pause/resume retain the current output's captured value. [Continuity](continuity.md) explains the bounded buffer and the distinction from crossfade and protection lookahead.

## Different kinds of delay

Command ramps avoid a gain discontinuity at starts or interruptions. The protector's 5-ms lookahead waits for future samples to limit a peak. The advanced processor also smooths volume changes over 5 ms. The PCM buffer is a reserve against late decoding. Changing `--ramp-ms` or its Phémios preference does not change these other times.

Convolution retains the chosen impulse's delay and tail. These delays do not measure DAC latency or invent extra source duration. A higher-rate output contains more frames for the same duration; see [DSD and output clocks](resampling.md#dsd-distinguish-three-clocks).

## Read the diagnostics

Phémios distinguishes desired settings from active processing, known from unknown preventive peaks, true-peak gain reduction and sample-guard interventions. A guard intervention is clipping protection, not a true-peak limiter meter. Measurements precede callback ramps, integer dither, the OS mixer and the DAC.

The software checks include direct convolution references, independent peak measurements, continuous/split inputs, malformed responses and account retirement. They do not establish physical DAC fidelity or listening preference. The [engineering contract](../design/playback-effects.md) records algorithms, limits and qualification.

## Advanced crossfeed and DSP feedback

The shared profile editor exposes cutoff, opposite-channel attenuation, linked/manual direct compensation and light/reference/strong recipes. Existing reference PCM and zero-strength bypass are preserved. IR inspection shows source/prepared clocks and taps, adaptation delay, retained silence, impulse envelope and actual magnitude response. Produced-PCM diagnostics show 100 ms exponential RMS, accumulated peaks, applied local gains, preventive attenuation, limiter reduction and software buffering/tail counters. They may lead listening by the device queue depth. Compatible filter edits use the shared prepared transition; incompatible settings apply at the next output opening. See [the processing contract](../design/playback-effects.md#shared-advanced-controls-and-observations) and `aede presets inspect ID RATE`.

Native client routes can preserve known layouts through 7.1 or fall back to stereo. Crossfeed, active independent L/R output EQ and stereo output IR require a stereo DSP bus; individual speaker controls use the shared source-channel stage instead. A stereo programme on an eight-channel-only interface retains stereo effects and silent unused outputs. Hardware speaker order and acoustic acceptance remain pending.
