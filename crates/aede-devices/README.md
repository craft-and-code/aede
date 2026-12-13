# Aède devices

Explicit LAN discovery and finite original-audio playback for SlimProto,
UPnP AVTransport, OpenHome Playlist and experimental Google Cast. The [device guide](../../docs/server/devices.md)
defines the supported profiles, security boundaries and community trials.
Real-device acceptance remains pending for the initial protocol profiles.

## Responsibility and dependencies

- `discover(bind)` performs one bounded SSDP discovery on the chosen interface.
- `discover_cast(bind)` performs one explicit bounded mDNS Cast discovery.
- `inspect_cast_certificate(bind, device)` observes a receiver certificate without trusting it or sending application data; casting requires an explicitly verified SHA-256 pin.
- `cast(options, paths)` supplies 1–64 ordered occurrences to one selected LAN
  player. Duplicate paths remain duplicate occurrences; original bytes are
  transferred unchanged and the player owns decoding and output.
- `cast_dsp(options, paths, profile)` and `cast_selected_dsp_controlled` reuse the shared float64 session to prepare bounded private WAVs at the admitted source precision before the same protocol controllers run. Exact original APIs above remain separate.
- `CastOptions::validate` rejects unsupported options/addresses before file
  inspection or network listeners are opened.
- `original` provides the shared MIME/suffix and single HTTP byte-range policy
  used by this crate and the Subsonic adapter. It contains no routes or account
  policy; each caller maps errors and implements its own HEAD behavior.

The crate uses `aede-core` for tag inspection, format properties and secure
session tokens, plus the already approved Tokio, Serde/JSON, Hyper and Rustls stack. It
does not depend on `aede-server`. The optional `airplay` feature adds `plist` and RustCrypto `srp`, using `ring`, SHA-512 and the existing bigint/constant-time primitives; consumers that leave it disabled retain the existing protocol build.
The CLI calls it directly. `aede_server::devices` remains a compatibility
reexport; there is only one implementation of each protocol and media policy.

Catalog selection, account authorization, persistent personal data and decoded
DSP remain in their existing layers. Network transfer or an unauthenticated
player status never writes listening history. Subsonic/OpenSubsonic remains in
`aede-server`, serving authenticated software clients rather than controlling
LAN renderers.

## Operation and limits

