# Streaming and simultaneous library federation

## Status and requested behavior

Design proposal, not an implemented capability. The current Phémios adapter combines one managed local Aède with one remote Aède. Qobuz/TIDAL authentication, catalogue integration and playback are not implemented. Phémios exposes unavailable service entry points rather than collecting unusable credentials. The maintainer has no provider developer access yet.

The requested destination is one browsable/searchable collection containing local albums, albums from several simultaneously connected Aède servers and explicitly saved streaming releases. Remote sources must not require switching the entire application account/session. Source audio and tags remain unchanged.

## Ownership and identities

- Aède owns reusable source identities, streaming provider adapters, catalogue projections, availability and playback capabilities. Phémios presents them and retains native connection/secret handling; it must not implement another provider catalogue or a second metadata parser.
- A remote connection needs a stable opaque source ID, a user label, an authenticated account and an accepted server authority. Its current URL is an endpoint, not its identity. Replacing an authority/account retires that connection's pending work and private caches before admitting its successor.
- Every entity and queue entry retains `(source ID, original reference)`. Existing unqualified server references retain their legacy meaning during migration. Local, legacy remote and additional remote identities never collide, even when their engine references are identical.
- Matching external IDs may group editions for presentation, but cannot silently collapse different releases, formats, source files or access rights. The user retains the ability to select an available edition/source.

## Incremental implementation

1. Extend the shared source reference contract and compatibility tests before changing storage or adding connections. Migrate Phémios's fixed `local/server` registry to a bounded connection registry, retaining the current local source and default remote connection.
2. Generalize sessions, source selection, native request routing and cover/media access together. Each connection owns cancellation, certificate admission, credentials and cache generations. Concurrent requests must not read a mutable global “current server”. Do not forward one server's bearer to another origin.
3. Federate catalogue/search pages with deterministic ordering, source attribution and explicit per-source partial results. One offline or slow source must not block healthy sources; retained offline metadata remains labelled. Preserve edition selection and per-source permissions.
4. Extend mixed-source queue resolution and transport handoff, including Stop/replacement, resume, seeks, album normalization and EOF. DSP remains the existing shared Aède engine; source switching does not introduce a second DSP path. Never acknowledge a queue item before its own source admits it.
5. Route personal writes, collections, excluded tracks, history, listen-later, presets and account preferences to their actual owner. Source aggregation does not copy private annotations between independent accounts. Define any desired cross-account personal collection separately before implementing it.
6. Add streaming account flows and catalogue projections once official application access is available. Saved provider releases remain provider references with provenance, never fictitious local files. Search can include authorized provider results without bulk-indexing an entire provider catalogue.

## Provider access boundary

TIDAL's documented authorization flow uses an application client ID, registered redirect URI and authorization code with PKCE. End-user sign-in belongs to the provider authorization page. API authorization alone does not establish permission or technical support for arbitrary PCM decoding, DSP, downloads, native integer output or offline playback; these capabilities must follow the approved SDK/provider contract.

Qobuz's published API terms require Qobuz-issued application credentials; partner access and current integration requirements must be confirmed with Qobuz. An ordinary subscriber account is insufficient. Do not borrow or extract another application's credentials. Provider secrets/tokens must stay out of frontend preferences, diagnostic exports and source control. The final credential storage/refresh flow depends on the granted provider access; this design does not prescribe an undocumented endpoint.

Reference sources checked on 2026-11-05: [TIDAL authorization](https://developer.tidal.com/documentation/api-sdk/api-sdk-authorization), [TIDAL SDKs](https://developer.tidal.com/), [Qobuz partnerships](https://www.qobuz.com/fr-fr/page/annonceurs-partenariats), [published Qobuz API terms](https://static.qobuz.com/apps/api/QobuzAPI-TermsofUse.pdf). The Qobuz terms PDF is dated 2011; it is evidence of the application credential requirement, not a claim that all historical integration terms are current.

## Obtaining provider application access

For TIDAL, the maintainer signs in to the [developer portal](https://developer.tidal.com/) and registers an application. The [official SDK example](https://github.com/tidal-music/tidal-sdk-web/blob/main/packages/auth/examples/client-credentials.html) identifies app registration as the source of client credentials. Keep those credentials private. Register the real application callback after its native/web authentication route is defined; do not invent a placeholder callback as a completed configuration. The client-credentials flow admits non-user catalogue resources, while subscriber authorization requires the documented authorization-code/PKCE route.

Application registration is not approval of all planned product uses. The published [TIDAL design guidelines](https://developer.tidal.com/documentation/guidelines/guidelines-design-guidelines) restrict playback outside the approved SDK/Embed paths, and the [developer guidelines](https://developer.tidal.com/documentation/guidelines/guidelines-developer-guidelines) condition service mixing, content alteration and alarm uses on appropriate permission. Request written confirmation for the intended unified local/remote/multi-service library, full playback and optional DSP before treating those capabilities as available. No client ID alone establishes a raw-PCM/DSP right or technical route.

For Qobuz, the current [partnerships page](https://www.qobuz.com/be-fr/page/annonceurs-partenariats) directs technical integration inquiries to `api@qobuz.com`. No self-service application-registration route has been confirmed. The recommended inquiry describes Aède/Phémios, project links, target platforms, subscriber authentication, catalogue/search, full playback, local/remote library integration, optional DSP and network playback. Ask for development access, official application credentials, current API documentation and public-distribution requirements. This is a recommended project description, not a claim that Qobuz publishes those exact application-form fields or guarantees approval.

## Acceptance before enabling simultaneous sources

Use at least three isolated engines with deliberately identical entity references and different accounts/catalogue generations. Cover connection refusal, partial/offline search, certificate replacement, expired sessions, logout during an in-flight read/write, slow replies, identical albums on distinct sources and interleaved queue entries. Verify exact source attribution for covers, downloads and every personal mutation. Exercise source changes during startup, seeking, EOF and audio-device changes. Existing single-local/single-remote preferences and queues must migrate without losing their owners or bypassing permissions. Provider live acceptance and physical playback remain separate from fixture tests.
