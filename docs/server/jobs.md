# Scan, fetch, follow and cancel jobs

Every request here uses [administrative authentication](administration.md). The examples assume `AEDE_ADMIN_TOKEN` contains the same private token as the running server. Paths in request bodies refer to the **server computer**. Task endpoints accept no query parameters.

## POST /api/admin/v1/scan — no body

Compatibility mode synchronously rescans existing watched roots. It keeps stored exclusions, artist merges and independent conclusions. The connection waits until the scan is saved and published.

If the client disconnects after the scan is accepted, the server still publishes the saved catalogue and emits the final activity event.

```sh
curl -X POST 'http://127.0.0.1:8787/api/admin/v1/scan' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN"
```

Returns HTTP 200 with `{status:"completed",scanned_at,files}`. The timestamp is Unix seconds, and files is the discovered catalog file count. This mode cannot add folders through a body and is not an asynchronously pollable HTTP job. Another writer gives `409 store_busy`; scan/storage failure gives `500 scan_failed` or `store_error`. Send `{}` to request the asynchronous mode instead.

## POST /api/admin/v1/scan — JSON object

The [shared validation library](../../crates/aede-http-library/README.md) checks folder count, size, absolute paths and replacement intent. Server policy and music-specific scan options remain in Aède.

An object, even empty, queues a typed asynchronous scan:

```sh
curl -X POST 'http://127.0.0.1:8787/api/admin/v1/scan' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"folders":["/path/to/music"],"full":false,"threads":0}'
```

| Field | Type/default | Meaning |
| --- | --- | --- |
| `folders` | string array, empty | Add absolute server-side watched roots; empty rescans existing roots. At most 64 paths, 4096 bytes each, no NUL. |
| `replace` | boolean, false | Replace watched roots instead of adding; requires at least one folder. It is an explicit selection change, not audio deletion. |
| `full` | boolean, false | Reread tags even where an incremental scan could reuse data; preserves saved exclusions/conclusions. |
| `threads` | integer, automatic if omitted | 0 chooses automatically; accepted range 0–64. |
| `follow_symlinks` | boolean, false | Follow symbolic links during discovery. |
| `include_hidden` | boolean, false | Include hidden entries during discovery. |

Returns HTTP 202, for example `{"task_id":1,"status":"queued","status_url":"/api/admin/v1/tasks/1"}`. **202 means accepted, not completed**. Save the ID/URL and poll. Invalid paths/combinations return `400 invalid_parameters`; malformed JSON/unknown fields return `400 invalid_body`; capacity gives `503 task_limit`.

## POST /api/admin/v1/fingerprint

Send `{}` as an administrator to compute missing Chromaprint fingerprints for catalogued files using `aede fingerprint --missing`. Aède needs `fpcalc` on the server. This task keeps existing fingerprints and makes no AcoustID requests. The `fingerprint_job` capability advertises support.

The HTTP 202 response returns a task ID. Task status uses `task_kind:"fingerprint"` and reports `progress.phase:"fingerprint"` with processed, total and failed file counts when available.


## Library artwork

Artwork coverage read requests use query parameters and require an empty request body.

`GET /api/v1/artwork/missing` (capability `missing_artist_artwork_v2`) checks local logos, backgrounds, banners and portraits for principal album artists, matching the Artists view. Set `kind` to `all`, `logo`, `background`, `banner` or `portrait`. The response includes the count of principal artists (`artist_count`), the number with incomplete artwork (`missing_artists`), and counts by kind (`missing`). Each row includes the artist reference, name and all of their missing artwork kinds. The check uses the normal presentation locations with no external requests.

### Label logos

`GET /api/v1/label-logos/missing` (capability `missing_label_logos_v1`) returns a paginated catalogue-wide inventory with `offset`, `limit`, `total`, `items`, `max_import_bytes` and `import_supported`. Each item has a label `reference`, `name` and `searchable` flag. The read uses local artwork and does not contact providers. Importing a logo advances the process-local `artwork_revision` in `GET /api/v1/library`, so connected clients can refresh artwork independently of the playback graph.

