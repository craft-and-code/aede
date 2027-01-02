# Aède server — routes and examples

This crate implements the HTTP/JSON/WebSocket interface and optional direct HTTPS. The CLI supplies the scan/fetch execution callbacks; catalog and PCM/DSP logic stay in the shared core. See the [versioned API contract](../../docs/api.md) for compatibility, error envelopes, field definitions and the security boundary, and the [operating guide](../../docs/operating.md) for deployment.

The [Subsonic/OpenSubsonic adapter](../../docs/server/subsonic.md) adds GET/form-POST `/rest/{method}` and `/rest/{method}.view`, using persistent revocable API keys, XML/JSON envelopes, ID3 and logical legacy browsing/search, all ten album sorts, original audio with byte ranges, optional FFmpeg MP3/AAC renditions, verified sidecar artwork, private favourites/ratings/static playlists, saved client queues and cached attributed rich information. Client-declared scrobbles increment private counts without inventing played duration/completion; now-playing reports are temporary and owner-scoped. Native PCM and the graph keep their own contracts. A key may use `apiKey` or the legacy username/password fields, with the complete client key in the password field. The guide gives a macOS Supersonic setup using **Use legacy authentication**, original audio and **Title (A-Z)**, plus supported routes and honest remaining limits. Local Submariner 3.4 authentication, artist/album browsing, FLAC playback, ratings and artist/album favourites are confirmed on macOS. Supersonic's request shape has been checked in its source; broader client interoperability remains to be validated.

## Browser entry and optional request logs

`GET /` and `HEAD /` provide a static connection/help page without catalog, installation or account data. This is an API server, not a browser playback interface. Authenticated API routes retain their existing authorization rules.

