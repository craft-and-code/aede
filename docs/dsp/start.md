# Understand Aède's audio processing

DSP means **digital signal processing**: calculations on the sound during playback. Aède's current DSP changes the playback stream, never the original file or its tags. It does not replace the listening-volume control. Local `aede play` defaults to without-effects; `--playback=dsp` or explicit non-neutral effects selects shared processing. Its strict bit-perfect policy instead uses typed source samples and an exact bypass. The authenticated native PCM route keeps its separate processed-PCM contract.

The [compatible format list](formats.md) covers native FLAC32/Ogg FLAC, PCM, ALAC/AAC, MPEG/Ogg codecs, APE, WavPack, Musepack, DSD/DST, SACD ISO and Matroska. It distinguishes file decoding, DSP and device output. Recent source additions require an application/engine version that includes them.

Phémios exposes the shared DSP during listening, including parametric and graphic EQ, preamp, true-peak protection, convolution and headphone crossfeed. See [the measured response and bench results](effects.md#measured-response-during-playback).

## Three local playback modes

The diagrams show synthetic PCM samples, not a measurement of a device. They describe local `aede play`; network clients retain their separate playback contracts.

| Mode | Signal illustration | Behavior |
| --- | --- | --- |
| **Without effects** — default, `without-effects` | ![Uncorrected samples; output adaptation remains possible.](../../site/assets/audio/without-effects.svg) | No selected normalization or tone correction. Prefer the source rate and exact samples; report necessary rate, channel or precision adaptation. This is not a strict bit-perfect guarantee. |
| **Strict bit-perfect** — `bit-perfect` | ![Identical PCM values, rate and channel order on the strict software path.](../../site/assets/audio/bit-perfect.svg) | Preserve the admitted source samples without modifying stages. Refuse incompatible sources or outputs; require an explicit output device. |
| **DSP** — `dsp` | ![Level and tone processing intentionally change the PCM samples.](../../site/assets/audio/dsp.svg) | Apply normalization and chosen tone settings, with headroom, output protection and conversion as needed. Leave original files untouched. |

The strict profile accepts native FLAC and integer PCM WAV, 16/24/32-bit mono/stereo. It uses direct ALSA on glibc Linux or the shared exclusive integer backend for an explicitly selected eligible USB CoreAudio device on macOS. Windows and static musl builds have no admitted strict backend. Software checks do not establish native-device runtime or physical digital identity; platform and digital-return qualification remain pending. See [playback policies and strict output](../cli/play.md#playback-policies-and-strict-output) for commands, discovery and limitations.

Present FLAC audio MD5 is checked in **all three modes**, on original decoded integers before any DSP. Its verdict requires complete decoding and does not certify the device output; follow [the MD5 diagram and verification states](../integrity.md#flac-audio-md5-during-playback).

## Follow a sample from file to output

1. The decoder turns compressed/file audio into PCM: a sequence of numerical samples. Each frame contains one sample per channel; stereo has left and right together.
2. Known multichannel layouts can be mapped to stereo, with LFE omitted and conservative scaling.
3. The native output chooses a supported sample format/rate; when needed, a stateful bandlimited converter changes the rate.
4. A fixed track/album normalization decision changes level, subject to a peak-aware cap.
5. Optional broad bass/treble shelves apply their tone correction, with additional headroom for boosts.
6. A final sample guard clamps unexpected values outside full scale and reports its interventions.
7. Meters observe the submitted PCM; the selected sink sends it to the device. DSP native integer output adds TPDF dither while quantizing; floating output bypasses that conversion.

The order above describes the DSP path. Without-effects skips chosen normalization and tone, prefers the source rate, and avoids dither when a native integer sample is exactly representable; necessary conversion/downmix/protection may remain and is reported. Strict mode bypasses every modifying stage and refuses incompatible sources or outputs. Missing-loudness capture in DSP watches **original source PCM before processing**, so later normalization does not measure its own gain/EQ as if it were the source. Output metering observes submitted PCM **before** device conversion. It does not measure your speakers.

The default [native PCM route](../server/playback.md) also decodes, maps known channels to stereo, applies rate conversion when needed, and uses normalization, tone/headroom and output protection. Its explicit interactive native-channel mode instead retains supported source layouts through eight channels; native clients negotiate their device output separately. Its client owns the audio device and final device conversion. Single-track and finite-queue playback reuse existing loudness data without learning new measurements; compatible queue joins share processing state. [Subsonic/OpenSubsonic](../server/subsonic.md) transfers original encoded audio without server DSP; its client owns decoding and any playback processing.

A shared DSP profile additionally selects optional source-channel processing before mapping, and output EQ, convolution and stereo crossfeed before the final protector. These stages use the same core as native preview; see [shared effects](effects.md).

## Native client effects and transitions

The shared DSP also supplies optional true-peak protection, WAV convolution and headphone crossfeed in Phémios, alongside native DSP crossfade. These are implemented source features, disabled by default; they are not new CLI flags. [Native client effects](effects.md) explains activation, output capture and validation.

PCM command ramps are configurable from 0 to 100 ms, default 5 ms, independently of normalization and tone. The CLI exposes `--ramp-ms`; Phémios exposes Playback Settings. Zero disables smoothing; compatible natural joins and original-bit DoP remain separate.

## Your current controls

```sh
aede play "An Album"
aede play "An Album" --playback dsp
aede play "An Album" --normalize album --bass 3 --treble -2
aede play /path/to/song.flac --normalize off --bass 0 --treble 0
```

Replace example names/paths with yours. The local default has normalization off and flat tone. In DSP, automatic normalization uses album scope for catalogued album selections and track scope otherwise; `--normalize off|track|album` overrides it. Explicit track/album or nonzero bass/treble implies DSP if no policy was specified, and conflicts with explicit without-effects/bit-perfect. Bass/treble each accept −12 to +12 dB, default zero. Zero bypasses the shelves exactly; normalize off alone does **not** disable an explicitly selected tone correction or the ordinary output guard.

`--dsp-profile FILE` loads the shared profile, including target LUFS, output clock/quality/buffer, equalizer, convolution, crossfeed and true-peak protection. `--dsp-preset ID` selects a shared preset instead; these two inputs are mutually exclusive. `aede presets` manages the common local library and explicit AutoEq operations. The CLI has no interactive curve editor or arbitrary dither toggle; profile settings are not separate flags to guess. The [play command reference](../cli/play.md) covers selections and options; read [Output and diagnostics](output.md) to identify what actually ran.

For DSD, `--dsd-pcm-rate 88200|176400|352800` chooses the PCM conversion profile before device adaptation. Ordinary PCM files retain their decoded clock and measurement evidence. See [the three DSD clocks](resampling.md#dsd-distinguish-three-clocks).

## Start with the question you have

| Question | Guide |
| --- | --- |
| Which audio files can I open? | [Compatible formats](formats.md). |
| How do I change the command ramp? | [Continuity](continuity.md) and [native controls](effects.md). |
| Where are FIR, crossfeed and the limiter? | [Native Phémios effects](effects.md). |
| Why do two albums play at different levels? | [Normalization](normalization.md) and [measurements](measurements.md). |
| How can I adjust bass or treble? | [Tone controls](tone.md) and [headroom](headroom.md). |
| What happens to 5.1 audio? | [Channel mapping](channels.md). |
| Why did output change from 96 to 48 kHz? | [Rate conversion](resampling.md). |
| Does Aède send untouched integer samples? | [Playback policies](../cli/play.md#playback-policies-and-strict-output) and [integer output](dither.md). |
| Are album joins gapless? | [Continuous playback](continuity.md). |
| What do the moving bars mean? | [Spectrum display](spectrum.md). |
| Which effects might Premium add? | [Future Premium](premium.md). |

The website's interactive diagrams use synthetic signals to explain these ideas. They are not device measurements or audio-processing controls. The technical implementation/validation is recorded in the [DSP review](../coding/dsp-review.md) and [playback design](../design/playback.md).
