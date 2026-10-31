# Optional effects in native Phémios

The shared Aède DSP implements these effects, exposed in Phémios Playback Settings. They are disabled by default and require a native application and Aède engine containing the reviewed changes. Their implementation does not settle future Premium pricing. The CLI and FlacCompagnon preview do not acquire these controls merely by sharing the library.

## Available controls

| Control | Behavior |
| --- | --- |
| Parametric equalizer | 1–32 selected bands, eight neutral bands by default. Bell/shelf/high-pass/low-pass/notch, individual bypass, frequency, gain where applicable and Q. Hidden bands are retained; active frequencies must remain below output Nyquist. |
| Preventive gain | Uses current source peak evidence from FlacCompagnon when available, with conservative reserves for tone, parametric equalization, impulse response and crossfeed. Missing evidence remains explicit. |
| True-peak protection | Linked stereo gain, default ceiling −1 dBTP, adjustable from −24 to −0.1 dBTP. Uses 8× peak reconstruction, 5 ms preview and 100 ms release. This preview is separate from the transport ramp. |
| WAV convolution | Local mono or independent stereo PCM/float impulse response, up to 1 MiB and 65,536 taps per channel after adaptation. Preserves its gain, leading delay and final tail; no automatic room measurement or normalization. |
| Headphone crossfeed | Moderate filtered opposite-channel feed, adjustable from zero to full wet. Zero bypasses it exactly; this is not binaural/HRTF rendering. |
| Track overlap | Optional native DSP crossfade, 0–10 seconds. Zero retains natural compatible joins without overlap. |

Choose DSP before activating these effects. Without-effects, original-bit DoP, Audio CD and HQPlayer retain their separate routes. Normalization, bass/treble and preamp are captured for each prepared visit; the advanced effect profile is captured when the native output opens. Restart playback explicitly to apply a changed advanced profile to the output.

Convolution and peak preview add bounded processing delay; they do not insert fake source frames. Compatible natural joins preserve processing history and programme EOF drains the impulse response tail. The source position does not advance through that tail.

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

The shared profile editor exposes cutoff, opposite-channel attenuation, linked/manual direct compensation and light/reference/strong recipes. Existing reference PCM and zero-strength bypass are preserved. IR inspection shows source/prepared clocks and taps, adaptation delay, retained silence, impulse envelope and actual magnitude response. Produced-PCM diagnostics show 100 ms exponential RMS, accumulated peaks, applied local gains, preventive attenuation, limiter reduction and software buffering/tail counters. They may lead listening by the device queue depth. Settings apply at the next output opening. See [the processing contract](../design/playback-effects.md#shared-advanced-controls-and-observations) and `aede presets inspect ID RATE`.