An administrator can POST `{"reference":"label:example"}` to `/api/admin/v1/label-logo`. It tries Fanart.tv when a key is configured, then follows the exact MusicBrainz label’s Wikidata P154 claim to Commons. Commons origin and licence are retained with the image. SVG artwork from Commons is admitted as a provider-rendered PNG. A POST with `bytes` (an array of octets) instead imports a local JPEG or PNG of at most 1 MiB. This also works for a label without a MusicBrainz identity. The response returns provenance, or `null` when a completed search found nothing. Existing images are reused and audio folders remain untouched.

Clients that see `label_logo_discogs_page_v1` can add `"discogs_fallback":true` to an explicit logo search. After a completed search without a logo, Aède may return `{"discogs_url":"https://www.discogs.com/label/33088"}` if MusicBrainz identifies exactly one active Discogs label page. The response supplies a page link for the user to consult. Discogs images have separate attribution and freshness requirements and are outside the persistent artwork store. Legacy requests keep the existing provenance-or-null response.

Fetch-enabled engines also advertise `label_logo_discogs_image_v1`. Send `"discogs_image":true` with the fallback flag to request artwork for the exact Discogs label. Aède prefers a primary image with a usable URL, then tries the other listed images. Set a personal API token as `AEDE_DISCOGS_TOKEN` in the environment of the Aède process. The engine sends it only to the fixed Discogs API origin. A successful result adds `preview` with validated JPEG or PNG bytes, MIME type and a `ttl_seconds` of 3600. Missing token, missing artwork and provider failures return distinct statuses beside the page link. An unreadable image list returns `unavailable`. Neither the preview nor the token enters Aède’s persistent artwork; Phémios retains the preview in session memory and displays the required linked Discogs attribution.

With `label_logo_discogs_token_v1`, an explicit label image fallback may additionally supply `discogs_token` in this POST. It must contain 10–128 ASCII letters, digits, hyphen, dot or underscore and cannot accompany imported bytes or an artist reference. The per-request token overrides `AEDE_DISCOGS_TOKEN` for that lookup only and is never persisted or returned. Its absence retains the environment fallback. Native clients must discover this capability before transmitting the token; generic fetch jobs do not accept it. Discogs label-image API access refusals (HTTP 401/403) return `discogs_status: "authentication_required"`, distinct from `unavailable` and `missing`; the response never includes provider bodies or credentials.

### Preview and confirm artwork

`artwork_review_v1` adds `preview:true` and `kind` (`logo`, `portrait`, `banner`, `background`) to this POST. Portrait/banner/background require an artist reference; label references accept logos only. Discovery follows the existing exact, reviewed MusicBrainz identity and fixed Commons/Fanart providers. Label previews can opt into the same explicit Discogs fallback/token flags. This mode performs no catalogue, source-record or artwork write.

A found image returns `{candidate,preview,origin}`. The preview contains a bounded 256 px raster (192 KiB maximum) and a 600-second lifetime; the opaque candidate retains the validated original and provenance in engine memory. The engine retains the four newest previews process-wide, with originals of at most 8 MiB each. Expired entries are purged on subsequent preview/review operations and process shutdown releases them all.

Confirm using `{reference,kind,candidate,accept:true}`; discard using the same fields with `accept:false`. Both operations recheck the administrator and exact initiating account/reference/family. A confirmation rechecks the current provider identity and returns HTTP 409 `artwork_exists` if an artist image of that family or a label logo already occupies the destination. Artist images use the canonical family filename in the catalogue-derived artist folder, with an adjacent `*.source.json` provenance document. Label logos retain their attributed catalogue asset. Explicitly confirmed Discogs selections keep their source page; the legacy non-review Discogs route remains temporary. Rejection drops the original without writing it. An expired or evicted candidate returns HTTP 410 `artwork_candidate_expired`. After refused publication, a candidate keeps its original age and expiration, including when determining which four previews to retain. No key, token or unvalidated caller URL enters an asset or provenance document.

## POST /api/admin/v1/fetch

Requires a JSON object. Fetch is the explicitly requested online step: it obtains attributed information without replacing local tags.

```sh
curl -X POST 'http://127.0.0.1:8787/api/admin/v1/fetch' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"targets":["Miles Davis"],"summaries":true,"lang":"fr","dry_run":true}'
```

This example previews the selected work without contacting external services. Remove `dry_run:true` only when you intend to perform it. Returns the same HTTP 202 queued-task shape as scan, with `task_kind:"identification"` in later status.

