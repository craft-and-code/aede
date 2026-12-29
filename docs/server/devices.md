# Network audio devices

M4 begins with explicit, finite playback from the Terminal: SlimProto first, followed by UPnP AVTransport, OpenHome Playlist and an experimental Google Cast sender. These are initial control profiles, not a complete Lyrion server, a DLNA-certified MediaServer, or a promise that every renderer works. Real-device acceptance is pending.

## What runs where

`aede play` decodes locally and uses the shared DSP for ordinary PCM. `aede cast` sends original files directly by default; `--dsp-profile FILE` explicitly renders them through the same float64 session into private WAVs using the portable tone/EQ/FIR/protection/render settings. The original sample rate is retained unless the profile explicitly requests another one. The receiver must advertise/support the derived WAV format, clock and precision. `--original` preserves the separate unchanged-file transport, without server DSP. Neither route establishes what processing the receiving device applies. Strict integer PCM, DoP and HQPlayer remain independent paths.

Explicit original-file transfer does not run the decoded FLAC MD5 check: that path does not decode the source. DSP rendition uses the existing complete decoder and its FLAC integrity checks before publication. Decoder integrity checks depend on the receiving player; an explicit library integrity check remains a separate operation.

The command reuses local playback selection: a file, folder, M3U/M3U8, collection or catalogued artist/album/track. The first device profile accepts 1–64 occurrences, preserving order and playlist duplicates. It has no repeat/shuffle/seek options or terminal live queue editing. Keep the process running until playback finishes. Ctrl-C requests device Stop and closes the media listener. Disconnected devices cannot confirm Stop; neither a network transfer nor an unauthenticated device status writes a listening event.

This temporary controller is separate from `aede serve`; it neither requires a running API nor exposes catalog, accounts or administration. The initial authenticated graphical API profiles below reuse these same controllers; a persistent shared device registry and richer device administration remain later work.

The standalone [`aede-devices`](../../crates/aede-devices/README.md) crate implements these protocols and their selected-original HTTP transport. The CLI calls it directly; Subsonic/OpenSubsonic and account authorization stay in `aede-server`. Both transports reuse one original-media MIME/range policy. The existing `aede_server::devices` Rust path remains a reexport of the new crate, without a second implementation.

## SlimProto

On the server, explicitly choose its interface and the expected player's address:

```sh
aede cast /path/to/album --protocol slimproto --bind 192.168.1.10 --device 192.168.1.20
```

On a computer running Squeezelite, connect it to that server:

```sh
squeezelite -s 192.168.1.10:3483
```

For a local software trial, both addresses may be `127.0.0.1`. Start Aède first: it waits up to one minute for the selected player. `--port N` changes the SlimProto TCP port. Allow that port and the temporary media TCP port printed at startup through the LAN firewall. No UDP SlimProto discovery, Lyrion HTTP/JSON control API or remote screen emulation is supplied.

The handshake checks native codec declarations. The first profile accepts original FLAC, MP3 and integer-PCM WAV, with mono/stereo and explicit supported parameters. Float WAV and unknown/unsupported formats are refused. A declared `MaxSampleRate` constrains the selection; if absent, the controller conservatively refuses rates above 48 kHz. Native FLAC precision must be known and at most 24 bits in this initial profile. High-rate WAV also needs a representable SlimProto rate code. All occurrences are preflighted before the first start.

Downloaded EOF and decoder EOF are not treated as completed output. Queue advancement waits for the player's start, decoder completion and drained output report. This deliberately does not claim gapless SlimProto playback. Heartbeats and bounded protocol progress detect a lost player. A failed or timed-out write closes the TCP write direction before cleanup, so Stop cannot be appended to an incomplete frame; receiver errors with intact framing retain best-effort Stop. Device pause/buttons and synchronized multiroom are not part of this first controller.

## UPnP AV and OpenHome

Discover advertised renderers on one chosen interface:

```sh
aede devices --bind 192.168.1.10
```

