# Authenticated PCM playback v1

Controlled accounts also follow [parental admission and short PCM reservations](parental.md#controlled-listening); raw transports cannot replace the supervised stream.

`GET /api/me/v1/playback` upgrades to a WebSocket for one current catalogued track or an explicitly ordered, finite queue. Supply exactly one `Authorization: Bearer <session>` header, using WS on local HTTP or WSS on [HTTPS](remote.md). Only `user` and `admin` sessions may play, because playback writes private history; an `auditor` receives `403 forbidden`. Legacy administrative tokens cannot authenticate this route, even locally. No query parameters are accepted.

This is a native client contract. The client owns its audio device, clock and consumption counter. Aède does not open a server audio device, supply a player UI, accept arbitrary file paths or implement Subsonic here. Browser WebSocket clients cannot set this bearer header directly; a browser login/transport design remains separate work.

Native PCM playback and original-audio transfers share four audio slots. Artwork has four separate slots shared by native and Subsonic routes, so pending cover transfers do not cause `playback_busy`. Public/personal selections before Play, including M3U lists and folders, and DSP-profile preparation wait up to two seconds for one of the two reserved playback-preparation workers, independent of both catalogue navigation and waveform decoding. This bounds admission, not filesystem I/O; cancellation removes a queued request and shutdown takes priority. An already-started worker retains its permit until it finishes even if its client disconnects. Other personal operations retain their existing admission. On HTTPS, including the desktop loopback engine, these bounded playback handlers also retain their own admission instead of competing for the ordinary HTTP budget; the fifteen-second response deadline and all origin/account checks remain in force.

Native unprocessed playback can prepare its original device clock through `GET /api/v1/track?ref=...` with exactly one `X-Aede-Playback-Preparation: 1` header. This read joins the same two-second FIFO playback-preparation admission; ordinary detail reads retain their existing admission. The hint requires an exact track reference and preserves the JSON response. A name selector, another entity kind, another value or duplicate headers are refused. Older engines may ignore this scheduling hint without changing the metadata shape.

The authenticated selection before Play reads the catalogue and account snapshot under a shared lock, without first loading a second copy into the server. Album DSP profile preparation also uses a shared read lock. With an unloaded SQLite catalogue, ordinary starts and resumes resolve selected track sources and album identities through the index, retaining only the analyses for those files. A resident catalogue can reuse its loaded analyses. Complete-album preparation and supervised-account playback still resolve their full album membership and policies before admitting audio.

## Start and format

Send one text JSON object within ten seconds of the upgrade:

```json
{"type":"start","track":"track:…","normalize":"track","bass":0,"treble":0}
```

Copy `track` from a catalog response's stable reference. Unknown fields, duplicate fields (including nested objects in source-channel corrections), undocumented message types and binary control messages are refused. The interactive extension below additionally defines initial `resume` and runtime controls. Optional settings are:

| Field | Accepted values and default |
| --- | --- |
| `album_dsp` | `off` (default), `server`, or `client`; explicit owner-private album correction delivery. See below. |
| `normalize` | `off`, `track` or `album`; default `track`. |
| `sample_rate` | Integer 8000–384000 Hz. Omit it to use the first decoded rate, capped at 384000 Hz. The chosen rate stays fixed for the entire queue. |
| `bass`, `treble` | Finite numbers from −12 to +12 dB; omitted values are zero, with flat bypass. |

The server opens the regular file represented by the current catalog and checks its size and precise modification time around decoding and before history publication. Changed sources and older catalogs lacking precise timestamps require a fresh scan. Catalogued source paths must be absolute and contain no parent-directory traversal (`..`); malformed paths are refused rather than resolved against the server's working directory. It refuses source links and unknown multichannel layouts. Audio files and tags are never rewritten.

For a FLAC carrying a nonzero STREAMINFO MD5, reaching decoded EOF also checks the complete integer PCM against that digest, before floating-point conversion, normalization, downmix or other DSP. A mismatch ends playback with `decode_failed`, without a successful `eof` or `track_end` for the failed occurrence. Earlier PCM may already have reached the client: any accepted acknowledgements can still become an incomplete listen. Previously completed and fully acknowledged occurrences are preserved; later queued tracks are not started. A FLAC without a stored digest remains playable, but no MD5 verification is claimed. Closing before decoded EOF cannot establish the complete digest. This checks the encoded source's decoded content, not its identity or the client's physical output, and does not replace the source-identity checks.

The first successful server text message describes the transmitted format:

```json
{"type":"format","track":"track:…","encoding":"f32le","sample_rate":48000,"channels":2,"duration_ms":180000,"max_unacknowledged_frames":48000}
```

PCM format messages also include `source_precision: {"bit_depth": 24, "floating": false}` from the admitted source's catalogue properties. An unknown original width is `null`; `floating` identifies original `pcm_float`, `fl32` or `fl64`, not the float64 DSP working representation. The optional `lossless` boolean distinguishes unresolved lossless precision from an opaque lossy decoder. Integer television encodings refuse a known lossless source whose original precision is unresolved. These additive source facts do not certify the receiver's output. A client encoding integer-only lossless PCM must refuse an incompatible known source precision instead of assuming that every float64 transport originated as 24-bit integer audio. Original integer/DoP format contracts are unchanged.

`duration_ms` is the catalog duration or `null`; it is not an authoritative frame count. By default the delivered layout is mono/stereo; recognized multichannel sources use the shared stereo downmix with LFE omitted. The explicit native-clock `native_channels: true` mode preserves supported source layouts through eight channels and refuses unknown positions. The `format` message includes `channel_mask` for explicit center mono and for delivered multichannel layouts. This mode requires an interactive single-track request, omits `sample_rate`, and cannot combine with a finite server queue, a complete `profile`, original integer PCM or DoP. Runtime queue edits are refused. Explicit native-clock modes (`native_channels: true`, `client_dsp: true` and `album_dsp: "client"`) keep the decoded rate even above the ordinary PCM output ceiling of 384 kHz. The client must admit that clock on its output. Phémios drains its current continuous group before reopening at a layout boundary. See the [speaker-output contract](../design/room-correction.md#native-speaker-output-up-to-71). Processing uses the existing `PcmSession`: optional rate conversion, fixed normalization gain, tone/headroom and the final sample guard. The shared ready-gain policy reuses tags and existing track measurements; this transport does not measure new loudness. Album mode inspects the complete requested programme for available album tags or an exact ordered-programme cache, otherwise keeps the decoded level. For the original single-track request, the programme is that single path. Queue album preparation may inspect all requested files before the first format message. It does not substitute track loudness for an unavailable album measurement. Processing does not certify bit-perfect output or a physical true-peak ceiling. The client should display the selected settings instead of describing processed PCM as the original encoded file.

## Explicit native album preparation

The login response advertises `native_album_normalization: true`. A capable native client can add `prepare_album_normalization: true` to a singleton `client_dsp: true`, `normalize: "album"` PCM start. Finite `tracks`, saved profiles and original-bit transports refuse this option. The server resolves the complete catalogue release in its canonical track order, including members after the requested voice; an albumless track forms its own programme. A forbidden, missing or changed member refuses the complete preparation rather than measuring a subset. Sources admitted by the existing listening decoder share its mono/stereo rendering, including its canonical downmix for named multichannel layouts. Native SACD selections and DSD listening rates retain their exact decoder coordinates/policy. Encoded members of data images remain explicit refusals in this preparation option; admission uses the typed member selection, never the filename extension.

For APE/CUE albums, preparation verifies every member's CUE interval on disk before publishing PCM, including when reusing existing evidence. Retiming any interval in the album returns `source_changed`. Title edits with the same intervals remain admissible.

Preparation uses the reserved playback-preparation workers, outside catalogue/store locks and before any `format` or PCM. A current complete FlacCompagnon proof takes priority, then complete album tags or a current Aède programme cache; otherwise the shared source decoder and loudness meter measure the whole programme with the captured source-selection, ALAC and DSD policies. The fixed album gain applies to the current singleton voice and is reused for its later album members. Derived loudness cache method 7 expires earlier Aède values (including unavailable original-surround captures), while preserving attributed FC reports. The cache field `listening_stereo` separates listening programmes from original-source captures; lookups and replacement preserve both domains, including reusable silent/unavailable results. Track LUFS values are never averaged or substituted. Audio files/tags stay unchanged, and preparation creates no listening history.

For native multichannel output, listening-stereo LUFS and original-channel peak evidence are separate. The complete programme uses the maximum of current original-channel FC peaks only when every member and decoder policy admits that scope. Missing evidence, selected SACD/DSD or an assumed ALAC layout keeps the original peak unknown for the whole programme: the shared headroom rule uses its conservative full-scale assumption and may cap a requested boost at zero. A downmix peak never becomes a measured native peak. The optional `format.album_normalization` object exposes `reference: "listening_stereo"`, `peak_scope` (`listening_stereo`, `original_programme` or `unknown_original_programme`), `peak_measured`, `source` and `applied_gain_db`; `pcm_peak` remains absent when the original peak is unknown. These software checks do not establish physical multichannel true-peak qualification.

During actual source work, the opted-in stream may send `{"type":"preparing","stage":"album_normalization"}` before `format`, at most once per second; interactive messages also carry the current `epoch` and `revision`. The client remains connecting and should display “Preparing album loudness…” until `format`. Only these source-progress messages renew the ten-second source inactivity deadline; pings or waiting for a writer do not. Preparation has a five-minute overall limit. Stop at zero consumed frames is accepted during interactive preparation, and disconnect, revocation and shutdown cancel between source blocks. Cancellation also retires a pending complete-programme source selection and releases its queued catalogue snapshot without waiting for the selector to start. The actual preparation worker retains its permit until it exits; filesystem/decoder calls already in progress cannot be forcibly interrupted. Legacy starts without this option retain the reuse-only transport policy above.

The additive login capability `native_album_normalization_reuse: true` admits `measure_album_normalization: false` alongside `prepare_album_normalization: true`. This resolves the same complete programme and reuses current FC evidence, album tags and listening-programme cache entries without decoding samples, creating a meter or publishing a measurement. Missing or stale evidence retains the decoded level. Membership, authorization, decoder policy, freshness and source identity checks remain mandatory. An explicit `true` permits the existing complete-programme fallback calculation; omitting this new field preserves the earlier opted-in behavior. The field is a non-null boolean and is refused outside album preparation, including original-integer/DoP transports. A client that defaults to reuse-only must not request legacy measurement from a server lacking the reuse capability.

## Audio and acknowledgements

Each binary message contains complete interleaved IEEE 754 little-endian frames, at most 32 KiB. Servers advertise `pcm_f64_v1`; a start or resume with `pcm_encoding: "f64le"` receives `format.encoding: "f64le"`, with `channels × 8` bytes per frame. Ordinary source decode and DSP stay float64 through this transport. An omitted encoding retains the legacy `f32le` format (`channels × 4` bytes per frame), converted at the wire boundary for existing clients. Original integer and DoP encodings remain separate. Preserve message order and channel alignment. Binary message boundaries have no musical meaning.

Floating-point samples must remain finite in the negotiated encoding. A float64 value that becomes infinite when converted to legacy float32 ends the stream with `processing_failed` before publication of the affected block or a successful EOF. Finite headroom above 1 remains available under `client_dsp`; requesting `f64le` retains wider finite source values without silently clipping or changing the requested encoding.

The client sends cumulative text acknowledgements only after its output consumes those frames:

```json
{"type":"ack","frames":4096}
```

`frames` is a non-negative integer, never decreases and never exceeds the frames already received. Repeating an acknowledgement does not count a second listen or keep a stalled stream alive. Aède allows at most one second of sent but unacknowledged PCM, exposed by `max_unacknowledged_frames`; it pauses production as this window fills. A growing valid acknowledgement counts as authenticated client activity; server sends and ping/pong do not prolong session inactivity. Absolute session expiry and revocation still apply.

At decoded EOF, the server sends:

```json
{"type":"eof","frames":8640000}
```

The final `frames` includes the processed stream's converter tail. Consume and acknowledge all remaining frames, then wait for the saved-history confirmation:

```json
{"type":"recorded","ms_played":180000,"completed":true}
```

The server then closes the socket. A zero-length or sub-millisecond listen closes without a `recorded` message because it records no history. The `track` request preserves this single-track lifecycle. To join tracks without reconnecting, opt into the finite queue extension below. Seeking, future-tail editing and persistent resume require the separate optional interactive extension; repeat/shuffle commands remain unavailable.

## Finite queues and continuous joins

Send `tracks` instead of `track` to opt into the queue extension:

```json
{"type":"start","tracks":["track:…","track:…"],"normalize":"off","sample_rate":48000,"bass":0,"treble":0}
```

Exactly one of `track` and `tracks` is required. `tracks` contains between 1 and 64 current catalog references, in playback order, and the complete control message must still fit within 4 KiB. References are resolved before production; arbitrary paths and unavailable references are refused. Repeated references are intentional separate occurrences. Settings apply to the whole queue; this original finite mode does not reorder or persist it.

The first `format` additionally contains `index: 0` and `start_frame: 0`. Queue mode sends these boundary messages for each zero-based occurrence:

```json
{"type":"track","index":0,"track":"track:…","start_frame":0,"duration_ms":180000}
{"type":"track_end","index":0,"track":"track:…","end_frame":8640000}
```

Boundaries describe the cumulative processed output timeline, including delayed rate-converter frames. A `track` marker precedes that occurrence's first PCM; `track_end` follows its final PCM. Catalog duration remains informative only. Binary blocks stay aligned to complete frames, and acknowledgements never reset between tracks. A marker announces a position in the buffered timeline, not that the client's device has already reached it. Display the active track from actual consumption and these boundaries.

Compatible natural joins retain the same `PcmSession`, rate converter and tone filters, flushing the converter only at the end of the compatible group. No silence is inserted and no acknowledgement round trip is required at a compatible boundary. A source-format change flushes the old group and starts new processing; it is not promised to be sample-continuous. The chosen output rate remains fixed. If mono/stereo output changes, the server waits for acknowledgement of the previous format's final frames before sending a new `format` with its occurrence `index` and cumulative `start_frame`. Consume the old format before reconfiguring the output, and retain the global acknowledgement counter.

There is one final `eof` for the whole queue. After consuming and acknowledging it, wait for a `recorded` confirmation for each saved occurrence; queue confirmations additionally contain `index` and `track`. Occurrences below one millisecond have no listening record. Keep the client output open across compatible joins and provision a bounded buffer with enough scheduling margin. Continuous server PCM does not guarantee that a client device or an overloaded host is gapless.

## Interactive queues, seeking and persistent resume

The interactive extension is optional. Existing single-track and finite-queue requests keep their original messages and cumulative counters. To enable controls, add `interactive: true` to `start`; this mode uses queue semantics even with one `track`:

```json
{"type":"start","tracks":["track:…","track:…"],"interactive":true,"profile":"desktop","normalize":"off"}
```

`profile` is optional and enables a private persistent checkpoint. It contains 1–64 ASCII letters, digits, underscores or hyphens. Without it, the interactive queue remains transient. `profile` is accepted only with interactive mode. Only one active socket may own a given account/profile; another receives `state_conflict`, while distinct profiles remain independent. A profile belongs to the authenticated account; it is neither an account name nor a shared playlist. The same track reference may occur more than once, with a separate stable occurrence ID for each queue entry.

Interactive messages identify an output `epoch` and queue `revision`. Each connection begins at epoch 0; a new profile starts at revision 1, while reusing/resuming a profile advances its saved revision. The initial `queue` message supplies the authoritative queue, revision, current occurrence and source position:

```json
{"type":"queue","epoch":0,"revision":1,"items":[{"occurrence":1,"track":"track:…"},{"occurrence":2,"track":"track:…"}],"current_occurrence":1,"position_ms":0}
```

Keep these occurrence IDs rather than deriving them from the queue index or track reference. Interactive `format`, `track`, `track_end` and `eof` messages also carry `epoch`/`revision`; occurrence-specific messages additionally carry `occurrence`. `format` and `track` carry `position_ms` for the source offset of the new segment. Acknowledgements include the current epoch, and their frame counter is cumulative **within that epoch**:

```json
{"type":"ack","epoch":0,"frames":4096}
```

A command carries the frames actually consumed when it was issued. This makes consumption and the requested change one operation; never include buffered frames that will be discarded. Examples:

```json
{"type":"seek","epoch":0,"frames":4096,"position_ms":30000}
{"type":"edit_queue","epoch":0,"frames":4096,"revision":1,"items":[{"occurrence":2},{"track":"track:…"}]}
{"type":"stop","epoch":0,"frames":4096}
```

After `queue` or `reset_ack`, `stop` with `frames: 0` can cancel preparation while the client waits for `format` in the current epoch.

A seek chooses an absolute, non-negative millisecond position within the current consumed occurrence, at most 24 hours. A request beyond the actual decoded end is refused with `invalid_seek`; the exact end advances naturally to the next occurrence. For known-length native FLAC before EOF, the shared decoder locates the containing packet and decodes only its remainder before restarting processing at the exact source frame. Skipped packets are not certified: whole-source CRC/MD5 evidence stays partial after suffix EOF. Requests at/past EOF, Ogg and other codecs retain progressive pre-roll and its cancellation/deadline; a very long prefix may fail explicitly rather than monopolize a worker. This is not a byte-range playback route. Explicit full-file integrity checks retain complete decoding and MD5 comparison. A visit affected by seeking stays an incomplete listen even if decoding later reaches EOF. Listening duration counts acknowledged audio across its segments, without counting the skipped prefix.

At a PCM track boundary, an absolute seek targets the preceding occurrence until the client acknowledges the first programme frame of the successor. A seek abandoned before consuming fresh PCM keeps the saved resume cursor at the last confirmed playback position and preserves any listen already confirmed complete.

`edit_queue.items` replaces only the future tail: the consumed prefix and current occurrence are retained. Reuse an existing future `occurrence` to move it; omit it to remove it. A `track` creates a new occurrence from a current catalog reference. Existing occurrence IDs must be future entries and must not appear twice in the replacement tail. New track references may repeat intentionally. The complete resulting queue is limited to 64 occurrences. `revision` protects against editing an obsolete queue snapshot. To skip the current occurrence, seek to its end; removing it through a future-tail edit is refused.

Before saving a queue edit, the server verifies the sources for retained and newly added future occurrences. A retained occurrence still needs to match its saved source identity. You can remove a future occurrence whose source has changed or disappeared.

Newly added tracks must still match their catalogued files. A missing or changed file refuses the edit before it changes the queue or revision. Acknowledged audio can still be saved at its last consumed position.

A successful seek or edit discards prefetched old PCM, advances `epoch` and returns a reset boundary:

```json
{"type":"reset","epoch":1,"revision":2,"items":[{"occurrence":1,"track":"track:…"},{"occurrence":2,"track":"track:…"}],"current_occurrence":1,"position_ms":30000}
```

The client must stop using every old-epoch frame, clear unconsumed device/application buffers, reset its cumulative frame counter to zero and acknowledge the boundary:

```json
{"type":"reset_ack","epoch":1}
```

Only then does the server send the new format/track position and PCM. The returned source offset is part of the new playback clock: epoch frames start at zero, but the track may start midway. Old-epoch acknowledgements and commands are refused. Every successful seek or edit increments both the epoch and revision. Complete `reset_ack` within ten seconds; no new PCM is sent before it, and authentication/revocation/shutdown remain checked during the wait. Tail edits may therefore interrupt current playback while prefetched audio is replaced. Only unchanged, naturally advancing compatible joins retain continuous processing; a user control is not promised to be gapless. `stop` flushes acknowledged listening/checkpoint state and ends the socket.

If settling a supervised playback allowance fails, the server ends the socket with an error. The acknowledged frame count remains available to history and checkpoint validation.

### Explicit resume and checkpoint durability

Reconnect with a new valid account session, then send this as the initial message:

```json
{"type":"resume","profile":"desktop"}
```

Resume restores the saved queue, current occurrence, acknowledged source position and playback settings. It does not accept a new track or replacement settings. The server validates every saved source against the current catalog, file size and precise modification time; missing or changed sources require a fresh scan and a new start instead of silently playing a same-name file. An ordinary server restart invalidates bearer sessions, so login again before requesting resume. No playback starts automatically when the server restarts. A fully consumed queue is saved with `current_occurrence: null` and `position_ms: 0`; resuming it announces the saved queue, confirms its completed state and closes without restarting its first track.

An acknowledged checkpoint can resume beyond the 24-hour limit for manual `seek` commands. The decoder still validates the stored position against the source.

CUE checkpoints also retain the exact selected interval as `cue_frames: [start, end]` in source PCM frames, with an inclusive start and exclusive end. Resume and later epoch preparation require the same interval as well as the existing physical-file evidence. The server checks the sheet on disk before accepting a resume. Moving an `INDEX 01` boundary causes `source_changed` before the queue is announced or saved, both before and after a rescan. After a seek positions the decoder, the server rechecks the sheet before sending the new format or audio. Changing only a CUE title while keeping the programme interval remains admissible. Older CUE checkpoints without interval evidence remain readable but cannot authorize resume; the saved queue, cursor and history are preserved. After a rescan, an explicit new start establishes the updated programme interval. Ordinary files retain their existing source checks.

A resumed connection starts a new listen. Audio acknowledged on the previous socket is not counted again. An occurrence resumed after its beginning stays incomplete because its earlier prefix was heard in another connection; an occurrence saved at position zero can complete if this new connection acknowledges its entire audio. Following untouched occurrences can complete normally. A checkpoint is a cursor/settings record, not proof of listening and not an additional `Play` event. Cursor positions are rounded down to milliseconds; reopening after an edit or resume may replay less than one millisecond of source audio. After a seek, the saved cursor stays at the last acknowledged position until the client acknowledges PCM in the new epoch or the queue ends successfully. An accepted tail edit is still saved if playback stops before the seek is confirmed.

Growing acknowledgements schedule a checkpoint at most every five seconds. The bounded background writer keeps disk work away from PCM production; successful controls and normal EOF/disconnection request a final flush. A busy store lock may delay publication. A process crash can lose the latest five seconds plus any pending write delay, and can lose listening history held in memory; it never invents consumption to fill that gap. A saved checkpoint does not make every accepted acknowledgement durable. Checkpoints live in the private personal `user.json` store and are included in private backups; catalog reset preserves them. Account deletion makes their owner unavailable. Controls/final flushes wait at most ten seconds, while an individual busy store-lock acquisition retries for at most five seconds. Publication failure is explicit.

At normal termination, interactive listening confirmations use stable `occurrence` plus `track`, `ms_played` and `completed`. After those confirmations, wait for the saved-state result before claiming the final checkpoint was saved:

```json
{"type":"saved","profile":"desktop","revision":2,"completed":false}
```

`completed` means the remaining queue reached acknowledged EOF; the individual `recorded` confirmations describe whether each visit was complete. For a transient interactive queue, `profile` is `null`; no durable resume state is implied. Loss of this final confirmation leaves write status uncertain and must not cause duplicate history submissions.

The server retains at most 16 profiles per owner and 512 overall, with no automatic eviction of another profile. In portable personal JSON, `playback_states` may be omitted when there are no profiles. When present, it must be an array. A malformed table makes the document unreadable. Each interactive connection accepts at most 128 controls and keeps at most 256 listened visits. These limits bound memory, decoder restarts and persistence. The client must handle refusal explicitly instead of retrying controls indefinitely. Repeat and shuffle remain client decisions over a bounded queue; this extension adds no server repeat/shuffle command.

## Lyrics and the client clock

Retrieve local lyrics separately with `GET /api/v1/lyrics?track=<stable reference>` and the catalog's session authentication. The [lyrics API](../api.md#local-lyrics) supplies complete text, provenance category and optional millisecond timestamps. It does not inject lyrics into PCM, alter audio flow control or create listening history. No Subsonic/OpenSubsonic lyrics method is added by this native endpoint.

Fetch once per current track, then follow the position of audio actually consumed by the client output. Receipt of audio, a `track` marker or a lyric response does not mean the device has reached that position. For a finite PCM queue, map the cumulative consumed frame position to the appropriate occurrence using `start_frame`/`end_frame`, subtract that occurrence's start and convert with the transmitted sample rate. If the client resamples, map device consumption back to transmitted frames first. A repeated track starts its lyric position again; its next occurrence may reuse the same source data.

Group equal timestamps in source order and sort the groups chronologically. Select the latest group whose `at_ms` does not exceed the track position; display nothing before the first timed group. A timed empty group clears the preceding words, and the final group remains active through track end unless an empty cue clears it. LRC offset is already applied; do not apply it again. Pause freezes the clock. A client that can seek through another audio transport recalculates the current group after every move rather than replaying intervening lines. For interactive PCM, add the returned source offset to the new epoch’s consumed track position and recalculate after each reset; discarded old PCM never advances lyrics.

Mixed timed/untimed lyrics keep their complete source text: only timed lines drive highlighting, while plain text stays available for reading. `lyrics: null` means no nonempty local lyrics; an unavailable, stale or excessive source is an explicit error. For image members, presence hints depend exclusively on the member’s own nonempty cached lyric tags; adjacent LRC discovery belongs to ordinary sources. These optional client rules also appear in [Compatible Aède](compatible-aede.md#optional-synchronized-lyrics).

## Listening history

The single-track request records at most one `Play`; a queue records at most one per listened occurrence in that connection, using the existing personal-history rule and the authenticated owner. Interactive resets aggregate acknowledged frames before rounding the visit duration once, including segments shorter than a millisecond; a seek makes its visit incomplete. A resumed connection starts a separate visit instead of replaying the preceding connection’s history; a nonzero resumed source offset keeps that visit incomplete. `ms_played` is acknowledged output frames within that occurrence's boundaries divided by output sample rate, rounded down to milliseconds. Less than one millisecond records nothing. `completed` requires a valid decoded end for that occurrence and acknowledgement of all its assigned output. Sending bytes alone never records a complete listen. Closing during the second track can therefore preserve a completed first listen and an incomplete second listen, without counting later queued tracks.

The saved interactive `Play.position_ms` is the source cursor at the end of the latest acknowledged segment, including after a backward seek; it is separate from the cumulative `ms_played`. A seek without newly consumed audio does not replace that cursor. Submillisecond source coverage still contributes to Listen later, but sends no `recorded` confirmation and creates no listening event or counter.

For checkpoint positions and listening coverage, the server combines the seek's exact source frame with the acknowledged frames at the output rate before rounding. The `format` and `track` messages continue to express their initial offset in whole milliseconds.

Queue records are held in bounded memory and saved as a batch when playback ends or disconnects, outside decoding and network production. They are not durably saved at every boundary; a process crash before publication can lose those pending listens. Each source is revalidated separately under the shared store lock: an invalidated occurrence cannot be saved, while earlier valid occurrences can still be saved with a reported history failure. Revocation or loss of account permissions prevents late batch publication. A final confirmation lost in transit does not establish which writes failed.

A normal early close, timeout or processing failure can record acknowledged partial audio as one incomplete listen, provided the source and session still permit publication. Revocation or changed/unavailable source identity prevents a late write. Acknowledgements are client declarations, not proof that a human heard the sound. Do not also POST this same listen to the explicit history route: that route records independent events and cannot deduplicate a separately submitted client report. Losing the final confirmation does not prove the write failed; do not blindly replay a history submission.

With a SQLite catalogue, publication reads the current on-disk snapshot through indexed references while holding the data-directory writer lock. It decodes the acknowledged sources and the owner's evidence needed for Listen later and trophies, including complete pending editions and the relevant discography membership. The writer records relocation evidence for ordinary files and resolves any unambiguous old path that would conflict with a new listen, including after a user-only restore. Global reassociation remains catalogue maintenance. Legacy JSON libraries keep their existing reconciliation path. The authentication checks and history messages are the same on both stores.

## Bounds and errors

An HTTP 429 or 503 pre-upgrade capacity refusal carries the same machine code in the `Aede-Error-Code` header and the JSON body. This lets a WebSocket client recognize the refusal before the body arrives. Invalid credentials and permission refusals keep their existing responses.

Four playback slots bound active decoding and associated history work. Additional upgrades wait in FIFO order for up to two seconds, allowing a retiring socket to release its slot, then return `503 playback_busy` if capacity remains exhausted. Cancellation removes the waiter; shutdown wins over an available slot. Current on-disk account/session authorization is checked again after admission, so revocation during the wait cannot upgrade a stale login. Invalid sessions return `401 unauthorized`, and auditor access returns `403 forbidden`. Incoming control messages and individual WebSocket frames are limited to 4 KiB, including fragmented messages after reassembly; finite queues contain at most 64 occurrences. Outgoing PCM and profile documents retain their separate bounds and may exceed this input limit. The producer has four queued events and the client window is one second. Initial start/source preparation, missing client consumption progress and stalled source production have ten-second deadlines; socket sends have a five-second deadline. A paused client must resume within the consumption deadline or reconnect. History publication has a bounded response wait and retries a busy data lock for at most five seconds before failing.

Account/policy confirmation has a two-second wait limit and remains interruptible by server shutdown, including during start, format transitions, controls and reset acknowledgement. An unavailable confirmation refuses further audio. Pending blocking reads keep their worker admission until they finish; producer and private-store cleanup keep their independent lifetime limits.

After an error and its `Close` frame have been sent, the server waits at most one second for the peer close reply, interruptible immediately by server shutdown. Cleanup stops after 64 messages or when received payload exceeds 16 KiB; each message remains subject to the existing 4 KiB limit. These in-flight messages never add their ACKs to listening history or start more audio. The original consumed-frame snapshot stays sealed. Notification send failures, close deadlines and transport/input-limit failures produce fixed server diagnostics without tokens, file paths or client payloads. A broken or stalled peer still cannot be guaranteed delivery of the final error.

After upgrade, failures send `{"type":"error","code":"…","message":"…"}` when the socket remains writable, then close. Inspect `code`; human messages may change:

| Code | Meaning |
| --- | --- |
| `invalid_start`, `invalid_ack` | Invalid control message, setting, reference kind or consumption counter. |
| `invalid_control` | Interactive message, epoch, queue revision, occurrence or connection limit is invalid. |
| `invalid_seek` | Requested source position is beyond the decoded end or exceeds the 24-hour bound. |
| `state_failed` | Private checkpoint is absent, invalid, unavailable, over the profile limit or could not be saved/restored. |
| `state_conflict` | Another socket owns this account/profile, or a saved state changed concurrently. |
| `album_profile_busy` | Album DSP preparation could not obtain playback-preparation/store admission within its bounded wait; retry shortly. |
| `enrichment_playback_busy` | The album DSP store wait expired while an enrichment job was running on this engine; retry when the job finishes. |
| `album_profile_unavailable` | Album DSP corrections could not be read; retain private data and inspect server logs/permissions. |
| `track_not_found`, `catalog_unavailable` | Refresh the catalog/reference before retrying. |
| `source_changed`, `source_unavailable` | Restore or rescan the regular audio source. |
| `decode_failed` | Audio decoding failed during playback or while skipping the prefix for a seek. A FLAC decoded-content MD5 mismatch also uses this code. Already acknowledged audio can still be recorded as a partial listen. |
| `processing_failed`, `stream_failed` | DSP or worker failure; preserve partial-listen semantics. |
| `ack_timeout` | Client consumption made no progress in time. |
| `authentication_expired` | Session expired/revoked or account no longer permits playback. |
| `history_failed` | History could not be confirmed as saved. |
| `server_shutdown` | Server is stopping. |

Transport and closed-client failures cannot guarantee a JSON error or final confirmation. The shared [account](accounts.md) and [HTTPS](remote.md) restrictions apply to the handshake and the live stream. These automated PCM/transport checks do not establish physical gapless playback, client-device quality or target-NAS capacity.

## Complete-track waveforms

Authenticated `GET /api/v1/waveform?ref=track:...` returns `{reference,duration_ms,sample_rate,bucket_frames,peaks}`. The entire current source is decoded locally, without playback DSP or normalization; each peak is the maximum absolute channel sample in its bucket, clamped to 0–1. At most 2048 buckets are retained, with adaptive pair coalescing and a final partial bucket. Duration follows decoded source frames, not played time. The worker has a 60-second decode budget and a 24-hour source-frame bound; failure is explicit rather than substituting synthetic peaks.

When the selected source's duration is known, the server can stop a decode early if the first three seconds of work indicate that it would exceed the budget even at twice the measured speed. A subsequent request for the same verified source revision receives `409 waveform_unavailable` for up to one minute unless a valid envelope is already cached.

The derived cache is confined to the data directory's `waveforms/` folder. Its key includes the track, source path, size, precise modification time and filesystem revision evidence. The revision includes the device, inode and change time on Unix. On Windows, it includes creation time and the metadata change time returned by the source handle. If that change time is unavailable, the server decodes the waveform without reading or writing a cache entry. Other platforms use creation time where available. Reads are bounded and validate the current source before and after work, plus the captured account before publication. Cached duration, sample rate, bucket width and peak count must describe a possible nonempty source within the 24-hour frame bound, allowing millisecond rounding and a partial final bucket. Cache validation accepts the decoder’s entire positive source-clock range. A nonempty submillisecond source may therefore have `duration_ms: 0`. A malformed cache entry triggers a new decode and the original cache file is retained. If the cache directory is a symbolic link or the cache cannot be created or written, the API still serves the verified waveform and logs the storage error. Peak limiting is applied to the display data before conversion to float32, so finite float64 peaks above unity remain drawable at full height. `track_waveform` advertises the route. Waveform extraction may run alongside playback using the single decoder shared with spectrum previews, independently of catalogue navigation and playback preparation. The cache stores display data only.

For APE/CUE tracks, the decoder checks the interval when opening the track. The server verifies the interval against the current CUE sheet before responding, including after a cache hit or a decode failure. Changing only titles keeps the cache usable. The API asks for a rescan if the sheet is missing or the interval changed, even on the first request.

History errors retain the `history_failed` code and now distinguish source revalidation, busy storage, unreadable private data, write failure and timeout in their message. Timeout leaves confirmation uncertain; no client should invent a successful listen. Changed/unavailable source failures require a rescan. Consult the server log for the underlying storage error. These diagnostics do not relax consumed-frame acknowledgement or source-identity validation.

## Original DSD words for native DoP output

`/api/v1/status` advertises `dsd_original_playback` when this opt-in transport is available. This describes server transport support, not the presence of a DoP-compatible client DAC. Older engines omit the capability; native clients must refuse the requested original-bit mode rather than silently receive converted PCM.

Send `dsd_output: "dop"` with `normalize: "off"` in the existing authenticated `start` request. Omit `pcm_encoding`: that field negotiates PCM and is refused for DoP. Omit `sample_rate` and `profile`, and leave bass/treble zero. The default `dsd_output: "pcm"` preserves the preceding contract and JSON shapes. Original-bit mode refuses source normalization, tone processing, output-rate selection and persistent profile/resume. It admits only content-validated uncompressed DSF/DFF DSD64/128 mono/stereo. Header preflight checks every selected queue member before any audio publication; each socket/epoch retains one source clock. A mixed DSD64/128 queue is refused explicitly; a client can make separate track visits and re-admit its output when the clock changes.

```json
{"type":"start","track":"track:…","interactive":true,"normalize":"off","dsd_output":"dop"}
```

The format has `encoding: "dsd16le"`, original channel count, `sample_rate` equal to the carrier clock (176400 or 352800 Hz), and additional exact one-bit facts: `source_rate`, `source_samples` and `position_samples`. `duration_ms` and `position_ms` are the floor of those source-bit positions converted to milliseconds. These additional fields are absent on PCM formats. Each binary frame carries one little-endian `u16` payload per source channel, oldest original DSD bit at bit 15, with at most 32768 bytes per message. It carries no DoP marker byte and must never be interpreted as float PCM. The native client adds the alternating markers through its dedicated integer output backend; Aède never opens a server DAC.

The final word can contain up to fifteen declared silence bits. Exact `source_samples` distinguishes them from the original programme; history and cursor calculations exclude this padding. ACK/window/epoch counters count carrier frames, not source bits or bytes. Existing source-identity, owner/session/parental admission, cancellation, shutdown, close and history-publication checks apply. No compatibility decoder or PCM fallback runs after original-bit mode is requested. This transport does not establish physical bit identity at the client's DAC or promise gapless device changes.

For original DSD, only a successful final-ACK/EOF handshake can certify a completed listen. The client must withhold the final frame's ACK until native drain and device restoration succeed. Stop or a failed/closed socket preserves the actual acknowledged duration while marking every visit on that socket incomplete, even if its frame count reached an announced track boundary. Listen later retains the acknowledged source ranges and also requires a successful handshake to confirm the source end. PCM retains its existing per-occurrence completion rules.

An interactive DoP client can seek exactly with `{"type":"seek","epoch":0,"frames":0,"position_samples":1968}`. Exactly one of `position_samples` and the preceding `position_ms` field is required. Source-bit positions must be divisible by sixteen except for exact source EOF; PCM rejects the bit-position field. DoP millisecond seeks round down to the corresponding sixteen-bit source boundary. Queue/reset messages include the exact `position_samples` for DoP, and the following format confirms that same position. Reset acknowledgements and new epoch counters retain their existing meaning. A native client reopening a paused track must apply its exact bit cursor before admitting any original words to its device; a millisecond-only cursor cannot preserve every source bit.

DoP seek targets remain bound to the source format most recently announced to the client. Reporting its last consumed word during a seek does not by itself activate the next occurrence: the current track can still be rewound while native output drains. Once the next format is announced, a seek targets that new occurrence. The final consumed count is retained in history.

## Explicit client DSP headroom

An initial single-track PCM start may add `"client_dsp":true`. This requires the original decoded clock (no `sample_rate`), flat server tone, no finite queue, no DoP and no saved profile. Interactive seeking is allowed; runtime queue editing is refused for this finite source. Existing normalization remains available. This explicit contract bypasses the server sample clamp so the client can protect the actual post-mix signal; it does not activate any effects on the server.

Its format frame confirms `"client_dsp":true` and may include `"pcm_peak":1.1220185`, a finite nonnegative linear peak from current evidence, including the actual server normalization gain. In album mode a release needs complete programme evidence. The server omits the hint when that evidence is unavailable or when server filtering, conversion or channel mapping invalidates the available measurement. Legacy processing and guarded PCM remain unchanged when the request is absent/false. A client requiring this profile must refuse a missing/mismatched confirmation instead of silently processing already-clipped PCM.

Binary PCM may now exceed full scale, within the native client's finite numerical budget; it must pass through that client's final guard/protector before device conversion. It is not safe to send those floats directly to a device. See [shared effects](../design/playback-effects.md) for gain, processing order and qualification limits. Source-integrity, playback admission and consumed-frame history checks remain in force.

## Optional ALAC channel order

The `alac_layout_assumption` capability allows `assume_alac_layout: true` on a PCM start request. Omitted/false preserves strict layout admission. True assumes Apple 3–8-channel roles only when chan is absent; malformed or contradictory declarations remain errors. It is refused with DoP. Every resulting `format` explicitly echoes `assume_alac_layout: true`; a requesting client must refuse an unconfirmed assumption. The choice is captured for the session, saved/restored with named checkpoints and uses separate loudness identities. Legacy checkpoints default to strict; malformed non-boolean policies are errors. Source metadata and default analysis are unchanged.

### Native DSD listening clock

The `dsd_pcm_profiles` capability allows `dsd_pcm_rate: 88200`, `176400` or `352800` on PCM starts. Omission retains 88.2 kHz. The integer selects native DSD listening conversion before output/device adaptation, independently of `sample_rate`; ordinary PCM sources keep their own decoded clock. All three retain the existing 30-kHz listening low-pass. DoP refuses the field even at the default value; null, non-integers and other clocks are errors. Each PCM `format` confirms the captured `dsd_pcm_rate`. Clients requesting a higher profile must reject absent/mismatched confirmation. Session settings, named checkpoints and DSD-specific loudness identities retain it; old checkpoints/caches default to 88.2 kHz. Ordinary PCM keeps its existing loudness/cache identity and measured preventive peak even when a higher DSD preference is captured. Named PCM checkpoints retain the selected positive output clock up to 384 kHz, including source-clock defaults below 8 kHz; explicit start rates remain 8–384 kHz. No file or source metadata is changed.

## Album PDF booklets

The `album_booklets` capability announces `GET /api/v1/booklets?ref=release:…`: adjacent Digital Booklet PDFs with opaque IDs, names and sizes. Add `id` to read one original PDF. Ordinary catalog authentication and parental projection apply; responses never expose filesystem paths. Native Phémios opens an authenticated cache copy through the OS default PDF viewer after an explicit click. See [the complete contract](../design/album-booklets.md).

The `album_videos_v1` capability exposes `GET /api/v1/album-videos?ref=release:…` for adjacent MP4/M4V video files. Results report opaque IDs, filenames, byte counts and nullable movie durations in milliseconds. Pass an item ID and a 512 KiB-aligned `offset` to read a bounded chunk. `next_offset` is null at EOF. The read validates the file identity and current account visibility. Videos up to 128 MiB can be read without supplying a filesystem path or adding an audio track to the catalogue.

The additive `album_video_ranges_v1` capability accepts the same release and video ID with `encoding=binary` and one unconditional HTTP `Range` header. The response carries up to 2 MiB of the original MP4 bytes with status 206 and its exact `Content-Range`. The next range can start at any offset. Unsatisfiable ranges return 416. The engine rechecks the session, catalogue and file before publishing each response.

When the listing includes `chunk_encoding: "hex"`, clients can request `encoding=hex` with an item ID and a 2 MiB-aligned offset. The response's `hex` string contains the original bytes encoded as pairs of lowercase hexadecimal digits. This reduces request count and JSON overhead. The legacy byte-array response stays available to older clients.

### Optional renderer and integrity fields

Interactive single-track PCM starts accept `pcm_window_ms` (1000–5000, default 1000). A named checkpoint retains this window for resume. Earlier checkpoints without the field use 1000 ms. A non-default window cannot be carried into a new or longer queue by editing the tail. A DSP client may also request `target_lufs` (−30 to −9, default −18). Queue/DoP/noninteractive requests, nulls and out-of-range values are refused. A custom target additionally requires `client_dsp`. The shared SDK adjusts a resolved source gain to the requested reference before applying peak headroom. An unavailable gain remains unity; it is not treated as an implicit loudness measurement.

`format.normalization_reference_lufs` confirms the configured source reference, not an achieved loudness measurement; missing source evidence may still leave the level unchanged. The source owns this decision. `format.max_unacknowledged_frames` confirms the bounded window; ACK semantics remain consumed source frames. Single-stream PCM advertises `pcm_integrity: "sha256"`. EOF provides `pcm_sha256` of precisely its transmitted PCM bytes in the negotiated encoding and optional scoped `source_integrity`; queue track-end frames can provide per-source evidence. No SHA is advertised for queue streams or DoP. Client comparisons must match epoch and complete frame coverage before verification. These fields establish neither original integer bit identity after conversion nor DAC output integrity.

## Explicit original-integer PCM extension

Servers advertise `integer_pcm_transport_v1`. Request a single track with `pcm_encoding: "s32le_v1"` and `normalize: "off"`; use the shared SDK request builder/receiver rather than writing another wire implementation. Source admission is native FLAC/PCM RIFF WAV, 16/24/32 bits and mono/stereo, at its original rate. Processing, conversion, saved profiles and queue edits are refused; an older engine rejects the new field, with no float fallback. Existing f32 and DoP defaults remain independent.

`format.integer_pcm` declares typed source geometry, fresh stream identity, epoch and first source frame; `pcm_integrity` is `integer_sha256_v1`. Binary messages have a 48-byte validated header and right-justified interleaved i32le samples. EOF supplies `integer_pcm` context/range-bound SHA-256 evidence. SDK validation must complete before showing received-PCM verification; ACKs still represent actual consumption. Interactive seek/reset uses a new epoch/descriptor and cannot certify the discarded prefix. See the [shared integer route](../design/integer-pcm-route.md#3-add-an-explicit-integer-transport-extension) for the complete scope and remaining native-output qualification.

Each interactive integer `format` includes the queue’s stable `occurrence`, with `index: 0` and `start_frame: 0` in that epoch. The exact source offset remains in `integer_pcm.first_source_frame`. After discarding the seek prefix, the server rechecks the catalogued file identity before sending the new format or audio.


## Album correction delivery

With `album_dsp_profiles`, `album_dsp: "server"` applies the authenticated owner's release correction on the continuous producer session. `"client"` requests an opaque `album_dsp` document string on the format frame for the native shared renderer to apply. Client delivery requires an interactive single-track, native-clock request (no `tracks`, `sample_rate` or saved `profile`); queue edits are refused. It is independent of global `client_dsp` intent. Only an active binding upgrades the stream to `client_dsp: true`; no binding preserves the prior wire/gain contract. When delivered, the correction document is bounded to 8192 UTF-8 bytes (the JSON-escaped format message needs a larger receiver budget). The server leaves album gain/EQ unapplied in client mode; it never applies them twice.

Preparation waits up to two seconds for reserved playback-preparation admission and up to two seconds for a short personal-store writer, using the same bounded lock primitive as playback history. Current credentials and shutdown are rechecked after the lock wait. Exhausted admission returns `album_profile_busy`. A store timeout with a running enrichment job returns `enrichment_playback_busy`; the job's presence alone does not refuse playback. Unreadable/corrupt storage returns `album_profile_unavailable` without modifying that storage. These failures remain distinct from private-checkpoint errors. Waiting for the admitted profile worker remains interruptible by server shutdown, which takes priority over an already-prepared result. Cancellation can prevent queued work from starting; a reader already running retains its permit and store-lock lifetime until it finishes.

The server checks compatibility before announcing the format or sending PCM for a track. Independent left/right EQ requires a stereo decoded source, including for client delivery. A rejected correction leaves a valid preceding track's remaining conversion output available. Clients must validate the document, source layout and `client_dsp` confirmation before playback. Album EQ does not replace the output/headphone profile. Server-rendered named checkpoints retain the album-correction opt-in and re-resolve the current owner's bindings on resume. Corrections are frozen per prepared epoch; editing an annotation does not retroactively change submitted PCM. Integer PCM and DoP refuse a non-off album request. Omitted/`off` intent retains legacy behavior and never reads personal DSP data. See [composition and persistence](../design/annotations.md#personal-album-dsp-corrections).