All booleans default to false; targets defaults to empty. **`{}` is not a no-op**: with no pass flags it runs the ordinary CLI MusicBrainz identification pass.

| Field(s) | Meaning / constraints |
| --- | --- |
| `targets` | At most 64 nonempty artist/album names or server-folder paths, 4096 bytes each, no NUL. Absolute paths make folder selection unambiguous. |
| `musicbrainz` | Identify artists/albums before the selected secondary passes, in the same server-owned task. Reuses stored answers unless `full` is true; preserves scope, dry-run and cancellation. Advertised as `fetch_musicbrainz_first`. A failed identification request stops the chain after retries. Completed source answers remain stored. Cache hits and genuine no-match results allow the secondary passes to proceed. |
| `summaries` | Fetch artist/label prose through the CLI source pipeline. |
| `artist` | Optional exact local artist reference for `summaries` alone, without `targets` or other passes. Advertised as `fetch_artist_summary_links`; see [source review](source-review.md). |
| `discography` | Fetch artist discography information for later missing-album inspection. |
| `covers` | Fetch cover-art information; derivative image downloads require `images`. |
| `lyrics` | Explicitly fetch lyrics, never enabled implicitly. |
| `identify` | Enable the CLI identification pass. |
| `credits` | Fetch album/performance/work credits through the existing scoped pipeline. |
| `recordings` | Fetch recording-level identification/information. |
| `portraits` | Fetch supported artist portraits. |
| `logos` | Fetch supported artist/label logos. |
| `labels` | Fetch label information. |
| `discogs` | Fetch identifier-linked Discogs label biographies explicitly; respects scope, dry-run and recent retained profiles. |
| `fanart` | Enable the Fanart.tv artwork families. |
| `banners` | Include banners; requires `logos` or `fanart`. |
| `images` | Download cover images; requires `covers`. |
| `size` | String `250`, `500`, `1200`, `original`; `full` aliases original. Requires `covers`. |
| `lang` | Nonempty prose-language string, max 256 bytes/no NUL; follows CLI language selection. |
| `full` | Repeat stored lookups instead of skipping already obtained results. |
| `dry_run` | Preview without external requests. |
| `yes` | Explicitly accept a CLI large-run confirmation. HTTP does not wait for interactive answers. |
| `no_logo,no_label_logo,no_portrait,no_background,no_banner,no_album_cover,no_cdart` | Boolean artwork-family exclusions; all require `fanart`. Do not pair `logos` with `no_logo` or `no_label_logo`, or `banners` with `no_banner`. |

An administrator can scope a credit lookup by submitting `{"reference":"track:…","credits":true,"yes":true}` (or the exact `release:…` reference). This is advertised by `targeted_music_credits`; no other pass, names, or paths are accepted with a reference. A track covers its recording and work, while an edition covers its exact release and its identified recordings. Unknown identities are reported explicitly. An active enrichment on the same engine prevents an overlapping targeted run.

The task includes its canonical `reference` and cumulative `progress` with `phase: "credits"`, `done`, `total`, `analyzed` (successful lookups), `failed`, and `reused: 0`. The total counts lookups still needed after cache reuse and stays fixed. The counter advances after a lookup has finished, with useful answers stored before publication. A cancelled task keeps previously saved answers. This count tracks logical lookups; provider retries do not inflate it.

When a contributor-portrait pass reports `phase: "portraits"`, the last item counts stay available in the retained task status after the enclosing enrichment ends. The task status reports the result of the entire job.

Pass dependencies and selection behavior follow [the source guide](../sources.md). Service keys ordinarily come from the server environment. An authenticated administrator may supply `service_keys: {fanarttv?: string, acoustid?: string, acoustid_user?: string}` for this job only (nonempty strings, at most 1024 bytes, no control characters). Missing keys retain their server defaults, including `AEDE_ACOUSTID_KEY` and `AEDE_ACOUSTID_USER_KEY`. The `acoustid_user_key_v1` capability advertises support for the personal key. The server does not persist these client keys, include them in task metadata, or accept other environment variables, data folders or executable arguments. Status advertises `fetch_service_keys` when the administrative profile is available; HTTPS requires a named administrator session. The ordinary CLI callback passes overrides only in the child environment and redacts them from captured output. Existing rate limits, save-progress and non-overwrite rules remain active. Fetching images/lyrics can create derivative sidecars beside music; audio files/tags stay untouched. A noninteractive run that needs confirmation and lacks `yes` fails rather than prompting. Invalid flags/bounds give 400; an accepted operation can later fail in its task result.