Use the HTTP description URL shown in the **Endpoint** column, rather than an invented control endpoint:

```sh
aede cast /path/to/album --protocol upnp --bind 192.168.1.10 --device http://192.168.1.20:49152/device.xml
aede cast /path/to/album --protocol openhome --bind 192.168.1.10 --device http://192.168.1.20:49152/device.xml
```

UPnP uses ConnectionManager/GetProtocolInfo and AVTransport/SetAVTransportURI/Play with DIDL-Lite metadata. A currently active renderer must first be stopped. The finite queue advances only after confirmed playing and then stopped; it does not use `SetNextAVTransportURI` and cannot promise gapless. Errors are explicit.

Discovery and playback require ConnectionManager and AVTransport on the same renderer, including within an embedded-device description. Aède skips an unpaired AVTransport when the description contains a complete renderer. Aède checks GetPositionInfo/TrackURI before advancing: a foreign URI, or a cleared URI after confirmed playing, ends the controller without sending Stop to audio it no longer owns. A renderer that clears its URI at EOF will therefore need a separately validated compatibility profile before queue advancement can work; this conservative refusal avoids taking over another controller's playback.

OpenHome checks Playlist/ProtocolInfo, TracksMax, repeat/shuffle state and existing entries before inserting the ordered queue. UPnP and OpenHome validate the metadata and the encoded request size for every track before changing playback or replacing a playlist. An existing queue is refused unless **`--replace`** explicitly authorizes replacement. Repeat or shuffle already active on the device is refused rather than silently changed. Aède selects the first verified track by its stable `SeekId`, so a concurrent insertion cannot redirect index zero to another controller’s track. The device holds its queue, while Aède stays alive to serve originals and detect playlist edits. A replaced/externally edited queue ends the controller rather than attributing another selection to it. A failed partial insert can leave already inserted entries on the device; Stop is requested and Aède reports failure, without restoring an earlier playlist. UPnP/OpenHome do not change device volume. SlimProto also preserves gain by default; `--device-volume 0..100` explicitly requests a linear digital gain percentage (0 mutes, 100 is unity). A fresh Squeezelite process can start muted; add, for example, `--device-volume 20` to the Aède command and adjust deliberately. This is not a logarithmic loudness or acoustic-volume guarantee.

Devices must advertise a compatible `http-get` MIME entry. This is a format declaration, not a guarantee about channel count, bit depth, decoder limits or firmware behavior. Software mocks verify protocol shapes and boundaries; validate the intended formats on the actual renderer. Discovery is explicit and bounded, uses SSDP M-SEARCH, and never adds background network activity to ordinary catalog commands.

Completed OpenHome entries remain on the device, but their temporary capability URLs expire when Aède exits. Replaying those entries requires a new casting session; they are not a persistent playable device library.

## Google Cast

This initial sender connects from Aède to a selected receiver's Cast V2 TLS endpoint and supplies original-file URLs to Google's Default Media Receiver (`CC1AD845`). It reuses the existing JSON/Tokio/Rustls stack; no new third-party package or unsafe code is introduced. It is an experimental interoperability profile, not Google's official Sender SDK or a certified integration. A real Chromecast/Nest/third-party receiver trial is still required.

Discover endpoints with a separate explicit DNS-SD pass:

```sh
aede devices --bind 192.168.1.10 --protocol googlecast
```

Discovery queries `_googlecast._tcp.local`, requests unicast mDNS responses and accepts complete PTR/SRV/TXT/A associations whose address matches the responding LAN peer. Unrelated services in an aggregated packet do not inherit Cast TXT or SRV validation; the selected association still needs its own responding-peer address. It runs for at most three seconds, processes at most 256 packets/32 endpoints and does not connect to advertised hostnames. Segmented announcements, IPv6, Cast groups, discovery across routed networks and receiver authentication are outside this first discovery profile. If a receiver is absent from the list, its known literal IPv4 endpoint may still be selected explicitly; the operating system's multicast route/firewall must reach the chosen LAN.

