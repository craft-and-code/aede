# M4 network-device ownership and boundaries

## Shared profiles

SlimProto, UPnP AVTransport, OpenHome and Google Cast reuse `aede-devices`; the CLI remains separate from catalogue HTTP. The `network_audio_upnp` legacy profile and additive `network_audio_profiles` capability share one named-administrator service with exact source/login ownership, finite selections and a five-second heartbeat lease. Logout/revocation, lease loss and shutdown request cancellation. See [device contracts](../server/devices.md) and the [crate README](../../crates/aede-devices/README.md).

Discovery is explicit and bounded. All-profile discovery returns typed rows and partial failures; SlimProto peers can be configured manually. Cast certificate inspection observes a fingerprint but never establishes trust automatically. Protocol-specific options, replacement consent and source selection are validated before work. Clients compensate retired accepted starts with Stop under the original login, not a replacement account.

Every graphical control route rechecks its captured administrator session after bounded body reception, before reading/renewing a run, admitting discovery or inspection, resolving playback, or dispatching Stop. A logout during request reception cannot use the former login to refresh a lease or change a session. Accepted playback retains its existing supervised cancellation lifecycle.

Network playback captures server shutdown before request/source preparation. Catalogue waits observe that signal, and completed filesystem validation must refuse admission after shutdown. Accepted supervision retains the same receiver when it is scheduled, so an intervening shutdown remains visible at its first poll and cancels transport admission; dropping even an unpolled supervisor retains its cancellation guard.

Status, Stop, discovery and certificate inspection do not load the catalogue graph. The registry checks lease expiry before renewing an owner heartbeat, and expiry transitions the run to stopping. Credential confirmation runs independently of shutdown and heartbeat expiry. A queued or stalled account read cannot suspend either cancellation signal. Network supervision shares the bounded socket-identity read admission; detached credential workers retain that admission until they actually exit.

## Ownership and input admission

DNS-SD applies profile-specific SRV/TXT validation only to instance owners under the selected service. Unrelated aggregated services may carry opaque binary TXT values and other SRV priorities without hiding a complete Cast association. Record order remains irrelevant and the selected SRV target still needs its own A record matching the responding peer; foreign address records cannot supply that evidence. See [DNS-SD TXT values](https://www.rfc-editor.org/rfc/rfc6763.html#section-6.5).

Cast LOAD ownership requires observed content identity for the selected application, in addition to response correlation. A broadcast can carry another sender’s request ID. Explicit broadcast identities update that evidence before ID filtering; an omitted identity preserves only previously observed content, so repeated URLs can retain their distinct media-session IDs. An unknown initial identity waits within the existing deadline and cannot publish readiness/telemetry or become a targeted Stop. Retired unicast replies cannot overwrite the evidence. See [Cast media messages](https://developers.google.com/cast/docs/media/messages).

Initial and subsequent Cast replies relinquish ownership if media identity differs from the requested content. In particular, a foreign initial LOAD response must not receive STOP during error cleanup. LOAD refusal, foreign takeover and failed Stop confirmation remain distinct from stopping an owned session.

UPnP URI ownership, OpenHome playlist token/ID checks and SlimProto framing preserve their protocol-specific rules. Private IPv4 endpoints, same-authority URLs, redirect/traversal refusal, bounded HTTP/XML/DNS/Cast/SlimProto frames, certificate pins/handshake signatures, transfer slots and selected-original source identity checks remain separate admission boundaries. No arbitrary filesystem path or silent external-session replacement is admitted.

## Transport and profile admission

UPnP discovery and playback use the same AVTransport and ConnectionManager pair within one renderer. An unpaired service cannot hide a valid embedded renderer. UPnP and OpenHome check the complete queue’s escaped metadata and SOAP request size before issuing any playback or playlist mutation.

Original-file Cast has the same 30-second startup deadline as live Cast. Repeated buffering does not renew the deadline. The controller requests Stop for the owned media session on timeout.

OpenHome starts the verified first track with `SeekId`, using its stable returned ID. An insertion by another controller after `IdArray` validation cannot retarget an index-zero seek to a foreign track. Playlist-token and ID checks still refuse external edits and relinquish ownership; separate control actions do not provide an atomic lock against other controllers. See the [Playlist service contract](https://wiki.openhome.org/wiki/Av:Developer:PlaylistService#SeekId).

A failed or timed-out SlimProto write can leave a frame prefix. The controller closes the TCP write direction before cleanup can append a Stop frame into that prefix. The original error and any closure/Stop error remain explicit. Receiver/decode failures with intact outgoing framing retain the ordinary best-effort Stop.

Selected-original HTTP delivery matches the `bytes` range-unit name case-insensitively, including closed, open-ended and suffix ranges. Decimal bounds, duplicate/multiple-range refusals, HEAD, If-Range fallback and capability/peer checks retain their separate policies. See [RFC 9110 section 14.1](https://www.rfc-editor.org/rfc/rfc9110.html#section-14.1).

Network DSP requests reject repeated object keys at every profile depth before building a JSON value, including escaped equivalent names. The same strict reader serves native source profiles. Each caller retains its null semantics; arrays, zero, false and signed numeric values keep their normal SDK validation. A profile refusal precedes source/transport admission and preserves private/source stores.

## Verification and limits

Local verification on Apple Silicon macOS (2026-12-29) covered the 96 device tests and 26 network-audio API tests. The optimized `aede cast` binary completed the same two synthetic PCM WAV occurrences against loopback simulators for SlimProto, UPnP, OpenHome and Google Cast. Each simulator consumed a byte range and fetched the complete original bytes in selection order before acknowledging completion. The Cast simulator used a pinned X.509 certificate over TLS. The Phémios development frontend passed 70 targeted tests across its network-device controls and Cast and AirPlay adapters.

UPnP/OpenHome cancellation also covers the initial device-description request, before any transport ownership or playback command. A pending Stop, revoked owner or lost lease must not wait for the description's network timeout; an already cancelled controller does not contact that endpoint.

Loopback TLS/media fixtures and scripted controllers cover initial/subsequent takeover, cancellation before admission, exact-login replacement, reader/writer teardown and retained media-worker slots. Frontend regressions exercise accepted OpenHome/Cast/SlimProto starts after replacement, cancellation and disposal; retired run/certificate replies cannot publish into a successor profile. These are software evidence, not physical receiver acceptance.

Finite queue/memory/time budgets do not imply whole-system throughput or arbitrary decoder support. Native Windows/Linux execution, real receiver interoperability, acoustic continuity, gapless and multiroom behavior require independent acceptance. Persistent registries and richer controls remain roadmap work. Use [current state](current-state.md) for checkpoints and [engineering rules](engineering-rules.md) for the gate rather than a per-pass list of unchanged test results.