Captured diagnostics mask raw, trimmed, JSON-escaped and percent-encoded service-key variants against the original text. JSON decoding cannot recover a reflected key containing quotes or backslashes from either a partial or final report. Overlapping secrets and overlapping occurrences are covered by one merged redaction span; generated markers are never scanned as credentials. Truncated boundary fragments remain masked and each returned stream stays within 64 KiB. This is diagnostic protection, not encryption or a substitute for the authenticated administrative boundary. Direct and Unix-delegated AcoustID identification use the same masking before showing provider or transport failures; retry, rate-limit and failure semantics stay intact.

## GET /api/admin/v1/tasks

Administrators can recover the running server's retained tasks after a client reconnect without replaying a job or guessing IDs. The `administrative_tasks_list` capability advertises the additive read. Returns an array with the same authenticated task fields as the singular endpoint, capped by the existing 64-record registry and bounded outputs. Ordinary users/anonymous callers are refused; HTTPS requires a named administrator session. Records are process-local: restarting an embedded/server engine clears the registry, while per-answer source data already written by fetch remains persisted. A new explicitly requested fetch reuses retained fresh profiles.

## GET /api/admin/v1/tasks/{id}

Use the numeric ID from a JSON-submitted scan/fetch, not a catalog reference or a delegated CLI task ID.

```sh
curl 'http://127.0.0.1:8787/api/admin/v1/tasks/1' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN"
```

Returns HTTP 200 with:

```json
{"task_id":1,"task_kind":"scan","status":"completed","cancel_requested":false,"result":{"exit_code":0,"stdout":"...","stderr":"","output_truncated":false},"error":null}
```

Statuses are `queued,running,completed,failed,cancelled`. Result is null until available; each stdout/stderr stream is limited to 64 KiB. `output_truncated:true` means output is incomplete. Failures contain `error:{code,message}`. Exit code 0 indicates that the worker exited successfully. The task status also accounts for report validation and catalogue publication. Poll with a sensible delay; [activity](events.md) announces lifecycle but is not a durable result store. Unknown/expired IDs give `404 task_not_found`; IDs must be positive decimal whole numbers (invalid values give `400 invalid_task_id`). An unexpected registry failure gives `500 task_error`. Delegated tasks and the bodyless compatibility scan are not selectable here.

### HEAD /api/admin/v1/tasks/{id}

Same authentication/ID validation; status/headers only, without the result. `curl -I URL -H "Authorization: Bearer $AEDE_ADMIN_TOKEN"` checks existence.

## POST /api/admin/v1/tasks/{id}/cancel

No body and no query parameters.

```sh
curl -X POST 'http://127.0.0.1:8787/api/admin/v1/tasks/1/cancel' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN"
```

Returns HTTP 202 `{task_id,status:"cancel_requested",status_url}`. Cancellation is a request to stop at a safe point, not proof it has already stopped. Poll until terminal status. Saved progress is **not rolled back**. A finished task gives `409 task_not_cancellable`; unknown/expired IDs give 404.

## Job lifetime and retry

Once the worker enters catalogue publication, cancellation returns `409 task_not_cancellable`. The task remains active until the terminal activity event has been published. A job remains queued while waiting for a worker. If cancelled while queued, it skips the callback and emits only the terminal cancellation event. Numeric progress stops when publication starts or the task ends.

After the worker exits, the server retries publication briefly if another writer holds the data lock. If a successful job cannot publish the new catalogue, the task returns `catalog_reload_failed` and retains the worker’s original result. A delegated command also reports this publication failure and exits with status 1 when the child itself succeeded.

