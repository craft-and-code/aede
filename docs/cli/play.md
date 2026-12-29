# play — Play local music

play accepts an existing file, recursively ordered folder, M3U/M3U8, saved collection or catalogued name. Use collection:NAME to select a collection explicitly. Relative playlist entries resolve beside the playlist, not the terminal’s working directory. M3U/M3U8 input is limited to 16 MiB and must be a regular local file. A detected change during the read stops playback setup so it can be retried. Source paths must be valid UTF-8 so history and loudness keys cannot alias different filenames. File/folder playback can start without scanning; catalog names and collections need the catalog.

A selection such as `AC/DC` can name a catalogue entry. A relative path with multiple parts first checks the filesystem, then requires an exact name match. Prefix a relative file or folder with `./` to select it explicitly.

Playing a catalogued artist’s discography orders the albums from the earliest known year to the most recent. Undated albums and older records with a stored year of zero come last.

In macOS/Linux terminals and the native Windows console, playback accepts the keys below without Enter. With redirected standard input, interactive controls are disabled and the selection advances automatically using the requested repeat and shuffle modes. Listening history is recorded in personal data. Windows console input is implemented; acceptance on an actual Windows console and audio device remains pending.

Playback without effects is the default: normalization is off and bass/treble are flat. Aède prefers the source rate but can make necessary output adaptations; this convenience mode is not a bit-perfect guarantee. Choose `--playback=dsp` for automatic album normalization on a catalogued album, or track normalization on other selections, toward -18 LUFS. Explicit non-neutral normalization or tone settings also select DSP when no policy is supplied. Current FlacCompagnon LUFS/true-peak results, tags or cached measurements can supply gain; missing loudness is measured without changing the current track's level midway. Bass/treble boosts reserve headroom. In DSP mode, catalogued sources also use the local owner’s per-album EQ/preamp correction when present, composed with any selected listening profile. Without-effects, original integer and DoP routes bypass it. See [album corrections](../design/annotations.md#personal-album-dsp-corrections).

Ordinary native output uses CPAL where available, otherwise ffplay; Qualified Opus/AAC/ALAC profiles decode natively; formats outside the admitted native profiles may require FFmpeg compatibility decoding. Static Linux release archives require ffplay and do not include the direct ALSA strict backend. The meter and ordinary output guard report sample overloads; this legacy route has no dynamic limiter; a shared profile can explicitly enable true-peak protection. Strict playback bypasses modifying protection. Hardware gapless behavior and digital-output identity remain unmeasured.

AEDE_AUDIO_BACKEND chooses local output: unset tries native then ffplay; native requires native output and refuses instead of falling back; ffplay explicitly selects that program. Other values are refused. For example, on macOS/Linux: `AEDE_AUDIO_BACKEND=ffplay aede play "/path/to/track.flac"`. On PowerShell, set `$env:AEDE_AUDIO_BACKEND = "ffplay"` before running play. This selects the output backend, not the decoder or DSP quality. An explicit `--output-device` must be honored and disables fallback. Strict playback always requires a named eligible native route and refuses forced ffplay.

`--dsp-profile FILE` loads the complete shared Aède profile: preamp, shelves, 1–32 parametric bands, inline convolution, crossfeed and true-peak protection. It selects DSP and refuses separate `--normalize`, `--bass` or `--treble`, original-bit DoP/bit-perfect routes and `--list-devices`. Version-one documents contain `version`, `processing`, `normalize`, `bass`, `treble`, `preamp` and optional effects, validated by the same code as native clients. Analyses still read original source audio. See the [shared contract](../design/shared-audio.md). Profiles can also retain independent guided room-EQ evidence and source-channel routing/gain/polarity/delay/EQ/mono IR before stereo downmix. Source controls require an exact known speaker mask and are refused on a different layout. Original-bit routes refuse active correction; analyses and source integrity still observe unmodified decoder PCM. Microphone acquisition is an explicit optional SDK/native-client service, not an automatic CLI playback action.

Profile files and portable preset imports reject repeated JSON keys, including within nested settings.