Cast certificates are not ordinary public HTTPS certificates. Inspect the chosen endpoint without casting or completing a trusted TLS session:

```sh
aede devices --bind 192.168.1.10 --protocol googlecast --device 192.168.1.20
```

This prints the observed leaf-certificate SHA-256 only. On first use, independently identify the receiver on a trusted LAN, then explicitly supply those **64 hexadecimal digits**, without colons:

```sh
aede cast /path/to/album --protocol googlecast --bind 192.168.1.10 --device 192.168.1.20 --device-certificate SHA256_FROM_THE_VERIFIED_RECEIVER
```

`SHA256_FROM_THE_VERIFIED_RECEIVER` is a placeholder, not a valid pin. The default control port is 8009; an explicit `IP:PORT` endpoint is supported. `--port` and `--device-volume` remain SlimProto-only. Cast preserves the receiver's volume. A changed certificate refuses casting; re-identify the receiver before changing its pin, including after a reset or certificate rotation. Discovery/inspection do not persist trust. Exact leaf pinning and verified TLS handshake signatures authenticate possession of that pinned key; they do not verify Google's manufacturer/device-authentication chain, certificate dates or Web-PKI hostname rules. There is no accept-any-certificate or insecure casting mode. The temporary media stream remains HTTP on the trusted LAN.

An existing application session is refused unless **`--replace`** explicitly authorizes replacement, except for a single Default Media Receiver whose bounded media-status query confirms no sessions or an idle player without queued/loading items. That inactive transport is reused without LAUNCH or Stop, so a failed or completed load does not prevent a retry. Active, paused, buffering, ambiguous and malformed media states, another receiver application or multiple applications still require explicit replacement. The finite selection keeps order and repeated occurrences. LOAD/GET_STATUS and heartbeat messages are bounded. The receiver has 30 seconds from LOAD to acknowledge playback. Repeated buffering updates do not extend that deadline. The next original starts only after `IDLE`/`FINISHED` for the current media session. Cancellation, interruptions, unknown states and load errors are not successful completion. A changed application, session or supplied media identity ends the controller; it does not Stop a foreign session. LOAD ownership requires an observed matching content identity; a broadcast request ID alone is insufficient. Media identities from other broadcasts update that evidence even when their request ID differs. Omitted media can reuse a previously observed identity for repeated URLs, while delayed unicast replies to older requests cannot replace it. Unknown initial media waits within the existing deadline without publishing readiness or adopting a foreign session. Ctrl-C requests Stop for the owned media session and reports missing/failed Stop confirmation. A cancelled or disconnected load without an assigned session may already have started on the receiver; Aède closes its media listener and reports that Stop could not be confirmed. Local file/network operations cannot guarantee that a device has discarded bytes it already buffered.

The conservative original-audio profile accepts FLAC, MP3, Ogg Vorbis/Opus, AAC in MP4 or ADTS, and integer PCM WAV, with known mono/stereo channels and sample rate. Lossless formats require known precision of at most 24 bits and rate at most 96 kHz; lossy formats are limited to 48 kHz. ALAC, AIFF, floating/32-bit WAV, unsupported containers and missing parameters are refused rather than transcoded. This is a profile preflight, not per-receiver codec negotiation: actual model/firmware decoding still needs validation, and LOAD failure stops the queue. No DSP, normalization, quality reduction or listening-history event is performed. Sequential LOAD does not establish gapless or synchronized multiroom. Pause/seek on the receiver may be observed, but CLI live controls, reconnection and a persistent Cast queue remain future work.

The capability/peer-restricted media listener provides GET/HEAD byte ranges and bounded OPTIONS/CORS responses for the receiver's web player. No account credentials, filesystem paths or catalog access are sent to Google or the receiver; only selected media URLs and track titles are supplied. Default Media Receiver availability may involve Google's services; no fully offline operation is promised for this protocol.