At most four HTTP jobs are active and 64 records retained; oldest finished records are evicted. Jobs survive client disconnection. Acoustic decoding runs without the shared writer lock; each album publication acquires it briefly, reloads the current catalogue and merges results. This preserves intervening scans and leaves account session publication available during the expensive calculations. Other store-changing commands keep their existing lock policy. Graceful shutdown waits for accepted jobs, so cancel first if a long fetch should stop. An explicitly forced [desktop stop](desktop.md#explicit-desktop-stop-control) cancels owned workers before confirming shutdown; ordinary client disconnection or owner EOF still drains them. IDs/results are in memory only and disappear after restart.

A POST whose response was lost may already have started. Submissions are not idempotent; do not blindly repeat them. Reconnect/poll a saved ID and inspect activity/logs before deciding to submit again. Recovery does not rewind external requests or saved partial results.

## POST /api/admin/v1/lyrics

An authenticated administrator can submit `{track:"track:..."}`. The server validates the exact current track source and forwards only that file to the existing cancellable fetch worker with `lyrics:true,yes:true`. `fetch_track_lyrics` advertises the route. No arbitrary client filesystem path is accepted; album/artist references are refused. LRCLIB requires no API key in the existing Aède profile. Provider failures and missing matches remain task output, not invented words. Existing sidecars are preserved, audio/tags are untouched, and `/api/v1/lyrics` discovers a newly written adjacent LRC without requiring a catalog rescan. HTTPS requires a named administrator session.

`lyrics_versions` adds the `lyrics` task kind and optional positive `candidate_id`
in the same request. A successful task's bounded stdout has a line
`AEDE_LYRICS_RESULT <json>` with a `status` of `written`, `missing`, `instrumental`
or `choose`. Only `choose` carries a nonempty `versions` list (up to 20 entries,
with `id`, `album`, `duration_secs` and optional `first_cue_ms`). It has not
written a sidecar. Submit the same track with the selected ID; the worker checks
compatibility again. The task result contains no lyric text.

The retained task status includes the track's canonical `reference` and the worker's `enrichment` progress when available.

Discogs batch enrichment does not stop at the first label without a usable provider link/profile. It reports each unavailable label, continues with remaining identified labels and preserves every completed profile atomically. A final partial-failure status retains diagnostics and previously saved biographies. Provider 429 or exhausted transient throttling still stops the pass immediately; continuing the batch never bypasses provider backoff/rate rules. Fresh completed profiles are reused by the next explicit run.

## POST /api/admin/v1/generate

A trusted local administrator can submit a whole-library derivative plan, advertised by `library_generations`:

```json
{"steps":["analyze","spectrum","m3u","lyrics"]}
```

`steps` contains one to four distinct values in the requested order. Unknown stages, duplicates, empty plans, arbitrary paths/options and other body fields are refused. Current watched roots are captured from the server catalog, never supplied by the client. A lyrics stage requires the fetch feature. The response uses the existing accepted-task shape and polling/cancellation routes. Single-stage task kinds retain `library_generation_analyze`, `library_generation_spectrum`, `library_generation_m3u` or `library_generation_lyrics`; compound work uses `library_generation`.

The existing CLI worker runs each stage successively: cached FlacCompagnon reports at album layout, cached spectrograms, canonical album-folder M3Us, then the explicit LRCLIB lyrics pass. Audio analysis and spectrum use one worker. The M3U stage does not derive an artist playlist outside a watched root. Shared derivative files remain distinct from owner-private saved queues and collections; original audio and tags are unchanged. Existing valid work is reused according to each command's normal policy. A completed stage with nonzero exit status is reported, later selected stages still run, and the final task remains failed rather than reporting false success. Cancellation stops the remaining stages; completed writes remain retained.

Generation reserves the administrative registry until termination is confirmed and refuses concurrent administrative work; another active job prevents admission. The task lives on Aède and survives closing the initiating client view or connection. Process records remain bounded and process-local as above. Unix children run in a separate process group and cancellation signals only that owned group, including nested encoders. Windows uses the system's owned-child tree termination command; Windows runtime acceptance remains separate. No arbitrary PID, executable or shell text is accepted from HTTP. Host regressions cover inherited worker pipes and cancellation latency, including a leader that exits before its descendants close the pipes. One worker and serialized stages reduce resource competition; they do not certify uninterrupted physical playback under arbitrary operating-system load. This exclusion also covers Unix-delegated CLI commands in both directions. Restoration and selective forgetting refuse while a delegated command is active, including analysis outside its short writer-lock sections. A command retains its reservation through output draining and catalogue refresh. HTTP jobs and Unix commands keep separate capacities, result registries and cancellation routes; ordinary compatible HTTP work may still run alongside a delegated command.


## POST /api/admin/v1/check

Album full decode test: `{"release":"release:…"}`. Authenticated administrators request a fresh, sequential decode of the exact catalogued files of one edition. Arbitrary input paths, folder expansion and unknown options are refused. An optional `skip_files` array omits exact files already completed by the initiating client; it must contain unique paths from the current edition and must leave at least one file to test. The check body is bounded to 64 KiB, allowing paths from a bounded progress report; other administrative bodies retain their existing limits. Remaining files retain catalogue order. `album_decode_resume` advertises this additive request field. The server accepts no cached verdicts and stores no resume checkpoint; a fresh request without skips still tests the complete edition. The existing task read/cancel routes expose the real result; closing the view does not stop accepted work. `album_decode_test` advertises support. `album_decode_results` additionally advertises the versioned per-file JSON report (`version: 1`, exact `path`, `status: ok | no_hash | ko`, `verifier`, optional `message`). `album_decode_progress` adds cumulative per-file `partial_result` snapshots on the protected task read while it is running; the schema is the same version-1 report, but contains only completed files. Unattempted/in-progress files have no verdict. Each snapshot is bounded to 64 KiB, validates exact admitted unique paths and verdict/exit consistency, and cannot update another or terminal task. Public activity events contain no paths or diagnostics. A cancelled task retains its last completed snapshot. A final version-1 report replaces it only when the output was captured in full, covers every selected file in order and repeats every already published verdict. A successful worker with an incomplete or inconsistent report yields `decode_report_incomplete`. If the final result is truncated, unavailable or omits those verdicts, the terminal task retains the snapshot alongside its result or error. Existing clients may ignore the additive field, and older engines remain final-only.

Each accepted partial report starts with the first file remaining after skips and appends consecutive completed rows in physical catalogue file order. A report that skips a row, reorders the files or rewrites a previously published verdict leaves the last accepted snapshot in place.

The worker uses `check --decode-test --json`: FLAC calls the Rust `flaccompagnon_core::decode::verify_flac_md5` entry point in the shared analysis crate; other codecs use the existing decoder. The command flushes each completed JSON row without changing its final version-1 document. One process loads the catalog once and verifies files sequentially; the capture reader observes complete rows only, redacts reflected credentials before publication and continues draining on truncation/cancellation. No per-track subprocess restart, saved verdict or audio playback is introduced. No external `flac` verifier is invoked, and corruption never becomes a successful fallback. Missing FLAC MD5 is distinct from a verified digest. Original audio, tags and persisted CRC/analysis conclusions are unchanged. Unreadable/failed files produce a failed task; read the per-file result. HTTPS requires a named administrator session. An admitted exact catalogue file that disappears before checking receives its own `ko` row; it does not prevent verification of the available files or erase their report. A selection that is no longer catalogued retains the ordinary scope refusal.

The fetch/scan admission and task list/read/cancel routes recheck a captured account session after body reception, before enqueueing or accessing the task registry. Integrity and EAC verification also recheck after preparing their catalogue selection, immediately before task registration. Logout, password/role changes or account removal during reception or catalogue preparation refuse the operation without creating a task or emitting a task-start event. A task already accepted before logout remains server-owned and is not implicitly cancelled.

### Spectrogram drawing preferences

Capability `spectrogram_preferences_v1` accepts optional `drawing` on the album `/spectrum` job and on a generation plan containing a spectrum stage. Shape: `{width:1200,height:627,palette:"green",colors:[[106,130,52],[216,243,106]]}`. Validation precedes decoder/image allocation: each dimension 64–8192 and at most 16,777,216 plot pixels, green/blue/amber/violet/custom palette, one to three RGB byte accents. Dimensions exclude renderer margins. The worker captures these values in the accepted plan and forwards the same shared configuration to `spectrum`; other stages refuse drawing settings. Palette interpolation, FFT and PNG rendering stay in FlacCompagnon. Source identity and explicit drawing style both participate in image freshness. No audio/analysis measurement is changed.