Prepared album normalization retains one fixed gain. Each reuse checks the source identities of every album member, including members already played. A changed source refuses playback and requires a new start instead of applying an old measurement or changing gain midway through the album.

## Syntax and arguments

```text
aede play <file|folder|m3u|collection|artist|album|track> [--playback without-effects|bit-perfect|dsp] [--output-device ID] [--dsd-output pcm|dop] [--assume-alac-layout] [--ramp-ms N] [--seek TIME] [--repeat off|one|all] [--shuffle off|random|smart] [--seed U64] [--lyrics] [--dsp-profile FILE | --normalize off|track|album] [--bass DB] [--treble DB]
aede play --list-devices
```

One selection; quote names/paths containing spaces. Prefix a saved collection with collection:.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--playback without-effects\|bit-perfect\|dsp` | Choose the local playback policy. Default without-effects unless non-neutral effects explicitly request DSP. Strict bit-perfect requires an eligible `--output-device`. |
| `--output-device ID` | Choose the exact host-qualified native device ID reported by `--list-devices`. A missing or unsupported device is an error; no default substitution or ffplay fallback. |
| `--dsd-output pcm\|dop` | Default PCM. `dop` transports original DSF/DFF DSD64/128 bits to an explicitly selected DoP-compatible CoreAudio, WASAPI or ALSA hardware DAC, without PCM conversion or fallback. Requires without-effects; effects and lyrics are refused. |
| `--dsd-pcm-rate 88200\|176400\|352800` | Native DSD listening clock before device adaptation; default 88.2 kHz. Retains the 30-kHz low-pass. Refused with DoP, bit-perfect and --list-devices. |
| `--ramp-ms N` | Set native PCM interruption ramps from 0 to 100 ms; default 5 ms. Zero disables smoothing. Explicit use requires native output and refuses ffplay fallback, DoP and strict bit-perfect mode. Applies to explicit start/resume/pause/stop, not natural joins. |
| `--assume-alac-layout` | Assume the conventional Apple speaker order for ALAC with missing multichannel chan layout (3–8 channels). Default off; playback only. Conflicting or malformed explicit layouts remain errors. Refused with bit-perfect, DoP and --list-devices. |
| `--list-devices` | List local native device names and IDs without playing audio. Use on its own, without a selection or playback options. |
| `--seek TIME` | Start the first played occurrence at seconds, `mm:ss` or `hh:mm:ss`, with up to three decimal places. Default zero. |
| `--repeat off\|one\|all` | Stop at selection end, repeat the current track, or repeat the selection. Default off. |
| `--shuffle off\|random\|smart` | Keep selection order, use uniform random order, or prefer progressive genre transitions. Default off. Smart mode needs a catalog. |
| `--seed U64` | Reproduce a shuffled order with an unsigned 64-bit seed. Requires random or smart mode. Otherwise a seed is generated and displayed. |
| `--lyrics` | Replace the spectrum with local lyric cues or a four-line untimed preview. Requires terminal output; never downloads lyrics. |
| `--normalize off\|track\|album` | Choose loudness normalization. Off outside DSP; in DSP, default album for a catalogued album and track otherwise. Explicit track/album requests DSP when policy is omitted; conflicts with explicit without-effects/bit-perfect. |
| `--bass DB` | Broad bass shelf, -12 to +12 dB. 0 is flat; positive boosts reserve headroom. |
| `--treble DB` | Broad treble shelf, -12 to +12 dB. 0 is flat; positive boosts reserve headroom. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Playback policies and strict output

| Policy | Signal and incompatibilities |
| --- | --- |
| `without-effects` | No selected loudness or tone correction. Prefer the source rate; supported conversion, downmix and ordinary output protection may still apply and are reported. |
| `bit-perfect` | Keep original integer samples, rate and mono/stereo channel order. No gain, EQ, resampling, downmix, limiter, guard or dither; exact container widening is allowed. An unsupported source, route or format is refused. |
| `dsp` | Apply selected normalization and tone, with supported rate/channel adaptation, headroom and output protection. |

Neutral options (`--normalize=off --bass=0 --treble=0`) are accepted in every policy. When `--playback` is omitted, `--normalize=track`, `--normalize=album` or a nonzero bass/treble value selects DSP; specifying a no-effects or strict policy with those active effects is an error. An explicit DSP policy keeps the existing automatic normalization unless overridden with `--normalize=off`. The policy and device are per-command choices; no saved per-device configuration is introduced. Native PCM v1 and client-controlled original-file streaming keep their separate contracts.

For a 96 kHz FLAC on an output limited to 48 kHz, without-effects can convert and report it, while strict playback refuses. If all representations and route conditions are compatible, no-effects may preserve the samples, but only strict mode enforces refusal instead of adapting.

Without-effects native integer output avoids dither for exactly representable values. A necessary precision-reducing conversion still uses the existing quantizer and reports its count; see [integer output](../dsp/dither.md). Strict playback never makes that compromise.

The first strict backend is Linux with glibc and direct ALSA hardware output. Use `aede play --list-devices`, then copy a hardware ID such as `alsa:hw:CARD=0,DEV=0` into `--output-device`. The source must be native FLAC or little-endian PCM WAV, integer 16/24/32 bits, mono/stereo. The opened route must establish the original rate, sufficient effective precision, channel association and neutral supported controls; plugin/mixer routes and unknown facts are refused. macOS now uses the shared dedicated integer backend for an explicitly selected `coreaudio:<UID>` USB output with matching exclusive signed-integer physical/virtual representation, original rate/channel association and sufficient effective precision. Windows and static musl builds still have no admitted direct strict backend. Device runtime and physical capture qualification of the macOS candidate remain pending. A glibc Linux source build requires the ALSA development headers and pkg-config used by native output.

The selected ALSA hardware must expose a readable playback channel-map control matching the opened PCM mapping. A missing map is refused even for a stereo device; a configured ALSA mapping alone does not establish the hardware order.

The direct ALSA implementation has software simulation and API-signature checks. Native Linux compilation, linking and runtime acceptance for this backend remain unverified; synthetic Linux configuration checks on another host do not establish them. Digital capture on the intended device is a further, separate acceptance step.

Strict errors, underruns and route changes stop preservation rather than silently enabling conversion or recovery. This is an implemented preservation policy with software checks, not a claim that every DAC is physically bit-perfect: digital capture acceptance for specific hardware/driver/settings remains pending. Aède does not change system volume to satisfy the route. Choose a suitable listening level on the DAC or amplifier before playback; sample preservation and true-peak limiting do not guarantee equipment protection.

Direct ALSA strict Pause requires hardware pause without discarding programme frames. If the selected hardware cannot provide it, Pause fails the strict stream instead of fading, restarting or skipping audio.

A present FLAC audio MD5 is checked during decoding in all three policies, independently of the sink. Its verdict becomes final only at complete source EOF, before a successful source completion. A missing digest remains unknown; the check is not a continuous comparison with the DAC. See [playback integrity](../integrity.md#flac-audio-md5-during-playback).

To validate a route, follow the [strict acceptance protocol](../coding/bit-perfect-acceptance.md) and retain its source, native-platform and digital-capture evidence separately. The [output guide](../dsp/output.md#bit-perfect-acceptance-evidence) summarizes what each check establishes. A synthetic comparison or a software loopback is not a hardware DAC verdict.

## DSD without PCM conversion

The unpublished candidate adds `--dsd-output=dop` with a known compatible native device: `coreaudio:<UID>` on macOS, `wasapi:<endpoint-ID>` on Windows, or `alsa:hw:<card>,<device>` on Linux. `aede play --list-devices` lists identifiers without starting audio; enumeration does not certify DoP compatibility. Example:

```sh
aede play "/path/to/track.dsf" --dsd-output=dop --output-device="coreaudio:COMPATIBLE-DAC-UID"
```

The source must be uncompressed DSF/DFF, DSD64/128, mono/stereo. Mono is copied bit for bit to both DAC channels. The carrier is 176.4/352.8 kHz; its payload remains DSD. CoreAudio requires matching non-mixable integer I/O; WASAPI requests exclusive RAW output; ALSA opens the exact hardware substream. All require stereo storage with 24 valid bits, the exact carrier rate and neutral controls. An incompatible DAC, file or format fails without PCM/ffplay fallback. `AEDE_AUDIO_BACKEND` must be unset or `native`. Set listening level on the DAC/amplifier.

Linux GNU enables ALSA DoP by default. The static musl build requires opting into `dop-alsa` with target libasound support. Windows/Linux native execution and all DAC trials remain pending; local cross checks establish source compilation only.

Pause, seek, order and history are supported; the PCM spectrum and `--lyrics` are unavailable. Track changes/seeks recreate the route and do not promise gaplessness. Relative seeks use the exact cursor and align to a DoP word. A seek to the end stops at EOF, including for a partial final word. History counts original bits handed to native output, without physical DAC acknowledgement. A visit shorter than one millisecond adds no listening event or counter and does not rewrite personal data. Existing Apps and Phémios PCM transport remain unchanged. DAC recognition, restoration and physical bit identity still need hardware qualification. See the [DoP engineering contract](../design/dop-output.md).

## Examples

```sh
aede play "$HOME/Music/album/01.flac"
aede play --list-devices
aede play "$HOME/Music/album/01.flac" --playback bit-perfect --output-device alsa:hw:CARD=0,DEV=0
aede play "Kind of Blue" --playback dsp
aede play "Kind of Blue" --normalize album
aede play collection:Road --bass 2 --treble -1
aede play "$HOME/Music/album/album.m3u" --normalize off
aede play "Kind of Blue" --seek 02:15.500
aede play collection:Road --shuffle random --repeat all
aede play collection:Journey --shuffle smart --seed 42
aede play "Kind of Blue" --lyrics
```

## Terminal controls

Keep the terminal focused; these keys control Aède directly, without Enter. Windows Terminal and the classic console use native key events; PowerShell ISE and other hosts without console input do not provide these controls. Letter commands are case-insensitive. Key releases and unrelated mouse/window events do not trigger transport actions.

| Key | Action |
| --- | --- |
| Space | Pause/resume. |
| `n` or Right | Next occurrence, including when repeat-one is enabled. |
| `p` or Left | Previous occurrence, or restart the current track after three seconds. |
| `[` / `]` | Move ten seconds backward/forward in the current track. |
| `r` | Cycle repeat: off → one → all → off. |
| `z` | Cycle shuffle: off → random → smart → off. Without a catalog, smart is skipped with an explanation. |
| `q`, `s` or Ctrl-C | Stop, save listening history and return to the shell. |

During interactive playback, terminal input has no echo. Aède restores the original input mode after a normal stop or an error. Ctrl-C follows the same orderly stop/history path as `q`; it also clears any incomplete terminal escape sequence before requesting Stop. On Windows it is read as a console key rather than an immediate process termination. If playback input cannot be read or the input mode cannot be restored, the command reports the error.

Windows accepts AltGr brackets on French keyboards. Classic-console mouse selection is disabled during playback to prevent it from freezing console I/O and starving audio; the original setting is restored afterward.

On Windows, Pause requires native output. With ffplay, pressing Pause reports that it is unavailable and playback continues.

Repeat and shuffle can be changed while paused. Changing shuffle retains the current occurrence and the already-played prefix; it reorders only the remaining occurrences. Turning shuffle off restores their original relative order. A mode change does not cut the current audio. Previous follows the actual playing order, including the preceding repeat-all cycle while it is retained.

After a track change or seek while ffplay is paused, Resume lets playback start with the replacement process. On native output, Next, Previous and seek continue to target the last heard track until the output consumes the first frame of the next one.

While paused, Aède checks both native output and ffplay between keyboard waits. An observed ffplay exit with PCM input still open is reported as an output failure, including when Aède is about to drain the track.

## Moving within a track

`--seek` applies to the first occurrence actually played, including the first shuffled one. Later tracks and repeats start at zero. Backward movement clamps to zero; movement past EOF ends the current occurrence and follows the active repeat mode. Pause is retained across a move.

The decoder reopens the source and progressively discards the prefix, with bounded working memory. It does not send skipped audio through the DSP, output or listening history. This is sample-based positioning, rounded down to a source frame; the displayed position uses milliseconds. It is not an indexed instant seek: work grows with the target position and slow file/decoder reads can delay a control between cancellation checks. Moving resets queued audio and DSP state.

Multiple moves during one visit create one incomplete listening record, excluding pauses and skipped prefixes. Submillisecond segments accumulate before the final millisecond rounding. A partial-track visit never publishes a full-track loudness measurement. Ordinary and strict native history count the frames consumed by the output for each track. Source EOF and output consumption are both required for native completion. With ffplay, interrupted listening duration is estimated from submitted frames and active time. The estimate stops when it reaches the last submitted frame and resumes when another complete frame arrives. The remote native transport separately counts client-acknowledged frames. These are software counters and estimates. Physical DAC playback requires a separate measurement.

If the output refuses to resume, ordinary local history retains the pause boundary. The paused interval never becomes listening time.

Aède checks the output while waiting to submit more PCM, prepare more occurrences or finish draining the device. If native consumption stalls for five seconds of active playback, Aède reports an output error and keeps the history supported by consumed frames.

Once decoding confirms the source duration, it bounds the displayed position and the position used as the starting point for a seek, including when the final resampled frame rounds up.

If playback and history recording both fail, the CLI reports both errors.

## Repetition

`off` plays every occurrence once and stops. `one` restarts the current occurrence at natural EOF. `all` starts another complete cycle after the final occurrence. Next bypasses repeat-one; Next after the last occurrence stops with repeat off or one, and starts the next cycle with repeat all. Stop always ends the session. For PCM playback, repeat-all skips empty tracks and stops with an error if the whole selection is empty. Repeat-one stops with an error on an empty track.

With shuffle and repeat-all, each cycle uses a new seed derived from the previous one. Previous can return to the retained preceding cycle; advancing again reuses the already planned forward cycle. No queue, mode or position is persisted when the command exits. The separate history worker queues at most 64 events; persistently slow storage back-pressures playback instead of growing memory indefinitely. This can delay audio and controls until storage advances, especially with extremely short repeated tracks.

## The two random modes

`random` is classic uniform shuffle: a seeded Fisher–Yates permutation gives each selection occurrence the same chance. It deliberately has no genre or artist restrictions. M3U duplicates remain distinct occurrences and are all played once per cycle.

`smart` prefers short steps between styles, then varies artists and albums within those nearby choices. For example, a selection containing suitable recordings can move through classical → Third Stream → jazz → soul/funk → hip-hop → rap. This illustrates musical meeting points rather than a historical timeline: music has multiple influences, and release year alone does not determine its style. [NEC describes Third Stream's classical/jazz meeting point](https://necmusic.edu/on-campus/library/archives-and-special-collections/archival-collections/gunther-schuller/), and [the Library of Congress describes several hip-hop influences](https://www.loc.gov/collections/songs-of-america/articles-and-essays/musical-styles/popular-songs-of-the-day/hip-hop-rap/).

The planner uses catalog genres and credits, not audio analysis, BPM, an AI service or network access. Track genres take precedence; a compilation's genre union does not make all its tracks stylistically alike. Scan first and retain useful track tags. Files absent from an existing catalog remain in the selection with unknown metadata. With no usable genres, smart falls back to uniform order and reports the lack of evidence.

These modes control `aede play`. Subsonic clients such as Submariner handle their own repeat, seek and shuffle controls; their ordinary shuffle button does not request Aède's smart order. Native PCM v1 additionally accepts finite ordered queues for continuous compatible joins. Its optional [interactive extension](../server/playback.md#interactive-queues-seeking-and-persistent-resume) adds seeking, future-tail edits and private checkpoint resume, with separate client commands; native repeat/shuffle remain client decisions. These CLI controls do not remotely control that transport.

Every occurrence is retained. If a bridge is missing, already played or exhausted, smart still plays the remaining styles and reports the planned breaks, then names a discontinuity when that transition starts. It also reports transitions it cannot assess because genre tags are missing. This is a bounded heuristic, so a reported break does not prove that no better global route exists. It never invents intermediate tracks or filters the selection to one genre.

## Expert — smart shuffle version 2

### Metadata and genre graph

Profiles retain up to eight canonical genre names, eight main/featured artists and four labels per occurrence, plus track identity, release identity and release year. Direct track genre links win over release genres; release fallback and release co-occurrence evidence exclude compilations. Normalization handles case, accents and punctuation, with conservative aliases such as R&B/rhythm and blues, hiphop/hip-hop and classique/classical. A complete-word compound can connect to its base genre; arbitrary substrings are not matches.

An undirected affinity backbone contains 69 genre nodes and 96 edges, with costs from 90 to 280. These links and costs are listening design choices, not scientifically measured similarities or ancestry claims. The graph adds frequent custom selected genres up to 512 total nodes; omitted or capped metadata is reported. Raw and normalized genre labels above 256 UTF-8 bytes are omitted and counted as limited metadata; a rejected direct tag does not acquire a release's genre union instead. Canonical labels are cached and shared, and bounded label profiles are prepared once per selected release.

Local co-occurrence evidence supplements this backbone: direct co-tags use base cost 140, release contexts 220 and artist contexts 240. Repeated identical genre sets within one release count once. Tracks with no release contribute their genre sets independently. Release/artist associations need at least two contexts and cannot create shortcuts between established styles whose prior distance exceeds 300. For a pair observed together `c` times, with frequencies `fA` and `fB`, the integer Dice score is `s = floor(1000 × 2c / (fA + fB))`; an edge costs `base + floor(180 × (1000 − s) / 1000)`. The shortest available edge wins.

Shortest-path distances use Dijkstra and cap at 1000; disconnected genres have distance 1000, and missing genres yield an unknown result. For multi-genre tracks, the distance is one quarter of three times the closest genre pair plus the mean of both directional nearest-genre distances. This allows a hybrid recording to act as a bridge without treating one shared tag as complete similarity.

### Candidate selection and weighting

Each step examines at most 96 candidates: up to six from each of the twelve nearest active genre pools, eight without genres and sixteen from the global pool, using seeded priorities. When the current track has no genres, the pool comes from the remaining selection. The nearest known candidate defines a local band of its distance plus 60, capped at the preferred maximum step of 300. If no preferred step is available, broader candidates remain eligible and the discontinuity is recorded.

The base integer weight is `(1100 − distance)²`, with unknown distance treated as 600 for weighting only. Shared labels add 10% and known artist collaborations add 12.5%. A gap below fifty years adds up to 10% when both release years are known. Older catalogues can encode an unknown year as zero. These adjustments cannot make a candidate outside the chosen genre band eligible.

Recent artists over five occurrences and albums over three receive soft, age-dependent penalties. A recently used track identity has its weight divided by sixteen, preserving intentional playlist duplicates while tending to space them. One-step lookahead also divides a candidate's weight by sixteen when the remaining genre pools have no preferred onward step. All weights stay positive: no artist, album or occurrence is excluded.

### Reproducibility and limits

Both modes use SplitMix64 and integer rejection sampling; Fisher–Yates builds the initial priorities. The same selection, catalog metadata, seed and algorithm version reproduce the order across platforms. A repeat-all cycle increments the seed modulo 2⁶⁴ by `0x9e3779b97f4a7c15`; smart considers the preceding final occurrence when choosing its next opening. Retagging, changing the selection, interactive interventions or a future algorithm version can change the result.

The graph is bounded and candidate work does not build an all-track pairwise distance matrix. The planner prepares metadata before audio and reuses it across cycles. Shortest paths can traverse genre nodes with no selected recordings; these nodes influence distance but never add tracks to the selection. Artist/album memory covers the current plan; a repeat boundary supplies only the previous cycle's final occurrence. The planner favors coherent neighborhoods rather than forcing a timed drift or finding an optimal route through every style. Custom or inconsistent tags, unavailable bridge recordings and bounded candidate/lookahead sampling limit what it can infer. It computes an order only; it does not alter files, tags or stored catalog metadata.

## Playback position

Terminal playback shows the current track, elapsed position and total duration, with a progress bar and percentage. The position freezes during pause and includes the initial or runtime seek offset before rounding the combined position to milliseconds. The last heard position stays visible until a complete output frame for the next track or repeat is available. The display is also available with `--lyrics` in a terminal.

Native output follows its consumed-frame counters, attributed to the current occurrence rather than the track being decoded ahead. With ffplay, `~` marks an estimate based on active playback time; buffering and output stalls can reduce its accuracy. Neither clock measures physical device latency. The total initially comes from file metadata. At EOF, Aède adds the source frames skipped during a seek to the frames decoded afterwards, then rounds down to whole milliseconds. An unavailable duration is shown as `--:--`, without a percentage. An inaccurate short total clamps the bar, not the observed elapsed position.

When the ffplay estimate reaches the end of the submitted audio, it resumes from that frame when more PCM arrives. The position, lyrics, spectrum and transport commands all use that estimate. At a track boundary, Next, Previous and relative seek still target the preceding occurrence until the first frame of the successor is estimated to have played.

## Terminal spectrum

Terminal playback shows a Retro spectrum with twelve broad, segmented bands, ordered from low to high frequencies. It groups the existing 24 analysis bands for display; it does not change the analysis or the audio. Each column fills from the bottom in the Phémios accent color. New FFT windows update the held peak markers, and elapsed output frames control their fall. A marker shares the first bar segment's minimum visible level.

The FFT runs outside the audio callback. Its snapshots wait for the same consumed-frame clock as the position display, so buffered samples do not animate ahead of native output. Compatible track joins retain partial analysis windows and held peaks; seeks, skips and output resets discard them. Native device/mixer latency remains unmeasured; ffplay uses the position display’s marked time estimate. At 48 kHz, a 2048-frame window spans about 43 ms, with at most another 256 frames (about 5 ms) of timestamp quantization and a terminal redraw every 50 ms. These software intervals are not a measured end-to-end latency guarantee. Pending visualization is bounded to 256 snapshots; exceptional excess drops old snapshots without delaying audio. Terminal resize checks run once per second. Drawing stays on the producer thread: a stalled terminal or slow SSH connection can still delay audio after the output buffer empties.

Band widths follow the terminal width. Narrow terminals combine bands rather than wrapping the display. `--no-color` or `NO_COLOR` keeps the same blocks and peak markers in monochrome. Redirected output has no animated spectrum; `--lyrics` replaces it with lyric cues.

Use the separate output-meter and guard reports to inspect overloads. The visualizer adds no equalization or other audio processing.

## Lyrics during playback

`--lyrics` prints the active LRC cue when it changes, in place of the spectrum. Equal timestamps show up to four lines containing words, in source order. A cue clears the active words when all its lines are blank. Plain lyrics produce a four-line preview once per occurrence. Unavailable or invalid lyrics give a diagnostic without stopping the music. Long lines are clipped to the terminal width. Cues scroll with playback.

A nonempty lyrics tag takes precedence over an adjacent `.lrc`. For a selected data-image or CUE track, lyrics come from that member’s complete catalogue tags; an absent member tag does not select the physical source’s lyrics or sidecar. Missing precise evidence in an older catalogue and individual SACD selections also forbid that physical-source fallback: the display reports unavailable lyrics and starts an empty visit instead of retaining the preceding words. Reads are bounded to 256 KiB of source text and 1 MiB after timestamp expansion. Existing catalog evidence must still match the audio; files played directly are read afresh. No request to LRCLIB or other service occurs. Use [fetch --lyrics](fetch.md) separately to retrieve missing words, or [track --lyrics](track.md) for a complete static listing. Redirected output refuses `play --lyrics`; playback without this option remains available.

For a catalogued whole file with neither usable tag lyrics nor a recorded sidecar path, playback checks adjacent LRC files with the same basename. The lowercase `.lrc` extension has priority, and variants such as `.LRC` are also recognized without rescanning.

With native output, cues follow the consumed-frame counters, including the current seek offset. They stay frozen during pause and reset when restarting, seeking or skipping. Compatible joins and natural repeats retain the output clock while starting a new lyric occurrence. This avoids showing the next track simply because its decoder has started preparing it. Lyric lookahead holds at most 64 occurrences; if very short tracks reach that bound before the resampler emits them, Aède flushes the processing group and waits for output consumption. The output stream stays open, but filter tails and rate-conversion rounding restart at that exceptional boundary. Device/host latency is not measured, so this does not promise alignment with the physical sound at the DAC. With ffplay, elapsed active playback supplies an explicitly announced estimate; buffering and output stalls can reduce its accuracy.

The [native lyrics API](../server/playback.md#lyrics-and-the-client-clock) gives Phémios or another authorized client a separate timed text resource. The client follows its own audio presentation position, pauses and seeks. Lyrics are not embedded in the PCM packets; this API does not enable the separate Subsonic lyrics methods.

## FLAC audio integrity during playback

For FLAC sources, Aède compares the decoded audio with the MD5 stored in STREAMINFO during the same progressive decode pass. The comparison uses original integer samples before float conversion, normalization, downmix, resampling or tone controls. It does not change the file or its sound, predecode the whole track, or run FlacCompagnon's full analysis again. A previous analysis result does not skip the check of the currently opened source.

Verification is conclusive only when the complete source reaches EOF. Stopping or skipping to another track before EOF leaves it pending. Seeking progressively decodes the discarded prefix, so reaching EOF after a seek can still verify the whole source; skipped audio remains absent from listening history and loudness capture. An all-zero stored MD5 means that no signature is available: playback is allowed without a verified verdict. A mismatch returns a decode diagnostic, stops the queue and prevents natural completion or saving a newly captured full-track loudness result. Earlier completed listens remain valid, and acknowledged/submitted listening to the failing track is incomplete. No integrity verdict is written to the catalog.

When playback uses FFmpeg for compatibility decoding, a reported decode error stops playback even after part of the track has already played.

This checks decoded-audio consistency, not mastering quality or authenticity. Original FLAC file transfers to Subsonic clients do not decode audio on the server. Shared WAV and optional MP3/AAC renditions use the complete validated decoder, as do local playback and native remote PCM. See [integrity](../integrity.md#flac-audio-md5-during-playback) for the exact scope and codec limits.

## Result and errors

The terminal names the album and numbered filename as playback advances, shows the Retro spectrum (or lyric cues with `--lyrics`), and reports active DSP stages, normalization/tone headroom and output-meter values. The meter observes guarded PCM submitted to local output before dither/device conversion, not sound measured at the loudspeaker. Read normalization source and guard intervention reports when interpreting level changes. Completion follows the selected repeat mode. A missing decoder/output device, unsupported channel layout, malformed playlist or file decode/output failure returns a diagnostic; completed listening records may already be saved. A device shortage/underrun is an output problem, distinct from a catalog tag issue. See the DSP guide for measurement limits.

## Related reading

[track](track.md), [analyze](analyze.md), [history](history.md).

Detailed existing guide: [design/playback.md](../design/playback.md).

## Local output and network devices

Ordinary playback prefers CPAL on macOS, Windows and glibc Linux when a compatible device can open. ffplay is the explicit/automatic fallback and the static-musl output path. `AEDE_AUDIO_BACKEND=native aede play /path/to/song.flac` requires native output and reports why it cannot open instead of falling back. Strict mode uses the dedicated macOS USB CoreAudio or direct Linux ALSA route described above. Native listening history follows the output's software consumption counter. Physical DAC playback requires a separate measurement.

When DSP retains source channels, the native CLI can use a compatible eight-channel PCM configuration to preserve the speakers or downmix to an available stereo PCM route. A device's non-PCM eight-channel configurations are ignored for this decision.

For SlimProto, UPnP AV or OpenHome equipment, use [device casting](../server/devices.md). These first profiles send original encoded files for device-side decoding; local CPAL output and server DSP are separate from that transport.

The macOS shared integer callback pauses consumption while emitting idle zeros outside programme coverage; it retains queued source frames and never applies a gain ramp. Its buffer follows `--buffer-ms`; an underrun ends preservation instead of resuming with replaced samples. See the [shared route boundary](../design/integer-pcm-route.md#native-integer-source-integration-2026-11-01).