References: [Cast receiver architecture](https://developers.google.com/cast/docs/web_receiver), [media messages](https://developers.google.com/cast/docs/media/messages), [supported media](https://developers.google.com/cast/docs/media), [Chromium CastMessage schema](https://github.com/thibauts/node-castv2/blob/master/lib/cast_channel.proto). Google Cast is a trademark of Google LLC.

## Caller-owned live presentations

Native clients may use `aede-devices::cast_hls_controlled` to send an already encoded, caller-owned H.264/AAC fragmented-MP4 live HLS presentation to the pinned Cast receiver. Its LOAD explicitly identifies both HLS segment formats as `fmp4`, uses an unknown live duration (`-1`) and omits `currentTime` so loading begins at the live edge rather than the removed start of a rolling window. The URL is limited to HTTP on the explicitly selected local IPv4 address with a nonzero port and an HLS playlist path; foreign hosts, userinfo, queries and cancelled owners are refused before connection. This path reuses Cast TLS, heartbeat, takeover checks and owned media Stop. A supplied atomic flag becomes true only after the owned receiver acknowledges `PLAYING`. The documented initial `IDLE` with extended `LOADING` state remains pending, even if an idle reason from the previous media is still present; it is never classified as an inactive receiver available for reuse. During loading, the extended media and session ID take precedence when supplied, so the pending media is checked and owned together rather than confused with the previous media. Live startup has an absolute 30-second acknowledgement deadline: repeated `BUFFERING` or `LOADING` statuses do not extend it. On failure after LOAD, the diagnostic reports the elapsed time, the number of owned media statuses processed and the last player state. The structured report also counts transitions back to buffering after the first playback acknowledgement, including for sessions that stop successfully. It preserves the receiver’s rejection type, recognized reason, numeric SDK/player codes and severity when supplied, followed by any separate Stop error. Receiver text, custom data, media URLs and device identities are excluded. Embedders can obtain the same sanitized receiver fields directly with `cast_hls_controlled_with_report` and serialize or validate the resulting `CastLiveReport` when exporting local logs. See Google’s [Cast error fields](https://developers.google.com/cast/docs/reference/web_receiver/cast.framework.messages.ErrorData). The caller owns capture permission, encoded resource admission, listener lifetime and cancellation. It does not open catalogue files, apply server DSP, alter original-file casting, create history or add an HTTP API route. Native capture, AirPlay and physical television acceptance belong to the embedding client. See Google’s [HLS segment formats](https://developers.google.com/android/reference/com/google/android/gms/cast/HlsVideoSegmentFormat), [live stream contract](https://developers.google.com/cast/docs/web_receiver/live), [live-edge LOAD semantics](https://developers.google.com/cast/docs/reference/web_receiver/cast.framework.messages.LoadRequestData) and [extended loading state](https://developers.google.com/cast/docs/reference/web_receiver/cast.framework.messages.MediaStatus#extendedStatus).

## LAN and file boundaries

Both `--bind` and the device must use specific private, link-local or loopback IPv4 addresses. Wildcard listeners, public addresses, DNS names and IPv6 are outside this first profile. Device description/control URLs are HTTP, without credentials or fragments. Discovered descriptions must match the SSDP response peer; control URLs and URLBase must keep the same host and port. Redirects, path traversal, DTDs/custom XML entities and oversized descriptions/messages are refused.

Many legacy players cannot use Aède's authenticated HTTPS contract. Their temporary HTTP media listener therefore uses a fresh random session capability, exact peer IP matching and a selection-only route; it provides no general file browser or API. Treat capability URLs as secrets. Plain HTTP and device control are for a trusted LAN, not Internet forwarding. IP matching is an admission restriction, not cryptographic device identity.

Each original is read-only. Source size, precise modification time, regular-file status, and Unix file identity are checked at preparation/opening and during transfer. Changed or link-replaced paths stop the transfer. At most four requests hold transfer slots; headers, timeouts and 32 KiB/two-chunk queues bound memory/work. Byte ranges and HEAD reuse the existing original-media range policy. The `bytes` unit is case-insensitive (`Bytes` and `BYTES` select the same bytes); range bounds, HEAD and If-Range policies remain unchanged. Filesystem/driver operations can still stall; controller shutdown has a bounded runtime wait, rather than promising to interrupt the operating system. Files and tags are never rewritten.

## Next acceptance and M4 work

Test real Squeezelite/Squeezebox, UPnP/OpenHome and Cast receivers, original FLAC/MP3/WAV, seeking performed by the renderer, pause/resume and disconnect/reconnect behavior. Capture device output under load before claiming gapless or synchronized multiroom. Then add continuous joins, richer transport/metadata controls, a device registry, authenticated API operations and an explicit history-evidence policy. Browsing Aède directly from another DLNA control point additionally needs MediaServer/ContentDirectory; controlling a renderer alone does not provide that server role.

The [roadmap](../design/roadmap.md) distinguishes these delivered profiles from optional later protocols. Primary wire references: [Squeezelite](https://github.com/ralph-irving/squeezelite), [UPnP AV specifications](https://openconnectivity.org/developer/specifications/upnp-resources/upnp/mediaserver4-and-mediarenderer3/) and [OpenHome Playlist service](https://github.com/openhome/ohNet/blob/master/OpenHome/Net/Service/Upnp/OpenHome/Playlist1.xml).

## Community trials

These initial adapters are experimental until device reports establish interoperability. Squeezelite can provide a software endpoint without buying a network streamer; use a deliberate `--device-volume` when its initial digital gain is muted. A software endpoint does not replace physical hardware/output testing.

For a useful report, include Aède's version/commit, OS, player model/firmware or Squeezelite version, chosen protocol, codec/container, sample rate, bit depth and channel count. Describe whether connection, first sound, track transition, renderer-side pause/seek, end-of-queue and Ctrl-C work. Attach the exact error and a sanitized command. Remove session-capability URLs, private names and library paths from screenshots/logs.

Start with one ordinary stereo FLAC, then an album, a duplicate-entry M3U, MP3 and supported integer WAV. Try disconnection during transfer and a changed device playlist. Report elapsed transition behavior; do not describe gapless as measured without an appropriate captured output. Share a synthetic/non-private fixture when reproduction needs a file. Keep a first-format/device failure visible rather than changing several settings at once.

## Phémios UPnP API profile

The additive `network_audio_upnp` capability exposes explicit finite UPnP AVTransport control to a named administrator session (including the managed-local administrator). Legacy administrative tokens, users and auditors are refused in this initial profile. AirPlay is not implemented by this profile.

- `POST /api/admin/v1/network-audio/discover` accepts `{ "bind": "192.168.1.10" }`. The IPv4 address belongs to the Aède host, not the remote control computer. One bounded discovery may run at a time; the response contains `items` with device `name` and validated description `endpoint`.
- `POST /api/admin/v1/network-audio/play` accepts that `bind`, a selected description URL as `device`, and 1–64 `tracks` containing exact catalogue track references. File paths cannot be supplied. `processing` defaults to `"original"` when no `dsp` profile is supplied. `processing:"dsp"` explicitly selects a neutral shared session or the supplied bounded portable `dsp` profile; a profile alone also selects DSP. `processing:"original"` selects untouched files and refuses a simultaneous DSP profile. `network_audio_dsp_f64_v1` advertises this contract. Source admission checks catalogue size and precise modification time, then retains that same file identity through controller preparation and transfer. A change after acceptance and before controller startup is refused rather than adopted as a new original. This is an identity guard, not a snapshot of file bytes. An already active network session is refused, regardless of owner. No takeover or replacement is implicit.
- `GET /api/admin/v1/network-audio` returns only the current exact login's `{id,status}` or `null`. The owning login can renew its five-second client lease before it expires. A late poll reports that the run is stopping. Another session cannot read or renew it.
- `POST /api/admin/v1/network-audio/stop` accepts `{id}` and only the owning login. `stopping` means a request, not confirmed silence. Worker completion distinguishes `completed`, `stopped`, `failed` and `stop_unconfirmed`. If the worker fails, the status and stop replies also include an optional `failure` code. Examples include `tls_failed`, `unreachable`, `timeout`, `unsupported_media` and `receiver_refused`. Unclassified device failures use `receiver_failed`.

Status, Stop, discovery and certificate inspection work without loading the catalogue graph. All network-audio routes recheck the captured administrator login after bounded request-body reception. A logout or rights change during reception cannot read or renew a run, admit discovery or certificate inspection, resolve playback, or dispatch Stop.

Session invalidation/revocation, server shutdown, supervision disposal or missing owner heartbeats requests transport cancellation. The worker retains the existing protocol timeouts and best-effort Stop semantics; an unresponsive device may have buffered audio. The selected media listener closes with the worker. Status `running` describes the controller, not an acknowledged audio frame or listening event. No private listening history is inferred.

Phémios presents this first profile in its output settings, with a complete same-source queue rather than a mixed Local/Server selection. Its local transport, crossfade, seek, repeat and volume are not remote UPnP controls. Phémios captures the selected DSP profile for each network Play; changing it does not rewrite a running rendition. A future persistent transport registry must extend those controls and supervised-account admission before they are exposed to other roles. No hardware, Windows or Linux acceptance is established by host software tests alone.

## Shared graphical network-player selector

The additive `network_audio_profiles` capability extends the same named-administrator routes to OpenHome, Google Cast and SlimProto, in addition to legacy UPnP. Existing `{bind}` discovery and playback requests retain their UPnP meaning. Discovery with `{bind,all:true}` also returns OpenHome and Cast rows with explicit `protocol`; duplicate physical endpoints remain distinguishable by protocol. Bounded partial discovery errors are reported separately. SlimProto uses an explicitly supplied literal private IPv4 peer: the player must connect to Aède's selected bind on TCP port 3483 after Play, within the initial one-minute connection window. No automatic SlimProto discovery or existing Lyrion-session takeover is claimed.

Playback optionally accepts `protocol` (`openhome`, `googlecast`, `slimproto`, `upnp`), `replace` (default false) and `certificate_sha256` (Cast only). The existing protocol validators refuse options they cannot honor before resolving media. OpenHome/Cast replacement is explicit; no replacement of another running Aède controller is allowed. Catalog references, 64-occurrence limits, source checks, exact-login ownership and the five-second client lease are shared by every profile.

`POST /api/admin/v1/network-audio/inspect` accepts `{bind,device}` and returns `{sha256}` after observing a Cast leaf certificate without completing a trusted handshake or starting playback. It shares the bounded discovery slot. Inspection is not pairing: the operator must verify the observed fingerprint on a trusted LAN before passing it to Play. Phémios retains this decision only in the current source/login presentation; it does not disable TLS validation or install certificates.

Phémios uses one network-device selector, ordered OpenHome, Cast, SlimProto, UPnP. Dedicated network Play/Stop reuse the existing Aède controllers; local PCM controls do not become remote volume/seek/DSP controls. Phémios offers Original and DSP 64-bit choices. Without DSP initially selects Original and avoids WAV preparation; enabled DSP initially selects the captured rendering profile. An explicit network choice overrides that initial selection without changing the local player policy. Original bytes or selected DSP WAVs travel from the chosen Aède engine to the receiver. These remain experimental profiles pending physical/platform acceptance.

## Shared network DSP rendering

The shared `aede-core::playback::network` renderer reuses the complete `aede-audio::playback::PlaybackSession`: decoded f64 source frames, source-channel processing, explicit speaker mapping, tone/gain, rate conversion, EQ, FIR, crossfeed and final protection. Metadata normalization reuses the existing ReplayGain/R128 selector; no absent measurement or album loudness is invented. Known multichannel speaker positions are retained in WAVEFORMATEXTENSIBLE (up to eight channels); conventional mono follows the existing front-stereo duplication policy. Unsupported positions are refused. Chromecast still admits only mono/stereo, so a multichannel rendition is refused rather than implicitly folded down. The final shared converter retains at least the admitted PCM source precision: PCM24 for integer sources up to 24 bits, PCM32 for integer32, and IEEE float64 WAV for floating or DSD-derived PCM. A one-bit DSD carrier does not establish an integer precision for its decoded PCM; these words stay float64, while the original DSD clock/depth remain separate `source` provenance in the observation. The input describes the actual decoded PCM clock with unknown source PCM precision. Direct original DSD and native DoP remain outside this renderer. Wide/floating WAVs retain their speaker masks, and floating WAV includes its fact chunk. RIFF padding is outside the audio frames and data chunk length, but included in HTTP/RIFF file lengths. Unsupported higher integer precision is refused. Chromecast still refuses PCM32/float64 rather than narrowing it. This is float64 processing with an explicitly admitted wire format, not bit-perfect or downstream DAC certification.

Sources with no decoded audio frames are refused before a rendition can reach receiver control or active DSP telemetry. Actual silent PCM frames remain valid.

Rendering finishes before receiver control starts. This makes content length and byte seeks exact, keeps filter history consistent across Range requests and includes the causal tail. Startup therefore includes preparation of the finite selection. Each private temporary WAV is bounded to 1 GiB and the retained selection to 4 GiB; memory is block-bounded. Cancellation runs between decoder blocks, with periodic and final source-identity checks; the original sources and tags are read-only. Normal completion/failure/cancellation retires the temporary directories. A process crash can leave private temporary files for OS cleanup. Protocol admission still refuses unsupported clocks/codecs rather than falling back to the original.

The account-owned HTTP request admits up to 4 MiB of portable profile plus the existing track selection budget. Repeated profile keys are refused at every nested object before SDK validation, including escaped equivalent names. Omitted/null profiles retain their previous meaning; arrays, zero, false and integer gains remain subject to the normal profile codec. Phémios requires the new capability before supplying a profile and retains source/account ownership across profile preparation. DSP edits are captured on network Play, not live receiver controls. The TV HLS presentation remains its separate post-DSP capture/encoding path. Physical Chromecast/UPnP compatibility remains receiver-specific acceptance.


## Observed network DSP telemetry

The additive `network_audio_telemetry_v1` capability supplies an optional `audio_chain` on the existing exact-session-owned network run status. The SDK's `NetworkTelemetry` retains at most the admitted 64 occurrences, independently of catalogue/history mutation. Its source format, admitted output clock, useful precision, storage width, channel count/mask, applied effects and DSP diagnostics come from the completed `PlaybackSession` rendition. Neither the requested profile nor a queued catalogue entry supplies missing facts. `scope: prepared_pcm` denotes cumulative producer/preparation measurements, including causal tails; it does not denote a live receiver meter. Floating64 has 53 useful bits and 64 storage bits. Source precision stays unknown when the original metadata cannot establish it.

A live observation additionally requires a successful media HTTP body write and a fresh owned protocol acknowledgement: Cast content/media session, UPnP TrackURI, OpenHome owned playlist ID, or SlimProto stream-start/status evidence. HTTP prefetch never selects the playing occurrence. `bytesSent` counts successfully written body chunks, including repeated ranges, excluding headers, HEAD, OPTIONS and refused ranges. It is not a consumed-frame counter or proof of acoustic playback. Partial failed writes are not counted as complete chunks. Receiver/DAC format, internal conversion, xrun counts, buffers and acoustic latency remain unknown. The frame count belongs to preparation, never to receiver consumption.

Original-file runs report `scope: original_file`, `policy: original`, no DSP precision or diagnostics. They do not claim that a receiver's mixer is bit-perfect. Control evidence expires after three seconds; observed SlimProto sessions poll status each second. Stop, cancellation, failed ownership or retired runs suppress the observation. The run identity includes the controller run and occurrence, not a path, device URL or credential. Status keeps its existing authentication and five-second owner lease. The CLI's original and exact-word/DoP contracts are unchanged.