The entry points are blocking and own a bounded Tokio runtime. `cast` monitors
Ctrl-C, prints listener addresses, requests device Stop and closes its temporary
media listener when finished. An async API integration must provide a deliberate
worker/lifecycle/cancellation design rather than call them on a Tokio worker.
The separate `aede-server` integration exposes named-administrator UPnP/OpenHome/Cast/SlimProto
profiles through [`network-audio` routes](../../docs/server/devices.md#phémios-upnp-api-profile),
using `SelectedSource::from_expected` and `cast_selected_controlled` with an owner-managed cancellation flag. Admission compares the expected source size and precise modification time with one metadata capture; preparation and transfer retain that capture, including Unix file identity. A changed original is refused even if the controller has not yet started. Path-only `cast` and `cast_controlled` instead capture identity at their own file admission. A persistent
shared registry and richer authenticated protocol controls remain future work.

Only specific private, link-local or loopback IPv4 addresses are accepted.
Selected originals are read-only and checked before/opening/during transfers;
changed paths or link replacements stop playback. A fresh capability and exact
peer-IP admission protect the temporary selection-only HTTP listener. The original-file HTTP transport requires a trusted LAN. Cast controls use TLS with an exact user-trusted leaf-certificate pin and verified handshake signatures; discovery is unauthenticated and manufacturer authentication remains outside the first profile. Other profiles retain their existing unencrypted LAN controls.

Original-audio entry points perform no normalization, EQ or transcoding. The
explicit DSP entry points above prepare private renditions. No entry point
writes listening history or starts background discovery. The initial profiles retain their existing finite queue,
format preflight, parser/body/memory limits and shutdown budgets. See the guide
for unsupported controls and hardware/gapless/multiroom acceptance.

## Tests

Unit tests live in sibling `*_tests.rs` files, with media fixtures in a dedicated
test-only support module. The original controller regressions and shared-media
policy tests are moved once from `aede-server`, preserving their behavior and
count. They exercise real loopback sockets, scripted players, malformed protocol
messages, original-byte transfers, replacement/refusal and cancellation bounds.

```sh
cargo test --locked --offline -p aede-devices
bash tools/check.sh
```

## Optional AirPlay 2 URL sender

With `--features airplay`, `airplay::discover(bind)` performs an explicit bounded DNS-SD query. `Pairing::begin/finish` implements the television PIN exchange; `Credentials::verify` authenticates the exact stored receiver identity. `play_hls` controls only the caller's local HLS capability URL. It opens authenticated control/event channels, serves peer-bound NTP replies, explicitly starts the loaded item, observes media readiness and tears down its own session on cancellation. It does not enumerate files, encode audio, choose a clock/layout, add CLI/HTTP routes or manage an OS output.

The embedder owns authorization, encrypted credential persistence, capture/HTTP lifetime and a worker thread. Network operations have fixed deadlines; an in-flight response is completed within its deadline before cancellation tears down the same authenticated connection. Pairing has one PIN attempt and a 120-second grant. Bad proofs, changed receiver signatures, malformed/oversized replies and foreign HLS hosts are refused. Re-pairing never silently replaces a trusted receiver key. `LiveReport` contains only bounded readiness/Stop observations, without private URLs, PINs or keys.

An incomplete, malformed, nonfinal or mismatched response invalidates that control stream. Cleanup cannot reuse it or treat a queued old answer as Stop confirmation. A fully received and valid negative response, including 500, preserves framing and still permits owned Stop/teardown. Tests cover malformed framing, wrong sequences and a real deadline followed by a late response without CSeq.

This is an AirPlay 2 HAP URL-control profile, not legacy AirPlay 1, raw RAOP audio, FairPlay DRM, multiroom synchronization or an Apple-certified implementation. It preserves the supplied URL rather than importing a raw-stream profile's fixed rate/channels. Physical Apple TV and other receiver qualification remains separate from software tests. Phémios retains ownership of DSP, ALAC/HLS, the independent TV document and local-output suppression.

After readiness was observed, an item that still reports its duration remains loaded even if `readyToPlay` becomes false during buffering. The sender retains its session through that wait and resumes observation; a subsequently empty media snapshot retires the session without sending Stop to an unloaded item.

Periodic feedback is optional: an explicit 404, 405 or 501 disables only subsequent feedback requests for that session. Authentication refusals, other server errors, malformed replies and transport failures remain fatal. Media observation, owned Stop and teardown are still required.

The authenticated RTSP `/info` capability selects unified media control when feature bit 38 is present. That profile allocates a type-130 URL-control stream and uses its returned stream ID for `/command`: queue insertion, item properties and rate. The live HLS item is declared as streaming media so the receiver chooses the live start. Only an authenticated `playbackState` event reporting `playing` confirms startup; loading/ready states do not. Events retain completion evidence across polling intervals and rebuffering does not end playback. Owned Stop uses that control stream before teardown. Legacy URL receivers retain `/play` and `/playback-info`; the latter is not sent to a unified receiver. No codec, precision, clock or speaker conversion is introduced by this protocol choice.

`cargo test -p aede-devices --features airplay` includes an independent synthetic SRP reference and a socket-level simulated receiver: PIN success/refusal (including a PIN with a leading zero), server-proof/signature refusals, verified reconnect, fragmented authenticated framing, NTP/events, explicit rate, unchanged URL, cancellation during a state read and owned Stop/teardown. Timing and authenticated events remain available until teardown completes, including after playback cancellation. No device, account, vault or real media is used.

Protocol sequencing is adapted from [pyatv 0.18.0](https://github.com/postlund/pyatv/tree/v0.18.0); its [MIT notice and source provenance](third-party/README.md) must accompany redistribution. Python is neither invoked nor bundled.
