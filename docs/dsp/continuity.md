# Continuous decoding and album joins

An album transition can contain intended silence or deliberately continuous music. **Gapless** means adding/removing no unintended audio at the join, not deleting all silence found in files. Compressed formats can include encoder delay/padding that must be interpreted before joining playable frames.

## What is implemented

The progressive decoder supplies finite, complete PCM frames without decoding the whole selection first. Real fixtures verify playable frame counts for FLAC, WAV, LAME MP3 and native Vorbis. The decoder trims declared MP3 encoder delay/padding and Opus pre-skip/end boundaries. Qualified Opus, AAC/ALAC and the other listed file profiles decode natively; an optional compatibility path remains outside native admission. See [compatible formats](formats.md). Corrupt/truncated bounds, detected chained Vorbis resets and missing valid end bounds are errors rather than invented frame counts.

Matching output formats reuse a native stream or the ffplay process. A shared continuous processing session preserves compatible tone and rate-conversion state at natural track joins, rounds cumulative frame boundaries, and attributes delayed converter output to the original track/gain. The converter tail is flushed once at group end. A real FLAC-to-MP3 fixture verifies exactly concatenated PCM without inserted frames.

## When a fresh session is needed

Input/output/tone incompatibility starts a new processing session. An output-format change reopens the sink. Skip, Previous, Stop and failed sources discard pending processing state instead of leaking old audio into the next selection. Going naturally to the next compatible track is different from explicitly skipping.

```sh
aede play "A Continuous Album" --normalize album
```

Use a catalogued album selection with shuffle off to preserve its order and album normalization. The CLI drives the queue with repeat off/one/all and uniform or smart shuffle. On Unix terminals and the native Windows console, Space pauses/resumes, `n`/Right moves forward, `p`/Left goes back or restarts after three seconds, `[`/`]` moves ten seconds, `r` changes repeat, `z` changes shuffle, and `q` or Ctrl-C stops, without Enter. Redirected input disables these keys; Windows console/device acceptance remains pending. A seek discards queued audio and processing state; compatible natural repeats retain the continuous session. See [play](../cli/play.md) for modes, history and the Expert smart-shuffle explanation.

## Command ramps and bounded reserve

Native explicit start/resume/pause/stop uses a 5 ms gain ramp by default. `aede play "An Album" --ramp-ms 20` chooses 20 ms; integer 0–100 ms is accepted and zero disables smoothing. Phémios Playback Settings captures the choice at the next output opening, including local CDs. Natural compatible joins do not rearm the ramp. This is separate from crossfade and a limiter’s lookahead; DoP and strict bit-perfect do not apply PCM ramps. An explicit CLI option requires native output.

Phémios retains a 100 ms startup/rebuffer threshold in its half-second ring; a completed shorter source can drain immediately. The CLI also uses a bounded half-second queue but does not promise the same startup threshold. Decode ahead into bounded PCM rather than relying on loading an entire track into RAM: memory alone cannot guarantee audio-thread scheduling.

## Hardware boundaries

The native ring has a bounded 500 ms capacity at the negotiated rate, not unlimited buffering. Slow file opening/decoding can exhaust it and cause underrun silence. Device buffering, scheduler delays and format reopening can also affect audible joins. **Physical gapless playback has not been measured on hardware**, including processed joins. Software PCM continuity is valuable evidence, not a promise about every device.

Final output drain observes consumed-frame progress and polls controls, with an approximate active-time host allowance. It is not physical acknowledgement that the last sample emerged from a DAC. See [Output diagnostics](output.md) and the [technical join/drain contract](../design/playback.md).

The animation illustrates intended joins, trimming and resets; it does not play or verify a real album.