Set `AEDE_REQUEST_LOG=1` explicitly to emit bounded `AEDE_HTTP` summaries on stderr: known method, registered route template, status and response-header latency. Queries, concrete resource identifiers, headers and bodies are omitted. Unmatched/early-rejected requests receive a generic route label. The 128-entry writer queue can drop summaries on saturation rather than blocking HTTP workers. The [desktop console](../../docs/desktop.md#status-request-logs-and-browser-entry) enables these summaries for its owned engine and displays them in its Journaux view; these diagnostics are not an audit ledger.

## Start and read albums

```sh
aede serve --port 3412
curl 'http://127.0.0.1:3412/api/v1/albums'
curl --get 'http://127.0.0.1:3412/api/v1/album' --data-urlencode 'name=Back in Black'
curl --get 'http://127.0.0.1:3412/api/v1/search' --data-urlencode 'q=AC/DC'
```

Use the same `--data <folder>` or `AEDE_HOME` as the CLI that scanned your music. The default port is 8787; 3412 above is an explicit choice. After rebuilding/upgrading Aède, restart the running server: replacing its executable does not replace the process already serving requests.

All routes below use English names matching the CLI vocabulary: an **album** is a graph **release** and a **track** is a local placement of a **recording**. `/releases` remains available to existing clients; `/albums` offers the CLI-shaped filters. No route translates or executes an arbitrary command string.

The default HTTP listener is **loopback-only**. Without accounts, local catalog reads are anonymous and reveal metadata/paths. Optional [accounts and sessions](../../docs/server/accounts.md) protect catalog reads and isolate personal data at `/api/me/v1`. An `admin` manages local accounts and installation work, a `user` may change only their own personal data, and an `auditor` may read only the catalog and their own personal views. Initialize the first administrator with `aede accounts init <name>` and its masked password confirmation; existing `local` data stays with that account. Once the running HTTP process has observed accounts, missing credentials fail closed until restart; unreadable credentials always fail closed. Restarting local HTTP without the store selects the legacy anonymous mode again. Explicit [HTTPS](../../docs/server/remote.md) requires accounts and requires named administrator sessions for `/api/admin` and refuses legacy tokens, including with a loopback TLS listener. The [audio contract](../../docs/server/playback.md) uses shared PCM/DSP processing and acknowledged client frames for private listening history. Catalog reads never fetch external data or alter audio.

Account routes are additive and use the same error envelope as the catalog. The [complete account reference](../../docs/server/accounts.md) defines bodies, results, limits and expiry:

| Route | Methods and scope |
| --- | --- |
| `/api/auth/v1/session` | POST login; GET own metadata; DELETE logout |
| `/api/auth/v1/password` | PUT own password with current-password verification |
| `/api/admin/v1/accounts` | GET account metadata; POST create; administrator required |
| `/api/admin/v1/accounts/{username}` | GET metadata, PATCH name/role/status/password, DELETE confirmed credentials with `expected_owner`. Administrator required |
| `/api/admin/v1/accounts/{username}/sessions` | DELETE all sessions; administrator required |
| `/api/admin/v1/accounts/{username}/subsonic` | GET key metadata; POST issues an application key; administrator required |
| `/api/admin/v1/accounts/{username}/subsonic/{id}` | DELETE a single application key; administrator required |
| `/api/admin/v1/accounts/{username}/parental` | GET/PUT local administrator-owned policy; expected owner/revision required |
| `/api/me/v1/parental` | GET current-owner rules, calendar and listening budgets |
| `/api/me/v1/parental/lease` | POST owner-bound external radio/podcast reserve/renew/release |
| `/api/me/v1/backup` | GET personal account archive; POST revision-bound preview or explicit restore of the authenticated owner only |
| `/api/me/v1/annotation` | GET/PUT own annotations by `ref`, including track-only `album_hidden` |
| `/api/me/v1/preferred-edition` | GET/PUT own default album edition within its explicit release group; conflicting imports remain editable |
| `/api/me/v1/preferred-edition-covers` | GET current-account cover aliases for unambiguous preferred editions |
| `/api/me/v1/presentation/artist-discovery` | GET linked and similar artists, visible editions and reasons for an exact artist reference |
| `/api/me/v1/presentation/track-discovery` | GET bounded track suggestions with shared works, credits or cached tempo |
| `/api/me/v1/presentation/playback` | GET private album/artist/label expansion; optional `track` admits an explicit row within its album |
| `/api/me/v1/history` | GET/POST/DELETE own history and counts |
| `/api/me/v1/collection` | GET/PUT/PATCH/DELETE own intelligent or manual collection, with stable ID/revision content edits |
| `/api/me/v1/collections` | GET own paginated collections |
| `/api/me/v1/physical-items` | GET/POST account-private copies, grading/wear, contents, loans and photo references; optimistic revisions |
| `/api/me/v1/physical-photo` | GET owner-private managed photo thumbnail |
| `/api/me/v1/physical-identify` | POST explicit MusicBrainz barcode edition candidates |
| `/api/me/v1/physical-cover` | POST explicit exact-edition cover retrieval to private inventory storage |
| `/api/me/v1/physical-price` | POST explicit attributed Discogs lowest asking-price observation |
| `/api/me/v1/collection/albums` | GET current-owner evaluated collection album references |
| `/api/me/v1/collection/members` | GET bounded owner-private manual members, including unavailable references |
| `/api/me/v1/playback` | GET WebSocket; user/admin session, processed f32le and consumption acknowledgements; one track, finite queue or optional interactive seek/edit/checkpoint resume |

## Read routes

Every route in this table supports `GET` and `HEAD`. Prefix paths with `/api/v1`. The new navigation and inspection routes reject unsupported, duplicate or incompatible parameters instead of ignoring them. The original `/status` and `/library` routes do not interpret query parameters.

A **page** is `{items,total,offset,limit,scanned_at}`. Pagination defaults to `offset=0&limit=50`, with `limit` from 1 to 200. Counts are calculated before slicing. Omit unsupported options rather than passing CLI flags verbatim.

| Route | Parameters besides pagination | Result |
| --- | --- | --- |
| `/status` | None; no pagination. | Server/API availability. |
| `/library` | None; no pagination. | Catalog date and entity counts. |
| `/albums` | `q` or `name`, `artist`, `year`, `genre`, `label`, `mbid`, `sort`, `order`. | Page of album summaries. |
| `/album` | Exactly one of `ref` or `name`; no pagination. | One album, its track references, artist, group and labels. |
| `/artists` | `q`, `mbid`, `sort`, `order`. | Page of artists and aliases. |
| `/artist` | Exactly one of `ref` or `name`; no pagination. | One artist, album references and attributed origin. |
| `/from` | Exactly one artist `ref` or `name`; no pagination. | `{reference,name,origin}`; explicit unknown origin when unavailable. |
| `/tracks` | `q`, `release` (stable reference), `sort`, `order`. | Page of track summaries. |
| `/track` | Exactly one of `ref` or `name`; no pagination. | One track, recording/album references, duration, local file facts and attributed analyses (including complete source data when available). |
| `/booklets` | Required stable album `ref`; optional opaque document `id`. | Adjacent Digital Booklet PDF metadata, or the checked original PDF bytes for an explicit open. |
| `/album-videos` | Required album `ref`. List with optional `formats=all`, or read an opaque video `id` with an aligned `offset` or a byte range and `encoding=binary`. | Video metadata for the selected edition, or a bounded portion of a visible video. See [Album videos](../../docs/design/album-booklets.md). |
| `/lyrics` | Required stable `track` reference; no pagination. | Complete local lyrics, source and optional line timestamps, or explicit `lyrics: null`. |
| `/genres` | `q` or `name`, `sort`, `order`. | Page of `{kind,reference,name,release_count,track_count}`. |
| `/genre` | Exactly one of `ref` or `name`; no pagination. | One genre and its linked albums/tracks, including a track's inherited album genre. |
| `/labels` | `q` or `name`, `mbid`, `sort`, `order`. | Page of `{kind,reference,name,mbid,release_count}`. |
| `/label` | Exactly one of `ref` or `name`; no pagination. | One label and its albums, with optional cached attributed biography (`text,url,lang,licence,source`). |
| `/recordings` | `q`, `work` (stable reference), `sort`, `order`. | Page of recording summaries. |
| `/recording` | Exactly one of `ref` or `name`; no pagination. | One recording, its local tracks and works. |
| `/works` | `q` or `name`, `mbid`, `sort`, `order`. | Page of `{kind,reference,title,mbid,recording_count}`. |
| `/work` | Exactly one of `ref` or `name`; no pagination. | One work and its recordings. |
| `/release-groups` | `q` or `name`, `mbid`, `sort`, `order`. | Page of `{kind,reference,title,mbid,release_count}`. |
| `/release-group` | Exactly one of `ref` or `name`; no pagination. | One album identity and its local editions. |
| `/releases` | `q`, `artist` (stable reference), `year`, `sort`, `order`. | Original v1 album listing, preserved unchanged. |
| `/entities` | `ref` only; no pagination. | Original v1 generic entity detail, preserved unchanged. |
| `/credit-audit` | `status` optionally filters by edition or recording credit status. | Paged editions and catalogue-wide counts for recordings and editions. |
| `/doctor` | `severity=error|warning|info`. | Paged diagnostics, summary, unverified-file and pending-analysis counts. |
| `/stats` | None. | Library metrics; pagination applies independently to every breakdown/top table. |
| `/roots` | None. | Page of watched/excluded/unwatched folders and whole-library totals. |
| `/roles` | None. | Page of `{role,artists,credits}` actually present in the catalog. |
| `/countries` | Optional `q` (name, ISO code or derived initials). | Page of sourced artist countries/areas with coverage information. |
| `/years` | None. | Page of year totals, plus count of albums without a year. |
| `/search` | Required `q`; optional `comments=true|false` (default false). | Ranked names, optionally followed by matching stored tag comments. |
| `/query` | Required `q` (CLI expression); optional `sort`. | Page of matching tracks, using the core query engine. |

### Selection, filters and sorting

Use a stable token from a previous response with `ref`; URL-encode it. Singular routes also accept `name`: an exact normalized match takes precedence over partial matches. An ambiguous selection returns `409 ambiguous_entity` with `error.candidates: [{reference,name}]` (at most 200), rather than choosing an arbitrary album or artist. No match returns `404 entity_not_found`. To retrieve a specific duplicate title, repeat with its `ref`.

Artist selection recognizes stored aliases. Album, recording, work and release-group selection also recognizes a MusicBrainz identifier supplied through `name`. These navigation routes resolve catalog entities; a fetched work claim not represented as a local catalog work is not promoted to one by `/work` or `/works`. Each detail has the same entity fields as `/entities`, with `origin` added on `/artist`; it does not include every panel or presentation option of the CLI page.

On `/albums`, `artist`, `genre` and `label` accept a partial name or a stable reference of the right kind. A reference selects that entity's identity, never other artists or labels sharing its display name. Artist means album artist; genres consider both album and track genre links. Filters combine with AND. `year` is an exact unsigned 32-bit integer and `mbid` is exact and case-sensitive. `q` and `name` are alternatives: supply at most one. They search normalized names/titles by substring (case/accent insensitive). A filter naming an unknown artist/genre/label is an error.

For the browse lists, `sort=catalog` and `order=asc` are the defaults. Additional sorts: `name` on artists/genres/labels; `title` on releases/tracks/recordings; `name|title|year` on albums; `name|title` on works/release-groups. On albums, works and release-groups, `name` and `title` are aliases for sorting the title. `order=desc` changes the primary sort direction; equal normalized text keys keep catalog order. Missing album years stay last in either direction, with equal years ordered by normalized title, then catalog order. Countries keep the core's artist-count/name order; years are chronological. These two routes do not accept a sort override.

### Artist origin

`/artist` and `/from` read already stored MusicBrainz facts, never a release's pressing country and never an automatic lookup. The origin is:

```json
{
  "status": "unknown",
  "country_code": null,
  "area": null,
  "message": "No MusicBrainz information has been fetched for this artist; GET never fetches it automatically.",
  "attribution": null
}
```

The message is explanatory, not a stable code. Origins use `status: "known"` when at least one of country code or area is supplied; the other field may still be null. Attribution is `{source,source_id,fetched_at,confidence,match_score,trusted}`. Confidence is `identified` or `matched`; `match_score` is null for an identified lookup. Accepting a matched identity through the CLI can make it trusted without changing its original confidence or score. Untrusted matches and conflicting identities do not establish an origin. With neither country nor area available, or no fetch yet, the origin is explicitly unknown. A place may be a region rather than a country; `/countries` keeps official `iso_code` separate from `derived_initials`, which Aède derives for navigation.

`POST /api/me/v1/search/editor` is the authenticated, read-only visual collection-rule codec (`query_editor_v1`); see the [personal API](../../docs/server/personal.md#visual-rule-editing). It inspects an expression or compiles an edited document without creating a collection.

### Diagnostics and search

`/doctor` reads current catalog/conclusions and source claims under the shared data lock, including integrity results saved since the last scan. A busy writer returns `409 store_busy`. It reports findings without running checks or fixing anything. Virtual-track tag diagnostics inspect the selected member’s cached metadata while retaining the physical source path. Each issue has `type,label,severity,detail,files,file_count,files_truncated`; `files` is a preview of at most 20 paths. The summary counts all matching issues before pagination.

`/stats` includes counts, `duration_ms`, `bytes`, `tracks_without_album`, completeness ratios and paginated `by_codec,by_quality,by_sample_rate,by_decade,by_country,roles,top.artists,top.writers`. Country bucket counts mean artists, not tracks; their byte values are zero (not measured). `/roots` rows contain `status,path,tracks,duration_ms,bytes`; the synthetic `unwatched` row has a null path. Overlapping roots can overlap in row counts; `totals` counts each track once. Root, year and country byte totals count each physical source once per group. Decade byte totals likewise count a shared source once across all albums in that bucket; decade counts still mean albums. Image bytes are not apportioned between members, and groups may overlap.

`/search` rows contain `kind,reference,name,context,found_in`. A track matching both its name and comment can have two hits distinguished by `found_in`. `/query` uses the [CLI grammar](../../docs/querying.md) and public sorts; personal clauses/sorts (notes, ratings, loves, tags, play history) and lyrics are explicitly refused, not evaluated with another user's data. Catalog search/name/identifier text is limited to 2048 UTF-8 bytes, stable references to 16384 bytes, and query complexity to 64 terms/parentheses/negations. Catalog listing/detail, navigation, inspection and personal work share two blocking-worker slots; catalog saturation returns `429 inspection_busy`. The constant-time `/status` and `/library` routes remain outside those workers.

### Local lyrics and client synchronization

```sh
curl --get 'http://127.0.0.1:3412/api/v1/lyrics' --data-urlencode 'track=track:…'
```

Copy the stable track token from the catalog; supply the same bearer session as other catalog reads when accounts exist. User, administrator and auditor sessions may read lyrics. The route never fetches or writes them, and does not add any messages to the PCM stream or methods to the Subsonic adapter.

The response is `{track,lyrics:null}` when no nonempty local lyrics exist, otherwise `{track,lyrics:{source:"tag"|"sidecar",synced:bool,lines:[{at_ms:u64|null,text:string}]}}`. A nonempty tag precedes the catalogued adjacent `.lrc`; `source` identifies this choice without an extra filesystem origin. All lines remain in source order, including repeated timestamps, untimed verses and timed blanks. `synced` means at least one timed line. Times are milliseconds from track start, with LRC offset already applied. For highlighting, group equal timestamps, sort groups chronologically and select the latest group at or before the **client's consumed playback position**. An empty timed group clears the preceding words. Pause freezes the position; seeking/repetition recalculates it. Untimed lyrics remain a readable page. See [playback](../../docs/server/playback.md#lyrics-and-the-client-clock) and the optional [client requirements](../../docs/server/compatible-aede.md#optional-synchronized-lyrics).

Complete reads require current audio size and precise timestamps; old catalogs need a normal rescan. Sidecars must match the audio basename and parent, with `.lrc` matched case-insensitively. Links/nonregular files and changed descriptors/paths are refused. Input is limited to 256 KiB, complete expanded text and serialized JSON independently to 1 MiB; excessive content returns `413 lyrics_too_large` instead of a prefix. Source errors are `404 source_unavailable`, `409 source_changed`, `404 lyrics_unavailable`, `409 lyrics_changed` or `500 lyrics_read_failed`. The shared worker budget applies, with a ten-second response deadline (`503 lyrics_timeout`); a timed-out blocking read retains its permit until it ends. Access is checked again before publication, and responses are private `no-store` data.

Corrupt source stores produce an error, never a false “no information” answer. Source-based reads may combine the latest atomic source file with the cached catalog; there is no multi-request snapshot guarantee.

## WebSockets

| Method and route | Purpose |
| --- | --- |
| Upgrade `GET /api/v1/events` | Initial catalog snapshot, then catalog changes only (original contract). |
| Upgrade `GET /api/v1/activity` | Catalog events plus task start/progress/completion/failure. |

Neither accepts commands. Notifications are best effort with no replay. Asynchronous HTTP jobs and delegated CLI jobs emit `running` and `refreshing` lifecycle progress with an explicit unknown work total (`done: 0, total: 0`); the legacy synchronous HTTP scan also reports discovery/read progress. Reconnect and poll an HTTP job's status to recover its result. See the [event schemas](../../docs/api.md#activity-stream).

## Administrative routes

Available to an administrator account session, or the optional `AEDE_ADMIN_TOKEN` (at least 32 ASCII characters, configured before startup). Without either, administration is disabled. Requests require one `Authorization: Bearer <token>` header. The legacy administrative token rejects every `Origin`; account sessions follow the shared local Origin check. Never use URL tokens. HTTPS requires a named administrator session for these routes; the legacy token stays local to HTTP. The [account API reference](../../docs/server/accounts.md) lists login, password changes, account administration, limits and errors.

| Method and route | Body | Result |
| --- | --- | --- |
| `POST /api/admin/v1/scan` | No body. | Compatibility mode: synchronous rescan of watched roots; `200 {status:"completed",scanned_at,files}`. |
| `POST /api/admin/v1/scan` | JSON object, including `{}`. | Asynchronous parameterized scan; `202 {task_id,status:"queued",status_url}`. |
| `POST /api/admin/v1/fetch` | JSON object, including `{}`. | Asynchronous fetch with the same pass selection as the CLI; same 202 response. |
| `POST /api/admin/v1/fingerprint` | Empty JSON object. | Compute missing Chromaprint fingerprints with the server’s fpcalc; same 202 response. |
| `POST /api/admin/v1/label-logo` | Label `reference` and optional PNG/JPEG `bytes`. | Explicit provider lookup or local import. See [label logo API](../../docs/server/jobs.md#label-logos). |
| `POST /api/admin/v1/artist-artwork` | Artist `reference`, `kind` and selected PNG/JPEG `bytes`. | Administrator-only import to the canonical artist folder without replacement. See [artwork imports](../../docs/server/presentation.md). |
| `POST /api/admin/v1/file-tags/read` | Exact `references`, optional `cached`. | Named-administrator tag preview; cached rows have no writable revision. |
| `POST /api/admin/v1/file-tags/pictures` | Exact track `references` for the inventory, or one `reference`, `role` and `id` for the original. | Named-administrator embedded artwork inspection in read-only mode. See the [library tools API](../../docs/server/library-tools.md). |
| `POST /api/admin/v1/file-tags/write` | `confirmed:true`, `changes` with reference/revision/fields; secondary administrators supply `approval_password`. | Reviewed file publication with original backups and encoded-media verification; partial success is explicit. |
| `POST /api/admin/v1/file-tags/musicbrainz` | Exact edition `release_id`. | Attributed tag proposals only; requires `fetch`. |
| `POST /api/admin/v1/file-tags/identify` | `operation:analyze` with one reference, or `operation:editions` with recording ID and offset. | Bounded acoustic candidates/edition choices only; requires `fetch`. |
| `GET /api/admin/v1/tasks/{id}` | None. | Current task status and bounded result (also supports HEAD). |
| `POST /api/admin/v1/tasks/{id}/cancel` | No body. | `202 {task_id,status:"cancel_requested",status_url}`. |
| `GET /api/admin/v1/annotation?ref=<token>` | None. | The local owner's annotation, or `annotation: null` when nothing was written. |
| `PUT /api/admin/v1/annotation?ref=<token>` | Annotation patch. | Replaces supplied personal fields atomically and returns the resulting annotation. |
| `GET /api/admin/v1/history` | None. | Paged local-owner listening history, newest first. |
| `POST /api/admin/v1/history` | One play event. | Records one local-owner listening event; `201` plus its updated all-time count. |
| `GET /api/admin/v1/collection?name=<name>` | None. | One saved smart collection. |
| `PUT /api/admin/v1/collection?name=<name>` | `{ "expression": "…" }`. | Creates or replaces a saved smart collection. |
| `DELETE /api/admin/v1/collection?name=<name>` | No body. | Deletes that saved collection; `204`. |
| `GET /api/admin/v1/collections` | None. | Paged local-owner smart collections. |

Administrative task routes accept no query parameters; personal routes use only the query parameters shown above. JSON bodies are limited to 16 KiB and must finish within one second. Unknown fields/types return `400 invalid_body`; invalid option combinations return `400 invalid_parameters`. HTTP task IDs do not select delegated CLI jobs or compatibility-mode scans: those retain their existing behavior.

All file-tag routes require a named current administrator; installation/bootstrap bearers cannot authorize them. Read/write requests admit bodies up to 1 MiB; provider routes retain the 16 KiB JSON limit. These are synchronous, separately bounded operations, not task IDs. A different administrator must obtain approval from the original administrator for each write batch. Cached values, provider suggestions and MCP drafts cannot authorize publication. See [reviewed tag editing](../../docs/server/library-tools.md#reviewed-file-tag-editing) for the contract and recovery boundaries.

### Scan parameters

`folders: string[]` defaults to no new folders (rescan existing roots). Supplied folders are added to watched roots; `replace: true` instead replaces the watched list and requires at least one folder. Paths are absolute **server-side** paths, not phone/client paths, with at most 64 paths of 4096 bytes each. The token authorizes the server account's filesystem access; this is not a sandbox for untrusted callers.

Other fields: `full: bool`, `threads: integer` (0–64; 0 chooses automatically), `follow_symlinks: bool`, `include_hidden: bool`. Booleans default to false. A full scan rereads tags while keeping saved root exclusions and independent conclusions.

### Fetch parameters

All booleans default to false. `targets: string[]` contains artist/album names or server-side folders, just like positional CLI arguments (at most 64 nonempty strings, 4096 bytes each). Use absolute paths for unambiguous folder selection. The server environment supplies default external-service keys. Authenticated administrators can provide bounded `service_keys: {fanarttv?: string, acoustid?: string, acoustid_user?: string}` for one fetch job; these keys are neither persisted nor included in task metadata. The CLI callback passes them in the child environment and redacts captured output. A request cannot select other environment variables, the data folder or executable arguments. Status advertises `fetch_service_keys` only with the administrative profile; HTTPS administration requires a named administrator session.

Pass flags: `summaries,discography,covers,lyrics,identify,credits,recordings,portraits,logos,labels,fanart`. With no pass flags, `{}` runs the ordinary CLI MusicBrainz identification pass; it is **not** a no-op. Selection and dependencies follow [fetch help](../../docs/sources.md).

Additional options:

- `artist`: optional exact artist reference for summaries alone, without `targets` or other passes; see [source review](../../docs/server/source-review.md).
- `full,dry_run,yes`: repeat stored lookups, preview without external requests, or explicitly accept the CLI's large-run confirmation.
- `lang: string`: the CLI's prose-language selection.
- `images: bool` and `size: string` require `covers`; sizes are `250|500|1200|original` (`full` is an alias for original, as in the CLI).
- `banners: bool` requires `logos` or `fanart`.
- `no_logo,no_label_logo,no_portrait,no_background,no_banner,no_album_cover,no_cdart` require `fanart`. Do not combine `logos` with `no_logo` or `banners` with `no_banner`.

Fetching is noninteractive: without `yes`, a run needing confirmation fails rather than waiting for input. Existing CLI rate limits, saved progress and non-overwrite rules apply; fetched images/lyrics may create derivative files beside music. Audio files and tags remain untouched.

```sh
# AEDE_ADMIN_TOKEN here must match the secret configured in the running server.
curl -X POST 'http://127.0.0.1:3412/api/admin/v1/scan' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN" \
  -H 'Content-Type: application/json' -d '{}'

curl -X POST 'http://127.0.0.1:3412/api/admin/v1/fetch' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"targets":["Miles Davis"],"summaries":true,"lang":"fr","dry_run":true}'
```

### Follow and cancel work

Status shape:

```json
{
  "task_id": 1,
  "task_kind": "scan",
  "status": "completed",
  "cancel_requested": false,
  "result": {"exit_code": 0, "stdout": "...", "stderr": "", "output_truncated": false},
  "error": null
}
```

Possible statuses: `queued,running,completed,failed,cancelled`; task kinds: `scan,identification` (fetch). `result` is null until available, and each output stream is limited to 64 KiB. Failures include `error: {code,message}`. There are at most four active HTTP jobs and 64 retained records; older terminal records are evicted. Full capacity returns `503 task_limit`; missing/expired IDs return `404 task_not_found`; cancelling a finished job returns `409 task_not_cancellable`.

Accepted jobs survive client disconnection and wait for the shared writer lock. Cancelling requests a stop; completed saves are not rolled back. Graceful shutdown waits for accepted jobs, so cancel a long fetch first if it should not finish. IDs/results are in memory only and disappear on restart; polling and retrying a lost submission is not idempotent. Never blindly resubmit after a connection failure.

### Personal data: annotations, plays and smart collections

These transitional administrative routes always address `local`, accepting only an administrator session whose owner is `local` or the trusted installation token. Another administrator receives `403 forbidden` here and uses the identical selectors, bodies and response shapes at `/api/me/v1/{annotation,history,collection,collections}` for their own stable owner; their account/job administration is unchanged. Requests cannot choose an owner. Private values remain separate from catalog responses, and portable personal documents keep their existing format. Session checks are repeated under the data lock; personal workers are bounded and shared with inspection (`503 personal_busy` when occupied). The [personal contract](../../docs/server/personal.md#shared-failures-and-recovery) describes per-owner history retention and global storage budgets.

`PUT /annotation?ref=<token>` accepts one or more of the following fields. Omitting a field leaves it unchanged; an explicit `null` removes `rating`, `note`, or all `tags`. `loved` must be a boolean. Track annotations also accept `album_hidden` as a boolean; null and non-track targets are refused. Rating is 1–5. Notes must contain non-whitespace text. Tags replace the complete set, are sorted in the response, and allow at most 100 unique non-empty entries of 256 bytes. A patch which leaves no favourite, album omission, rating, note or tag removes the stored annotation rather than keeping an empty record.

```json
{
  "loved": true,
  "rating": 5,
  "note": "Original pressing; compare the remaster.",
  "tags": ["vinyl", "reference"]
}
```

The reference must name a current catalog entity and contain at most 16384 UTF-8 bytes. The response is `{reference,annotation}`, where `annotation` is `null` when no values remain. This API never writes audio tags or audio files.

`GET /api/me/v1/radio-note?station=UUID` returns the authenticated account's private station note, or `{ "note": "" }` if none exists. `PUT` accepts `{expected,note}` and clears the note when `note` is blank. A concurrent incompatible edit returns `409 radio_note_changed`. See the [personal API guide](../../docs/server/personal.md) for limits and compatibility.

`POST /history` accepts `{track,at?,ms_played,completed}`. `track` is a current track reference; `at` defaults to the server time and cannot be over one day in the future; `ms_played` is capped at 24 hours. Each accepted event updates the bounded recent-history log and the all-time per-track count together. Delayed events are ordered by `at`, not receipt time: the log retains the newest events by date, while every accepted event still increments its all-time count. Existing arrival-ordered history is sorted when loaded without dropping events or changing counts. `GET /history?offset=&limit=` returns `{items,total,offset,limit,scanned_at}` with each item containing `track,at,ms_played,completed,play_count,last_played`. Sorting happens before pagination, newest first; equal-time events remain distinct and the last received appears first.

A collection stores a **query expression**, not a static list of tracks: its result evolves with the catalog. `PUT /collection?name=<name>` validates the current Aède query grammar before saving a non-empty expression of up to 8192 bytes. Optional `create_only: true` refuses a same-name collection with `409 collection_exists` rather than replacing it. Names are matched case/accent-insensitively, like the CLI, and must contain non-whitespace text within 256 UTF-8 bytes for GET, PUT and DELETE. `GET /collections` uses normal `offset`/`limit` pagination.

Personal routes share the CLI data-directory lock. Single annotation reads use a shared lock. Reads and writes can load indexed catalogue evidence, with full reconciliation for ambiguous references and supervised accounts. The [optional personal SQLite store](../../docs/cli/migrate-sqlite.md) supports owner-scoped annotation reads. Target validation and reconciliation therefore use the same completed catalog version, even before the public catalog cache refreshes after a scan. The lock remains held through an update's atomic save to the selected personal store; a competing request receives `409 store_busy` and can retry. An absent catalog returns `503 catalog_unavailable`, an unreadable catalog returns `500 store_error`, and failed/corrupt user-data reads return `500 user_unavailable`; no personal data is saved on these failures. Unexpected background failures return `500 personal_failed`.

## Deliberately not exposed yet

The native HTTP routes leave static-playlist creation/export, relation annotations, arbitrary file inspection, check/analyze/fingerprint, copy, reset and generic command execution to other interfaces. The [Subsonic adapter](../../docs/server/subsonic.md) exposes private persistent static playlists and verified sidecar artwork under its compatibility contract. Aède's `playlist` CLI command generates an M3U from a current selection, while native collection routes retain query collections. CLI availability does not imply an HTTP route. Native prose/artwork delivery still needs a defined contract; local lyrics use `/lyrics`, and native audio uses the documented PCM WebSocket. CLI-only arguments such as `--json`, `--csv`, `--output`, personal filters and unsupported presentation switches are rejected by HTTP.

## Code layout

`lib.rs` contains module wiring and the public entry points, not all server behavior:

- `routing.rs`: route registration.
- `runtime.rs`, `state.rs`: startup/shutdown, catalog reloads and shared state.
- `catalog.rs`, `catalog_commands.rs`, `inspection.rs`: original catalog contract, CLI-shaped navigation, diagnostics/search.
- `lyrics.rs`: complete bounded local lyrics, independent of PCM transport.
- `models.rs`, `query.rs`, `errors.rs`: JSON types, original list validation and error envelopes.
- `security.rs`, `auth.rs`, `accounts_api.rs`, `tls.rs`: Host/Origin checks, account authentication, account routes and HTTPS configuration.
- `events.rs`: WebSocket notifications.
- `playback_api.rs`: authenticated PCM transport and client acknowledgements.
- `playback_interactive.rs`: opt-in epoch/reset controls and private queue/settings/position checkpoint publication. These checkpoints are resumable cursors, not extra listening events; the [wire guide](../../docs/server/playback.md#interactive-queues-seeking-and-persistent-resume) defines source validation, client buffer discard, explicit resume and durability limits.
- `admin.rs`, `jobs.rs`, `personal.rs`: compatibility scan, asynchronous HTTP work and owner-scoped personal data.
- `delegation.rs`: the Unix-only local CLI channel, separate from HTTP tasks.
- `subsonic/`: compatibility parsing/envelopes, API-key checks, ID3/private-data projection, bounded original audio/artwork and temporary owner-scoped now-playing reports.
- `*_tests.rs`, `test_support.rs`: isolated tests and shared test-only fixtures.

The CLI adapter in `aede-cli/src/commands/server_jobs.rs` maps typed requests to existing commands without a shell. No new storage format or database is required.

## M4 device controller

The public `devices` path reexports the standalone [`aede-devices`](../aede-devices/README.md) crate for existing Rust callers. The CLI calls that crate directly for explicit finite SlimProto, UPnP AVTransport, OpenHome Playlist and experimental Google Cast control. The server separately exposes the named-administrator UPnP/OpenHome/Cast/SlimProto discovery/inspection/play/status/stop profiles under `/api/admin/v1/network-audio`, with exact-login ownership, revocation and a bounded client lease. This is not a persistent shared registry or a complete remote-control API for all protocols. A capability/peer restricted temporary media listener serves only selected unchanged originals. Subsonic and the device transport share MIME/suffix/byte-range policy through `aede_devices::original`, while account authentication and revocation stay here. See [Network audio devices](../../docs/server/devices.md) for protocol profiles, LAN restrictions and outstanding hardware acceptance.

## Native desktop projections and media jobs

See [native presentation](../../docs/server/presentation.md) for complete contracts and limitations.

| Route | Purpose |
| --- | --- |
| `GET /api/v1/presentation/artists` | Paged attributed artist presentation and contributions |
| `POST /api/v1/presentation/biography-links` | Resolve biography mentions in the visible catalogue without storing the text |
| `GET /api/v1/presentation/albums` | Paged editions, compilations and broad tag search |
| `GET /api/v1/presentation/facets` | Paged country and genre choices for SQLite catalogue views |
| `GET /api/v1/presentation/tracks` | Lightweight track pages for a release or the complete catalog |
| `GET /api/v1/presentation/edition-comparison` | Aligned tracks, source formats and retained analysis evidence for two local editions |
| `GET /api/v1/presentation/analysis` | Retained per-album analysis coverage and catalog file totals |
| `GET /api/v1/artwork` | Bounded catalog-selected local images and spectra |
| `GET /api/v1/artwork/missing` | Local coverage totals and paginated missing artists by artwork type |
| `GET /api/v1/label-logos/missing` | Paginated inventory of labels without local artwork. See [label logo API](../../docs/server/jobs.md#label-logos). |
| `GET /api/me/v1/annotations` | Current-owner annotation index |
| `POST /api/me/v1/m3u` | Private static playlist and server-side M3U publication |
| `GET /api/me/v1/m3u` | Private playlist summaries |
| `GET /api/me/v1/m3u/{id}` | Complete current-owner M3U download |
| `GET /api/me/v1/m3u/{id}/playback` | Exact ordered current-owner playlist selection, refusing unresolved or ambiguous entries |
| `GET /api/me/v1/m3u-files/{id}/playback` | Exact ordered catalogue selection from an admitted library M3U file |
| `GET /api/me/v1/m3u-files` | Existing shared M3U/M3U8 files under watched roots, searched before pagination |
| `GET /api/me/v1/folders` | Read-only watched-root browser, revision-bound child pages and explicit current-location resolution |
| `GET /api/me/v1/folders/content` | Revision-bound original file chunks, up to 64 KiB each; ordinary folder authority and exclusions apply |
| `POST /api/me/v1/folders/playback` | Canonical indexed playback selection for current folder/file selectors |
| `GET /api/me/v1/m3u-files/{id}` | Exact UTF-8 content of a currently permitted library playlist file |
| `GET /api/v1/analysis/eac` | Read recognized EAC journal evidence and retained current-file checks |
| `POST /api/admin/v1/analysis/eac` | Explicitly verify current album files through shared Analyse |
| `POST /api/admin/v1/analysis/import` | Attach a FlacCompagnon JSON report to the catalogue |
| `POST /api/admin/v1/analyze` | Catalog-scoped asynchronous FlacCompagnon analysis |
| `POST /api/admin/v1/spectrum` | Catalog-scoped asynchronous spectrogram generation |

`GET /api/v1/analysis/report?ref=TOKEN` (and read-only `HEAD`) exports an original-format FlacCompagnon JSON for one catalog track or album. It extracts/combines retained source entries without re-analysis, refuses incomplete/stale reports, and is bounded to 2048 tracks/16 MiB. See [native presentation](../../docs/server/presentation.md#flaccompagnon-report-downloads).

### Desktop selection and dynamic browsing collections

`GET /api/v1/presentation/playback?ref=<artist-release-or-track-reference>` returns `{items,scanned_at}` with each track's `reference,title,release,number,album_total`. Artist selection uses principal discography and the shared CLI oldest-first release order (unknown years last, folder/title tie breakers); release track order stays intact. At most 4096 items are returned, otherwise an explicit error. This read does not start audio or write history; the client sends bounded individual PCM starts.

Saved collections also accept the versioned `browse-v1:` JSON expression described in [native presentation](../../docs/server/presentation.md#dynamic-browsing-collections). `GET /api/me/v1/collection/albums?name=<name>` evaluates an ordinary or browsing rule against the current disk catalog, trusted sources and authenticated owner's annotations, returning `{items,scanned_at}` with deduplicated release references. Other owners' collection names never resolve.

`DELETE /api/me/v1/history` requires the JSON body `{ "confirm": true }` and no query. It returns `{events,counters}` and reuses `UserData::forget_history`: retained native events, declared scrobbles and lifetime counters for that owner are removed together. Annotations, collections, other owners and playback checkpoints are preserved. Active playback can subsequently publish a new listen. Auditors are refused and authentication is rechecked under the writer lock. The transitional local-admin history route has the same confirmed reset contract.

Status advertises `dynamic_browse_collections` and `album_track_pages` in its additive `capabilities` array. See [lightweight album tracks](../../docs/server/presentation.md#lightweight-album-tracks-and-capability-negotiation) for paging fields and the requirement to restart an older running server.

Track detail adds file properties, raw tags and attributed credits. Album presentation adds nullable first-observed `added_at`; legacy unknown dates are not guessed. Complete track pages support optional `q`; status advertises `track_catalog_pages` and `catalog_added_dates`. See [native presentation](../../docs/server/presentation.md#complete-track-catalog-and-entry-dates).

Explicit `library:true` on private M3U creation publishes catalog-derived album/artist M3U sidecars using the shared CLI folder plan. This requires a local administrator, advertises `library_m3u_publication`, confirms `library_files`, and never changes audio/tags. Repeated identical selections restore the same private export without consuming additional playlist slots.

## Missing studio albums

The owner-private `/api/me/v1/missing` GET/PUT contract exposes the shared CLI missing-discography policy and reversible owner decisions without modifying sources or audio. See [missing albums](../../docs/server/missing-albums.md). Status advertises `missing_studio_albums` and `label_biography`; label detail includes only already-retained trusted prose, never an implicit external fetch.

Missing-album cover art: `GET /api/me/v1/missing/cover` is cache-only, while `POST` with `artist` and `release_group` selectors and no body explicitly acquires archive art. Optional `fetch` builds advertise `missing_album_covers`; the [missing-album contract](../../docs/server/missing-albums.md) defines identity, cache, roles, bounds and failures.

## Desktop playback preferences and discovery

| Route | Contract |
| --- | --- |
| `GET /api/v1/waveform` | Source-guarded complete-track adaptive peak envelope; required track `ref`, derived cache only. |
| `GET /api/me/v1/preferences` | Owner-private non-secret JSON settings, including before the first scan. |
| `PATCH /api/me/v1/preferences` | Merge bounded `phemios.*` values; auditors are read-only. |
| `GET /api/me/v1/moods` | Explainable tag/genre rule counts and paged playback selections for one owner. |
| `PUT /api/me/v1/moods` | Create or override an owner-private atmosphere rule. |
| `POST /api/admin/v1/mood-features` | Explicit authenticated administrative background extraction; body `{force:false}`, cached per file, with task progress and Stop. |
| `POST /api/me/v1/background-priority` | Owner-scoped UUID/active foreground lease, renewed for six seconds while WebKit/external audio is active. |
| `POST /api/admin/v1/lyrics` | Explicit authenticated administrative exact-track LRCLIB acquisition through the existing task worker. |

See [personal contracts](../../docs/server/personal.md#account-presentation-preferences-and-atmospheres), [waveforms](../../docs/server/playback.md#complete-track-waveforms) and [lyrics jobs](../../docs/server/jobs.md#post-apiadminv1lyrics). Status advertises `account_preferences`, `track_waveform`, `mood_rules`, `fetch_track_lyrics` and label-specific `label_album_sort`. Label `sort=albums` orders the complete filtered set before pagination. No atmosphere read launches an analysis or derives emotion from integrity measurements.

| `GET /api/me/v1/search` | Current-owner advanced query; standard bounded track page, no mutation. See [personal search](../../docs/server/personal.md#owner-scoped-advanced-search-and-queue-publication). |

### Private opaque achievements

`GET /api/me/v1/achievements` returns an owner-private projection; `POST` with `{}` captures monotonic unlocks, and `{ "advanced_search": true }` records a successful client-declared advanced-search action. Auditor accounts may only read. Status advertises `private_achievements`. Locked entries expose only an anonymous slot and null date. Definitions remain engine-only, and reserved engine records never appear in client preferences. Progress uses retained personal evidence, including confirmed completed listening visits; local and remote accounts remain separate. Corrupt records are retained and reported by this endpoint; optional projection failure cannot reject an otherwise valid annotation or listening-history write.

### Whole-library derivatives and personal completion

| Route | Contract |
| --- | --- |
| `POST /api/admin/v1/generate` | Trusted-local administrative ordered plan of one to four distinct stages: `analyze`, `spectrum`, `m3u`, `lyrics`. Roots come from the current catalog; one audio worker and exclusive job admission prevent parallel administrative stages. Accepted task IDs use the existing read/cancel routes. Completed stage failures remain visible while later stages may continue; cancellation stops the remainder and retains completed work. See [generation jobs](../../docs/server/jobs.md#post-apiadminv1generate). |
| `GET /api/me/v1/album-listening` | Owner-private paged `{reference,completed}` evidence for nonempty catalogued editions. Complete `Play` counts survive recent-history retention; partial visits and duration-less scrobbles do not qualify. No owner selector, body, mutation or public-cache field. See [personal listening](../../docs/server/personal.md#owner-private-album-listening). |

### Album decode test and component versions

`POST /api/admin/v1/check` accepts only a catalog release reference for trusted-local sequential complete decoding. See [job contract](../../docs/server/jobs.md#post-apiadminv1check). `/api/v1/status` additionally reports `versions:{aede,flaccompagnon}`; the FlacCompagnon Core version comes from the locked linked dependency, not an external desktop installation.

The status document includes the active catalogue storage (`sqlite`, `json` or `none`), without a path or integrity-check claim.

### Original audio exports

| Route | Behavior |
| --- | --- |
| `POST /api/me/v1/exports/plan` | Explicit 1–200 distinct track references; portable relative paths/collision keys, size, source stamp and scan epoch; no writes |
| `GET /api/me/v1/exports/original` | Exact selected original with required `ref` and `stamp`; bounded, revocable bearer-session transport; no history |

Both routes require a user/administrator session and refuse supervised/auditor accounts. `original_exports` advertises support. `export_track_visibility` adds opt-in current-owner omissions (`omit_hidden`) with a complete retained/skipped partition and per-original rechecks. `export_conversion_plans` additionally accepts optional `format` and returns codec-aware `output_components`/`output_key` for isolated staged copies; original retrieval identities are unchanged. A desktop destination path is never accepted. [Copy/export details](../../docs/copying.md#desktop-original-export).

### Authenticated network-player routes

All routes below require a named administrator and retain exact-login ownership. See the [network-player contract](../../docs/server/devices.md#phémios-upnp-api-profile) for limits, Cast trust, leases and cancellation.

| Route | Purpose |
| --- | --- |
| `POST /api/admin/v1/network-audio/discover` | Explicit bounded LAN discovery. |
| `POST /api/admin/v1/network-audio/inspect` | Observe the selected Cast certificate fingerprint for explicit confirmation. |
| `POST /api/admin/v1/network-audio/play` | Start selected original tracks through the requested device profile. |
| `GET /api/admin/v1/network-audio` | Read owned playback state and renew its client lease. |
| `POST /api/admin/v1/network-audio/stop` | Cancel playback owned by this exact login. |


### Shared source review

`GET` and `PATCH /api/admin/v1/source-review` expose stored MusicBrainz candidates and the existing durable accept/reject/undo rules to administrators. `source_review` advertises support. The [review contract](../../docs/server/source-review.md) documents paging, exact selectors, optimistic revisions, authentication and the separate `fetch_artist_summary_links` biography task. No browse initiates external enrichment or changes audio tags.

`GET /api/v1/provenance` inspects retained observations about an exact catalogue entity. `PUT /api/admin/v1/artist-display` saves an administrator’s sort name and aliases with an optimistic concurrency check. `POST /api/admin/v1/contributor-portrait` imports an explicitly chosen Commons file or follows a known contributor’s MusicBrainz and Wikidata identity to its declared picture. See the [native presentation contract](../../docs/server/presentation.md).

### Stable collection selectors

The `collection_identity` capability adds `id` to every collection view. GET/PATCH/DELETE collection and GET collection/albums accept exactly one owner-scoped `id` or compatible `name`; PUT continues by name. Persistent IDs survive renames, and deleted IDs never redirect to a recreated name. See [identity, format-3 migration and downgrade limits](../../docs/server/presentation.md#stable-collection-identity).

`manual_collections_v1` adds explicit core-owned membership, empty manual creation and revision-bound freeze/restore/add/remove. Definitions, original rules and unavailable member references remain in the same protected personal store. See the [manual collection API](../../docs/server/personal.md#manual-collections) for metadata, bounds and exact ID/revision search.

`collection_rule_edit_v1` adds atomic `freeze: true` creation and revision-bound name/rule PATCH. The same writer lock protects snapshot evaluation, validation and publication; no temporary rule or partial rename is saved. Name changes also retire captured revisions. See the [personal API](../../docs/server/personal.md#atomic-frozen-creation-and-rule-editing).

`album_track_visibility` advertises the [private album-selection contract](../../docs/server/personal.md#track-visibility-during-album-playback). Public presentation playback remains owner-neutral; private album expansion omits marked tracks without changing existing playlists or explicit track play.

## Personal Home and Listen later

| Route | Contract |
| --- | --- |
| `GET /api/me/v1/home-statistics` | Private rankings, daily/lifetime known duration and inventories; `home_statistics_v1`, plus `home_statistics_v2` for common 5/10/25/50/100 windows and a separate latest compilation. |
| `POST /api/me/v1/external-listening` | Idempotent radio/podcast declarations, separate from native completion evidence; `external_listening_v1`. |
| `GET /api/me/v1/listen-later` | Account-private pending track/edition selections and partial/complete artist states; `listen_later_v1`. |
| `POST /api/me/v1/listen-later` | Idempotent `{reference,selected}` selection; artist expansion and since-addition cumulative coverage belong to the core; auditors cannot mutate. |

See [Home statistics](../../docs/design/home-statistics.md) and [Listen later](../../docs/design/listen-later.md) for exact request, compatible storage and bounded-evidence semantics.

The [musical entity cards](../../docs/server/graph.md) use `/api/v1/music`. The [relation explorer](../../docs/server/graph.md#get-apiv1relations) uses `/api/v1/relations` to read a bounded neighbourhood and its evidence. The [authenticated global search](../../docs/server/personal.md#global-search) uses `/api/me/v1/global-search`.

`GET` and `PUT` on `/api/me/v1/relation-annotations` list exact graph edges and update the authenticated owner's notes and tags using the same stable IDs as the CLI.

`GET /api/me/v1/folders/artist-images` lists raster images in the local catalogue folders of an exact artist for an on-demand slideshow.

### Shared library administration

The optional `library_tools_v1` capability exposes explicit administrator maintenance through the shared core. See [ownership, preview consent and restoration limits](../../docs/server/library-tools.md).

| Route | Purpose |
| --- | --- |
| `/api/admin/v1/library-tools/credits` | GET paged exact-scope credits; POST add, exclude or restore |
| `/api/admin/v1/library-tools/artist-merges` | GET shared filing choices; POST set or remove a rule for the next scan |
| `/api/admin/v1/library-tools/acoustid` | GET lists eligible tracks offline. POST submits the selected tracks. |
| `/api/admin/v1/library-tools/disc-names` | GET entered names for an SACD or Blu-ray edition; POST replaces them for the next scan |
| `/api/admin/v1/library-tools/film-chapters` | GET films with chapters behind a track or edition; POST lists one film as one track or by chapter from the next scan |
| `/api/admin/v1/library-tools/integrity` | GET dated paged integrity evidence; POST explicit missing/all/resume check |
| `/api/admin/v1/library-tools/integrity/duplicates` | GET retained whole-file, exact PCM or acoustic duplicate groups |
| `/api/admin/v1/library-tools/forget` | GET exact paged preview; POST revision/filter-bound selective forgetting |
| `/api/admin/v1/library-tools/documents` | GET bounded document export; POST no-write preview or explicitly confirmed import/restore |

These routes are not a generic CLI executor. Full archives stay in native client transfers; restoring accounts invalidates sessions. The `source_review_acoustid` capability also includes AcoustID proposals in the existing review workflow.

`/api/me/v1/reattachments` exposes owner-private paginated waiting references, candidate search and reversible preview-bound relinks. See [personal API](../../docs/server/personal.md#get-apimev1reattachments).
