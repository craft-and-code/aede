# Mono, stereo and multichannel audio

A **channel** is one signal intended for a speaker position. A channel count alone does not tell which is front-left, center or rear-right. Aède preserves a known speaker mask/layout when the decoder can supply it and refuses to invent positions for unsupported multichannel audio.

## Local playback mapping

Mono and stereo retain their ordinary channel meaning. The ordinary CLI without-effects and DSP routes downmix known multichannel sources to stereo before output protection. The shared native renderer used by Phémios and FlacCompagnon can instead preserve conventional layouts through eight channels (7.1), with stereo/mono fallback when no compatible device configuration is available. The initial strict bit-perfect profile accepts mono/stereo only and refuses multichannel rather than downmixing it. Supported conventional downmix masks cover 2.1, 3.0, 3.1, quad, 4.0, 5.0, 5.1, 7.0 and 7.1. A recognized count with an unrecognized mask is still refused.

**Downmix** means combining channels, not simply discarding every channel except left/right. Center contributes to both sides; surrounding channels contribute to their relevant side. Ordinary center/surround coefficients are −3 dB (about 0.707), inspired by ITU-R BS.775. In 7.1 the side/rear pairs each use −6 dB before final scaling. Each stereo row is conservatively scaled so coherent full-scale contributors cannot overload the resulting sum.

For a 5.1 illustration, left receives front-left + 0.707 center + 0.707 left-surround, then the conservative row scale; right is analogous. Actual matrices depend on the known speaker mask. This can lower the overall level while retaining content from those channels. It is not a universal theatrical mastering recipe.

## LFE is omitted

The `.1` LFE channel is **low-frequency effects**, not all bass from the music. Aède omits it in the current stereo downmix. Bass already in the main channels remains. Bass management and a subwoofer crossover remain separate work. Shared profiles already provide source-channel routing, gain/polarity, fractional delay, EQ and mono IR before speaker mapping or stereo fold-down. On a native multichannel route the LFE retains its named position; its omission applies to the default stereo downmix.

```sh
aede play /path/to/known-5.1-file.flac --normalize off
```

No downmix CLI flag is required: the local player chooses the supported stereo path. Turning normalization off does not turn mapping off. If layout is unknown/unsupported, expect a clear error instead of guessed audio placement.

## Decoder and output limits

FFmpeg fallback decoding currently cannot supply a trustworthy speaker mask above stereo, so such multichannel fallback cannot be downmixed by Aède; mono/stereo remain supported. Source format/layout is retained for diagnostics even when playback format becomes stereo. The [native PCM route](../server/playback.md) retains stereo by default. An explicit `native_channels: true` native-clock request can preserve source channels through eight positions, confirmed by the returned speaker mask. This is floating-point PCM transport, not an original-integer bit-perfect guarantee. [Subsonic/OpenSubsonic](../server/subsonic.md) transfers the original encoded file, leaving decoding and channel mapping to its client.

The downmix is a zero-processing-latency matrix with no per-block allocation; it does not account for host/device buffering. The interactive model illustrates known channel paths and omitted LFE. It does not auto-detect your speakers or send multichannel sound.

See [Output selection](output.md) and [future channel/bass-management ideas](premium.md).

For multichannel ALAC only, `--assume-alac-layout` and Phémios Playback Settings can opt into Apple order when a declaration is absent. The default remains strict; contradictory declarations stay errors. This is an explicit decoding policy, not speaker auto-detection. [Formats](formats.md) explains the supported layouts.

See the [shared speaker output contract](../design/room-correction.md#native-speaker-output-up-to-71) for device negotiation, stereo-only effect restrictions, layout transitions and pending hardware qualification.
