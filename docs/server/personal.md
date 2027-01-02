# Personal annotations, history and collections

These administrative routes require [administrative authentication](administration.md) and address `local`. Only the trusted installation token or an administrator session owning `local` can use them; other administrator sessions receive `403 forbidden`. [Account sessions](accounts.md) use the same operations at `/api/me/v1` for their own authenticated owner. Requests cannot select another owner. An `auditor` session may use the `GET` and `HEAD` forms only; every `PUT`, `POST` or `DELETE` personal operation returns `403 forbidden`. Operations read the current on-disk catalogue and the [selected personal store](../cli/migrate-sqlite.md) under the directory lock. Single annotation reads take a shared lock. Updates retain the exclusive lock through publication. Indexed lookups fall back to full reconciliation for ambiguous or supervised cases.

## GET /api/admin/v1/annotation

Required `ref`, naming a current catalog entity; no body or pagination.

```sh
curl --get 'http://127.0.0.1:8787/api/admin/v1/annotation' \
  --data-urlencode 'ref=artist:REFERENCE_FROM_RESPONSE' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN"
```

Replace the illustrative token with a response's actual reference. Returns HTTP 200 `{reference,annotation}`. Annotation is null if no personal values were written; otherwise its fields are `reference,loved,rating,note,tags,created_at,updated_at`. The two dates use Unix seconds; absent rating/note are null and tags is an array. Public `/artist` or `/track` reads never include these private values. Invalid reference gives 400; a valid entity absent from the current catalog gives 404.

Accepted alternate references (former album disc folders, local recording references after identification, and unambiguous artist MBIDs) address the current canonical entity. Reads and writes return its canonical `reference` and share one owner-scoped annotation. Reconciliation also recognizes previously stored unambiguous artist MBID aliases. If a change would empty the canonical annotation and expose a retained conflicting record for that owner, the server refuses it with `409 annotation_changed` and preserves both records.

### HEAD /api/admin/v1/annotation

Same token/reference/lock validation without an annotation body.

## PUT /api/admin/v1/annotation

Required `ref` query selector; JSON patch with one or more of these fields:

| Field | Accepted value | Meaning |
| --- | --- | --- |
| `album_dsp` | Version-1 EQ/preamp document string (max 8192 UTF-8 bytes), or null | Release-only personal correction; requires `expected_album_dsp`. |
| `expected_album_dsp` | Current 32-hex correction revision, or null for absence | Required together with `album_dsp`; stale state returns HTTP 409 `annotation_changed` before any mutation. |
| `loved` | boolean true/false | Set/remove favourite; null is invalid. |
| `rating` | integer 1–5 or null | Stars; null removes the rating. |
| `note` | text containing non-whitespace, or null | Personal Markdown text; null removes it. It is stored text, not executable HTML. |
| `tags` | string array or null | Replace the **entire** tag set; null/empty array clears it. At most 100 unique nonempty tags, each 256 bytes, no NUL; duplicates are refused. |

Omitting a field leaves it unchanged. Empty `{}` is refused. Tag order in the response is sorted. A resulting annotation with no personal value is removed rather than retaining an empty record; track omissions and album DSP bindings also retain it. No audio tags/files are edited.

If a mutation's cleanup would remove an empty first annotation and expose another retained nonempty annotation for the same owner and exact reference, it returns `409 annotation_changed` before saving. The stored records remain intact and the later annotation is not exposed. The error reveals no owner, reference or note. Single empty records and groups containing only empty duplicates are still removed normally.

Keep selector and JSON body separate: curl's `--get` can move data into the query. Use a URL with an already URL-encoded reference plus `-X PUT -d 'JSON'`, or a client that separately specifies query and JSON. After assigning a URL-encoded token from a previous response to `AEDE_REF_URL`:

```sh
curl -X PUT "http://127.0.0.1:8787/api/admin/v1/annotation?ref=$AEDE_REF_URL" \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN" \
  -H 'Content-Type: application/json' -d '{"loved":true,"rating":5}'
```

Returns HTTP 200 with the updated `{reference,annotation}`. Wrong field types/unknown fields give `invalid_body`; invalid ranges, null loved, empty notes or invalid tags give `invalid_parameters`. Store conflicts/errors below apply before any write.

## GET /api/me/v1/annotations

Lists the authenticated owner's visible annotations by exact reference, using `offset` and `limit` (maximum 200). Each page includes `annotation_revision`, an opaque fingerprint of the entire visible selection and its values. When assembling several pages, clients check that the revision, total and scan time agree before publishing the complete selection. Older servers omit the fingerprint.

Legacy exact duplicate annotations use the first retained record, matching singular annotation reads. Conflicting artist/release aliases remain stored without becoming separate cards or overriding the canonical annotation.

## GET /api/admin/v1/history

Parameters: `offset`, `limit`; no body. Lists recent listening events newest first.

```sh
curl 'http://127.0.0.1:8787/api/admin/v1/history?limit=20' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN"
```

Returns HTTP 200 with a page; items contain `track,at,ms_played,completed,play_count,last_played`, plus optional `position_ms` for the last consumed source position. Missing positions remain unknown; heard duration must not be used as a resume cursor. Times `at`/`last_played` are Unix seconds; played duration is milliseconds. Counts describe the owner's all-time track total, not just this page. Each owner retains their newest 500 native events; another owner's listening never removes them. Events are ordered by date; equal-date events remain distinct, with the last received first. Per-track counts survive older events dropping from that owner's recent log. The separate `tracks` projection keeps each visible track's edition reference and links principal track credits to their artist references. If there are no principal track credits, it uses the edition artist when available.

For a SQLite catalogue, a standard history page uses a shared data lock and checks exact source references without loading the full graph. Supervised accounts and legacy visits that may need reassociation use the complete catalogue to preserve visibility and matching rules.

The page also includes a `tracks` array with the `track`, `title`, album reference (`release`), album title (`album`) and performer billing (`artist`) for each distinct available track on this page. Unknown fields are null. The track’s main credits take precedence over the album artist. Visits whose tracks are no longer available remain in `items` and are omitted from `tracks`. SQLite reads the credits and editions of the selected rows only. Clients do not need separate track requests when the projection is present.

### HEAD /api/admin/v1/history

Same authenticated page/lock validation without history JSON.

## POST /api/admin/v1/history

No query parameters. JSON fields: required `track` (current track reference), `ms_played` (unsigned integer, max 24 hours = 86400000), `completed` (boolean); optional `at` (Unix seconds, defaults to server time, not over one day in the future).

```sh
curl -X POST 'http://127.0.0.1:8787/api/admin/v1/history' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"track":"track:REFERENCE_FROM_RESPONSE","ms_played":180000,"completed":true}'
```

Replace the illustrative track token. Returns HTTP 201 with one event view using the fields above and updated all-time count. This **records an event supplied by the client**; it does not play or verify listening. Every accepted POST increments its count, including delayed events outside the newest retained log. It is not idempotent: repeating a lost submission can double-count. Wrong-kind/malformed track gives 400, absent track 404, duration/date bounds 400. No audio streaming route exists behind this endpoint.

## GET /api/admin/v1/collection

Exactly one nonempty `name` or opaque `id`, no body/pagination. Names match case/accent-insensitively. Collection responses include `id`; see [stable identity and migration](presentation.md#stable-collection-identity). ID selectors also apply to PATCH, DELETE and collection album evaluation. PUT retains its name selector.

```sh
curl --get 'http://127.0.0.1:8787/api/admin/v1/collection' \
  --data-urlencode 'name=Favourites' -H "Authorization: Bearer $AEDE_ADMIN_TOKEN"
```

Returns HTTP 200 `{name,expression,created_at,updated_at}`. Timestamps are Unix seconds. This returns the saved **query expression**, not its current track result. An unknown name gives `404 collection_not_found`.

### HEAD /api/admin/v1/collection

Same name/token validation and status, no collection body.

## PUT /api/admin/v1/collection

Required `name` (1–256 bytes); JSON `{expression:"…"}` with 1–8192 bytes of nonempty expression. The grammar is validated before saving. Existing normalized names are replaced; new names are created. A smart collection evolves as library/personal values change, unlike a static playlist.

```sh
curl -X PUT 'http://127.0.0.1:8787/api/admin/v1/collection?name=Favourites' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN" \
  -H 'Content-Type: application/json' -d '{"expression":"loved"}'
```

Returns HTTP 200 `{name,expression,created_at,updated_at}`. Invalid expression/size gives `400 invalid_parameters`, invalid name `invalid_query`, wrong/unknown body fields `invalid_body`. Personal clauses are allowed in this owner's stored expression; public `/query` still refuses them. Saving does not export M3U or create a playback task.

## PATCH /api/me/v1/collection

Required existing `name` query; JSON `{ "name": "New name" }` changes only that collection’s display name, retaining its expression and creation time. The transitional `/api/admin/v1/collection` route supports the same method for the local owner. Names retain the existing 1–256-byte, case/accent-insensitive matching policy. `collection_rename` advertises this capability. Another collection under the requested name gives `409 collection_exists`; a missing original gives `404 collection_not_found`. Invalid names/body fields are refused. Auditors cannot rename, other owners remain inaccessible and revocation is rechecked under the single writer lock. One atomic personal-store save publishes the new name; no create/delete sequence can leave duplicates or lose the rule on a failed second write.

## DELETE /api/admin/v1/collection

Exactly one `name` or immutable `id`, no body. Deliberately removes that saved collection, leaving music and annotations untouched. Prefer the listed `id` when available: a rename or another collection reusing its former name must not redirect deletion to a different record. A missing ID gives `404 collection_not_found`; there is no fallback to name.

```sh
curl -X DELETE 'http://127.0.0.1:8787/api/admin/v1/collection?name=Favourites' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN"
```

Returns HTTP 204 with no body; missing collection gives `404 collection_not_found`. This is an actual removal, not a preview.

## GET /api/admin/v1/collections

`offset`, `limit`, optional `directory` and `favourites`, no body. The authenticated `/api/me/v1/collections` route accepts the same parameters for the current owner.

```sh
curl 'http://127.0.0.1:8787/api/admin/v1/collections?limit=20' \
  -H "Authorization: Bearer $AEDE_ADMIN_TOKEN"
```

Returns HTTP 200 with a page of collection summaries, including `{name,expression,created_at,updated_at}`. The default listing evaluates the rules on the requested page for durations, counts and preview artwork. With the `collection_directory_v1` capability, `directory=true` returns only the stable `id` and canonical `name` for each entry. It skips evaluating music rules and can use a cold SQLite catalogue, including when the directory contains smart collections. An empty list means no saved collections. Unsupported filters give 400.

The `collection_kind_filter_v1` capability adds optional `kind=smart|manual` to collection listings. The filter applies before pagination and summary evaluation.

`collection_cover_actions_v1` adds the saved `favourite` flag to summaries. An authenticated `PATCH /api/me/v1/collection?id=…` with `{"favourite":true}` sets that flag. Use `favourites=true` to page through the flagged collections. Detailed listing rows also expose `listen_later` when the collection can be selected and all matching tracks can fit within a single account's limit.

A favourites page with no rows after filtering and pagination retains the filtered total without loading a cold SQLite graph. Summary pages containing only manual collections do not read retained external sources.

### HEAD /api/admin/v1/collections

Same authenticated pagination/store validation, without collection JSON.

## Persistent client queues

Subsonic clients can explicitly save one ordered queue per immutable account, independently of native PCM profiles, static playlists and listening history. Its references share backup, relocation and explicit recovery rules. Personal publications use format 5, while versions 1–4 remain readable; older engines cannot read new publications. See [saved client queues](subsonic.md#private-saved-queue) for limits and downgrade compatibility.

## Shared failures and recovery

All these reads/writes obtain the data-folder lock. Another writer gives `409 store_busy`; retry once it finishes. Absent catalog: `503 catalog_unavailable`; unreadable catalog: `500 store_error`; corrupt/unreadable user data: `500 user_unavailable`; unexpected worker failure: `500 personal_failed`. No personal save occurs on those load/validation failures. Preserve damaged stores and backups before recovery instead of resetting data. [Backup operation](../operating.md#backups-and-recovery) covers safe recovery.

The native `Play` journal and the separate Subsonic `Scrobble` journal each retain up to 500 events per owner. Their independent global capacity is 128,000 events per journal (500 × the account capacity of 256). `user.json` input and its indented serialized representation are limited to 64 MiB, including escaping and whitespace. Load/import and save refuse an exceeded bound; they do not trim another owner's records or replace the existing file. HTTP load failures use `user_unavailable`, and publication failures use `store_error`. These are storage budgets, not a bound on total process memory: the parsed store, domain values and JSON representation also occupy memory. No format change or automatic migration is performed; counts are retained and previously discarded events cannot be reconstructed.

Static playlists have no native `/api/me/v1` route yet, but the [Subsonic/OpenSubsonic adapter](subsonic.md) reads and writes private ordered playlists in the same personal store. That adapter also serves catalogued JPEG/PNG sidecar artwork and original audio, and records client-declared scrobbles separately from `Play` events: no played duration or completion is invented. Both kinds contribute to all-time track counts; the native history page lists `Play` events only. An ephemeral, owner-private now-playing declaration does not increment counts or create history.

Additional account-private routes are documented below. Administrative operations have separate [job](jobs.md) and [library administration](library-tools.md) contracts. CLI availability alone does not establish an HTTP route.

## Repeated private M3U saves

Grouped summaries and repeated saves select the newest matching playlist by its creation timestamp, even after an import appends older records. Private M3U listings and downloads share the read lock with other readers and return `409 store_busy` during an exclusive write.

`m3u_track_visibility_override` advertises the optional boolean `include_hidden` on `POST /api/me/v1/m3u`. Its default is false: the requesting owner’s excluded tracks remain omitted. An explicit true retains all selected tracks, including administrator-requested album/artist folder publication. It never changes annotations, playback expansion or an already retained playlist. Null and incorrect types remain invalid. Original-copy plans independently expose `omit_hidden`; an explicit copy override uses false for planning and per-original retrieval rather than clearing exclusions.

The M3U summary endpoint groups historical saves only when owner, exact name and ordered track references all agree. It exposes the newest matching playlist ID and a `duplicates` count; different names, orders, repeated track occurrences or owners remain distinct. All existing records and export files remain stored. Repeated publication already reuses an identical selection and recreates a missing export; the list view does not silently delete history. The `grouped_m3u_exports` capability advertises these summary semantics.

`GET /api/me/v1/m3u` accepts `offset`, `limit` and optional `q`. Search normalizes names using the existing case/accent-insensitive catalog matching and filters all of the authenticated owner's grouped summaries before pagination. `q` must be nonblank and fit within 2048 UTF-8 bytes. A search containing only symbols or punctuation uses literal spelling for both private names and shared paths. Support for this search parameter is advertised by `library_m3u_files`; clients talking to older servers must omit it. The album selector `ref` belongs only to `/api/me/v1/m3u-files`; private summary GET/HEAD requests refuse it, including an empty value.

For accounts without parental supervision, SQLite summaries without artwork use the saved playlists and catalogue scan date without loading the complete graph. Private M3U rendering refuses missing or ambiguous saved tracks with `409 playlist_changed`.

Explicit selection reads `GET /api/me/v1/m3u/{id}/playback` and `GET /api/me/v1/m3u-files/{id}/playback` also use [bounded playback admission](playback.md): a FIFO wait of at most two seconds for a reserved playback-preparation worker, queued-request cancellation and current authority checks before publication. They do not start audio or rewrite a playlist.

The optional `m3u_artwork_v1` capability adds `artwork=true` to both summary routes. Such pages are limited to 50 rows (larger requested limits give `400 invalid_query`); omitting the option retains metadata-only file listing. Proven rows add `artwork:{albums:["release:…",…],album_count:N}`: at most four distinct current editions, in first-occurrence order, plus the full distinct count. A partial album and a complete album use the same edition identity; repeated tracks do not create extra covers. All entries must resolve uniquely through the shared catalogue selection index and have an album. Unknown/ambiguous paths, URLs, empty selections, invalid text, unavailable files or a refused optional inspection leave artwork absent rather than guessing from the M3U name/folder. Private summaries resolve only their authenticated owner's retained exact track references. The projection does not start playback, read audio, follow declared entry paths/URLs or fetch external covers. Shared-file artwork reuses the current metadata inventory, without walking the roots a second time. It uses the protected file reader and bounds cumulative inspected content to 16 MiB and three seconds, independently of the initial traversal limits. A blocked OS read remains non-interruptible. Optional projection failure leaves the inventory and its genuine root/directory diagnostics intact. Existing scope, alias, scan and session publication checks still apply.

## M3U files already present in watched roots

The `library_m3u_files` capability advertises two additive, authenticated, read-only routes. They expose shared library files, separately from retained private exports; no playlist is imported into `user.json` or rewritten. An account session, including an auditor, may read them. An administrative token alone does not authorize `/api/me/v1`.

The private publication subtree `data_dir/playlists` is always implicitly excluded from both file listing and detail, independently of configured exclusions, even when a watched root encompasses the data folder. A path-derived file identity cannot bypass this boundary. Existing `/api/me/v1/m3u` summaries and downloads continue to expose only the authenticated owner's private exports.

| Route | Parameters | Response |
| --- | --- | --- |
| `GET /api/me/v1/m3u-files` | `offset`, `limit`, optional `q`; no body | Standard page `{items,total,offset,limit,scanned_at}` plus `unavailable_roots` and `unreadable_directories`. Items are `{id,name,filename,path,track_count:null}`. |
| `GET /api/me/v1/m3u-files/{id}` | No query or body | `{id,name,filename,path,track_count,content}`. |

Pagination defaults to 50 items and permits 1–200. Search has the same text validation as private exports, matches the full canonical path (including the filename), and occurs before pagination. Files sort by canonical path, independent of filesystem enumeration order. Discovery includes every regular `.m3u` or `.m3u8` file, case-insensitively, including folders without catalogued audio. Canonical aliases and overlapping watched roots are deduplicated. Excluded subtrees and child symlink files/directories are omitted; a watched root may itself be a canonicalizable directory alias. Non-UTF-8 playlist paths or paths over 4096 UTF-8 bytes produce an explicit error rather than a lossy or incomplete list.

Listing without `artwork=true` does not open playlist content. Invalid or oversized files are therefore visible and may produce an error when selected. The detail preserves exact UTF-8 text, including BOM, CRLF, whitespace and filename extension. Both shared CLI renderings, extended M3U and `playlist --simple`, are admitted. `track_count` counts nonempty, noncomment entry lines, including repeated entries and URL lines; it does not assert that those entries are playable. Playlist entry paths, directives and URLs never cause filesystem resolution, audio reads or network requests. Binary/control-character content other than tab/CR/LF is refused. Legacy files in other encodings are listed but require an explicit user conversion outside this API before their content can be read.

On SQLite, metadata-only listing and file detail use the stored roots and exclusions without populating the server's full catalogue cache. Optional artwork uses the catalogue when available. A file above the individual 8 MiB limit is skipped before it consumes the shared artwork read budget, so other playlists on the page can still show their covers.

A read whose byte count differs from the opened file's size is refused as a changed playlist, even when the returned text is valid UTF-8. Carriage returns are accepted as part of CRLF line endings. A bare carriage return makes the playlist invalid.

Traversal is bounded to 10,000 playlist files, 250,000 filesystem entries, depth 64 and a cooperative three-second inspection deadline. A limit refuses the response instead of publishing a partial successful total. Missing roots and inaccessible directory operations/entries increment the two diagnostic counts, so a successful page may explicitly describe an incomplete accessible subset. Detail input is limited to 8 MiB and 4096 entry lines; serialized JSON is limited to 16 MiB, including escaping. Blocking inspections use the existing bounded worker slots and retain their slot after client disconnection. The deadline cannot interrupt an already blocked filesystem syscall, including a network filesystem operation.

Additive `issues` carries at most 32 distinct affected permitted paths in deterministic order, with `path` (lossless UTF-8 up to 4096 bytes, otherwise null), `kind` (`root_unavailable` or `path_unreadable`) and `reason` (`permission_denied` only when reported by the OS, otherwise `unavailable`). Aggregate root/directory-entry counts remain complete even when details are deduplicated or bounded. Excluded paths are never added to these details; errors while enumerating an unidentified child name the enclosing directory. Clients must not infer permission denial or fabricate paths when an older server provides counters only.

The `m3u-file-` identity followed by 64 lowercase hexadecimal characters is a deterministic path selector, not an authorization token. A detail request rediscovers its identity under the current watched roots and exclusions, refusing ambiguous identities. Rename/move may change the identity. Session revocation and catalog roots/exclusions/scan version are rechecked before publication; root aliases and selected path/file metadata are also checked around reads. These checks detect ordinary replacement and scope changes but are not descriptor-relative filesystem confinement: a hostile concurrent rename/symlink exchange remains subject to TOCTOU limits. Unix descriptor checks include device/inode; on other platforms size/type/modification checks provide weaker replacement detection. No stronger Windows race guarantee is implied.

Malformed identities or unsupported parameters give `400 invalid_query`; a file absent from current permitted roots gives `404 m3u_file_not_found`; detected replacements/scope changes give `409 m3u_files_changed`; traversal/content/entry/response limits give `413 m3u_files_too_large`; unsupported paths or text give `422 m3u_path_invalid` / `m3u_text_invalid`; unavailable reads and elapsed inspection deadlines give `503 m3u_file_unavailable` / `m3u_files_timeout`. Existing personal-worker saturation and session errors also apply. Refresh or retry remains explicit; errors never rewrite source files or private stores.

## Account presentation preferences and atmospheres

Retrying a patch with the same values returns the current preference snapshot without republishing the personal store.

A preference write waits up to two seconds when another writer holds the personal store lock. If the lock stays busy, the response is `409 store_busy` and the client can retry.

A preference patch rejects duplicate JSON keys at every level, including inside objects and arrays within a preference value.

`GET /api/me/v1/preferences` accepts no body and returns `{values:{key:JSON-value}}` for the authenticated owner. `PATCH` accepts `{values:{...}}`, merging only supplied keys rather than replacing other settings. Keys use the `phemios.` namespace (128 ASCII bytes, alphanumeric plus `._:-`), values are valid JSON up to 8192 bytes, and each owner retains at most 64 application entries, within an installation-wide budget of 8192 preferences. Invalid, duplicate or oversized preferences are refused before replacing the personal store. A patch contains 1–32 entries. Auditors can read only. These operations require no scanned catalog, recheck the principal under the store lock, preserve unrelated annotations/owners and refuse corrupt stores. Optional `client_preferences` in `user.json` remains compatible with older stores. The `account_preferences` capability advertises this contract; credentials and installation roots do not belong in it. A client can retain its prepared raster avatar inside its bounded Home JSON document (`phemios.home.v1`), using the same private preference persistence rather than a separate upload route. HTTP write, on-disk content, read after server restart and exclusion from another owner’s response are covered with a near-budget synthetic avatar.

`GET /api/me/v1/moods` returns `{moods:[{rule,count}],items,total,offset,scanned_at,selection_revision}`. Optional `mood` selects one rule; `offset`/`limit` use ordinary personal pagination (maximum 200). A client can supply the captured 16-character lowercase hexadecimal `revision` on later pages and playback reads with the same audio mode. A changed selection returns HTTP 409 with `selection_changed`, even if the track count and scan timestamp match. `PUT` accepts `{id,name,tags,genres}` to create or override one owner-private rule. Up to 32 custom rules are retained, each with at most 32 exact normalized tags and 32 genres; the combined stored JSON is bounded to 8192 bytes. Unknown rule IDs on reads, empty criteria and malformed rules are refused. Starter rules are transparent listening suggestions.

When a rule comes from the generic `phemios.moods` preference document, the mood read applies the editor's case, accent and punctuation normalization to match its criteria. Existing punctuation-only criteria remain inert. The preferences route retains and returns the original JSON.

Mood reads accept their selectors in the URL query only and refuse a request body.

The `aede-moods` crate matches explicit tag/genre evidence. A track inherits its own annotations, its album's annotations and the principal album artist's annotations; guest credits and other owners are excluded. A recognized personal tag on the track overrides recognized tags inherited from the album and principal artist; the album overrides the artist. The vocabulary includes the owner's custom and overridden rules. Unrelated tags do not suppress fallback. When a recognized personal tag exists, catalog genres do not select contradictory atmospheres; otherwise exact genres remain the fallback. Use the track's genres when present, then the album's, then the principal artist's. This keeps genres aggregated from other tracks on a mixed album from overriding a track's own metadata. Starter rules use genre suggestions such as trip-hop for Relaxation, video game music for Focus and dance-pop for Party. Explicit owner overrides retain their stored criteria. Each result includes `{reason:{tag,genre,scope}}`, where `scope` is `track`, `album`, `artist` or `genre`, and the existing playback-selection fields; only visible rows are expanded. Results prioritize that evidence scope before pagination, retaining chronological release/track order within equal scopes. Scope is an evidence level, not a confidence or emotion score. Rules are stored as owner-private `phemios.moods` preferences; ordinary reads do not contact providers, decode audio or run FlacCompagnon. `mood_rules` advertises the routes.

## Owner-scoped advanced search and queue publication

`GET /api/me/v1/search` accepts `expression` (at most 8192 bytes), `offset` and `limit` (1–200). It evaluates the same grammar as saved collections against the current authenticated owner's annotations, under the catalog/user lock, and returns the standard lightweight track page. Auditors can read it; no other owner selector is admitted. Status advertises `advanced_search`. Technical clauses add `bitdepth` and `channels`; absent declared values remain unknown. `ref:=track:…` identifies a stable track and can retain a selected queue's membership in a collection. Query collection results remain dynamic and do not retain playlist order or repeated occurrences.

`personal_selection_sort_v1` adds optional `sort=title`, `title-`, `annotation_created` and `annotation_created-` to expression searches. Sorting applies to the complete matched tracks before pagination. Dates refer to the authenticated owner's first retained track annotation. Missing dates stay last and ties retain catalogue order. A sort parameter is unavailable for a saved collection identity. Resolved annotation responses also carry the catalogue's `catalogue_title` for ordering tagged targets without opening each entity. An explicit sort keeps these catalogue ties even when a browse expression requests reverse order. Without an explicit sort, the expression retains its own ordering.

Newer engines include `result_revision`, an opaque 16-character lowercase hexadecimal string for the complete ordered track references. Compare it with `scanned_at` before combining pages from the same search. An annotation edit or replacement track can change this revision while the catalogue timestamp and match count stay the same. Older engines can omit `result_revision`.

Advanced and global searches can run alongside other readers. An exclusive data-folder writer returns `409 store_busy`.

`POST /api/me/v1/m3u` additionally accepts `{name,tracks:["track:…",…]}` instead of `release`. Exactly one selector is required. The nonempty ordered list is bounded at 4096 occurrences and by the existing 16 KiB body limit. Repeated tracks remain repeated; unknown tracks and mixed selectors are refused. Folder-sidecar publication still requires a release and administrator authorization. Status advertises `queue_m3u`.

## Global search


Capability `global_search_v1` advertises authenticated `GET /api/me/v1/global-search?q=…&kind=all&offset=0&limit=8`. It accepts literal text of 1–512 UTF-8 bytes without control characters, `kind` in `all/artists/albums/tracks/collections`, limit 1–50 and offset 0–1,000,000. Unknown query keys and nonempty bodies are refused. The current account, parental catalogue projection and ordinary bounded inspection admission apply; reads fetch no enrichment, audio or external provider data.

With `global_search_spelling_v1`, request `approximate=true` to suggest similar artist names, album titles or track titles only if all requested groups are empty before pagination. The response retains `q` and flags suggested results with `approximate: true`. Each group contains up to 50 suggestions before pagination. `collection_expressions` is then empty. Rules, collection names and canonical music entities always use literal matching.

The response is `{q,kind,scanned_at,catalog_revision,groups:{kind:{items,total,offset,limit}}}`. `all` includes each of the four groups, even when empty. Music items carry `{reference,title,detail,release}` using exact catalogue references; a nullable release supplies optional artwork. Collection items carry `{id,title,detail:"",release:null}` and belong only to the authenticated owner. Matching and deterministic ordering live in `aede-core`; punctuation is text, not a query expression. Artist search retains local names, sort names and aliases alongside administrator-supplied display names. Its saved Artists search rule expands the same matching artists into their complete principal albums. The catalogue revision identifies the current process projection, not a new persistent catalogue format. See [transverse search](../design/transverse-search.md).

The additive `music_search_v1` capability admits `works`, `recordings` and `release_groups` as individual kinds. Only `kind=all` accepts `music`. Pass `music=true` to include the three musical groups alongside the four legacy groups. Works can include trusted retained work and movement identities. Recordings also match exact identifiers and ISRC. Each musical result supplies a nullable exact local edition reference for artwork, preferring an already known cover. The parental catalogue scope applies before this projection.

Work search combines case variants of the same MusicBrainz UUID. Trusted titles can match the work, and the result includes all its known performances. Ambiguous release groups and works whose cards lack enough evidence to resolve the ambiguity are omitted.

Works and parent works known through trusted evidence can appear without a local performance. They contribute no tracks or cover edition when the library holds only the observation and has no linked performance or movement.

`kind=collections` ranks only the authenticated owner's saved collection names and remains usable if the stored music sources are unreadable.

For these individual musical kinds, `collection_expressions.tracks` contains an opaque dynamic `browse-v1:` rule with `result=works|recordings|release_groups`. The existing key remains `tracks` because a collection contains local tracks, not abstract entities. The core shares the entity matcher between search and collection evaluation: works expand linked recordings (including trusted parent/movement links), recordings expand their local occurrences, and release groups expand their local editions. The rule covers every matching entity, independently of the displayed page, without title guesses, invented work identities or client-side expansion. An entity with no local playable occurrences contributes no tracks. Legacy All responses retain the original four collection-expression keys and matching semantics. When `kind=all&music=true` includes canonical music groups, its All rule uses `result=music` to include their linked local tracks as well, without duplicates. Collection-name-only searches do not offer unrelated literal music rules.

## Opaque achievements

`GET /api/me/v1/achievements` projects the current account's progress. `POST` with `{}` retains newly unlocked entries; `{ "advanced_search": true }` declares a successful client search action. Auditors may only read. `private_achievements` advertises support. Locked entries contain only an anonymous slot and null date; definitions remain engine-only. Unlock dates are monotonic and use retained private evidence, including confirmed completed visits. Reserved engine state is excluded from `/api/me/v1/preferences` and does not consume its 64 application entries. Achievement GET/HEAD projections require no free preference slot. Persisting a new engine record still requires capacity within the shared 8192-entry preference table and the personal-store byte limit. An update exceeding the reserved record’s size or entry-count limit refuses publication and preserves the readable state. Unreadable records are retained; optional projection failure cannot reject a valid annotation or history write. Local and remote accounts have independent progress.


Collection list windows also include `duration_ms` when every matching track has a known duration. The same evaluation now supplies optional `track_count`, `album_count` and `release_refs` (up to four distinct exact editions) for cover mosaics. Only the requested page is evaluated, using the authenticated owner's rule and the same locked catalogue; no client-side rule matcher or second evaluation is needed. Unknown durations and arithmetic overflow omit duration alone; invalid legacy rules omit the summary. A known empty selection has zero counts/duration and no covers. No source files or annotations are changed.


### Opt-in audio features for atmospheres

If the owner has no recognized annotation for a track, its retained `mood` metadata can supply an exact rule label before genre matching. Repeated values and semicolon-separated labels are recognized. These matches use the existing `track` tag reason. The embedded labels are excluded from personal acoustic training.

Capability `mood_audio_features` accepts `audio=true` on mood reads. It adds shared descriptor coverage, four immutable measured recipes, current-owner exemplar proximity and starter suggestions based on cached tempo, pulse regularity and timbre. The starter suggestions follow tag and genre evidence and report estimated BPM or spectral centre in Hz. A user override uses its own criteria. The revision then covers the acoustic evidence as well. Reads may warm a bounded on-disk descriptor cache but never decode audio. See [cooperative acoustic discovery](../design/audio-features.md).

The measured recipe IDs `@aede/audio/slow`, `@aede/audio/fast`, `@aede/audio/dark` and `@aede/audio/bright` belong to the engine. Personal rule PUTs and `phemios.moods` preference patches refuse collisions before saving any changes. Ordinary custom IDs and semantic preset overrides remain supported. Previously stored conflicting rules remain available unchanged in raw preferences; mood reads exclude their personal criteria and report their IDs in the optional `reserved_rule_ids` array. The measured recipes remain available with `audio=true`. Repair is an explicit preference patch that removes or renames the conflicting rules; reads never rewrite them.

Authenticated administrators with `mood_audio_extraction` may explicitly POST `/api/admin/v1/mood-features` with `{force:false}`. The native `mood_features` task reports `{phase,done,total,analyzed,reused,failed}` in the existing authenticated task read/list response. One extraction is admitted at a time; Stop uses the ordinary empty-body cancellation route. Completed records survive interruption. HTTPS exposes this administrative route only to a named administrator session. The first profile has an explicit 16,384-file catalog budget.

Authenticated POST `/api/me/v1/background-priority` accepts `{client:<UUID>,active:<boolean>}` to renew/remove an owner-scoped six-second foreground lease, protecting WebKit/external audio while background extraction is active. Eight leases per owner and sixty-four overall are admitted; expired leases are retired. One owner cannot clear another owner's lease. No private classification or personal-store mutation is transmitted.

## Owner-private album listening

`GET /api/me/v1/album-listening?offset=0&limit=200`, advertised by `album_listening`, returns `{total,offset,items:[{reference,completed}]}` for the current catalog editions and the authenticated owner. Standard bounded pagination applies. It accepts no body, owner selector or mutation method; auditors may read their own state. Captured sessions are rechecked before publication. Public catalog responses and caches never contain these personal flags.

With `album_listening_completed_v1`, `completed_only=true` returns only the current editions whose full completion is known, and `total` counts that subset. On ordinary SQLite accounts, this reads tracks carrying completion evidence and preserves each album's full membership without loading the whole catalogue. Older clients retain the unfiltered contract.

An edition is completed when every nonempty catalogued track placement has a completed `Play` event for that owner. Different sessions may contribute. Partial visits, seeking interrupted visits and duration-less scrobbles do not establish completion. Native acknowledgement rules are unchanged; the existing explicit personal-history POST remains a client declaration, not physical-output verification. All-time completed counts survive the owner's 500-event recent-history retention and follow existing backup, merge and explicit reference-relink rules. Resetting that owner's history clears its evidence; already retained trophies remain unlocked.

The optional `completed_count` in `user.json` counters is backward compatible. Missing legacy values recover only retained completed events, bounded by the all-time count; earlier evicted visits cannot be invented. Malformed or contradictory explicit counts refuse the store without replacing it. CLI `albums` and `album` display `◷` beside editions without full-listening evidence for the same legacy local owner used by CLI annotations; machine-readable selections/exports remain unchanged.

When legacy counters contain repeated rows for one track and owner, album completion uses the first retained counter, as history does. Retained complete visits and current cumulative proofs still count independently.

### Dynamic individual-track filters

The additive `dynamic_browse_tracks` capability accepts a `browse-v1:` expression whose `view` is `tracks`. It uses the existing `mode`, inclusive `years`, title-initial `alphabet`, `includeUnknownYear` and text `query` fields. Optional boolean `reverse` is valid only for this view and reverses the full track selection before paging. Country/genre facets are refused for this view rather than ignored. A track without a release has an unknown release year; a matching track never expands into the rest of its album. Text searches track/release/principal-artist names, local tag keys/values and credited names/roles. Existing collection writes can retain the same expression for the authenticated owner; future matching tracks join on evaluation. Old browse views and stored rules are unchanged.


For browse views that accept `countries`, a `null` entry selects artists of unknown origin. Country strings must be nonempty after trimming.

## Manual collections

`manual_collections_v1` advertises manual membership alongside intelligent rules. See the [UX and shared domain design](../design/manual-collections.md). Existing collection views add `id`, `kind` (`smart` or `manual`), `revision` and `can_restore_rule`; manual views also add `member_count` (including unavailable saved entries) and `radio_count`. Their `expression` is empty: membership remains opaque to clients. Smart expressions retain their existing contract. List duration evaluates the stored definition, including zero for an empty manual set.

- `PUT /api/me/v1/collection?name=Evening` with `{ "kind": "manual", "create_only": true }` creates an empty collection. The existing nonempty `expression` body, with omitted kind or `kind: "smart"`, creates an intelligent rule. Reserved manual documents are refused as smart input.
- `PATCH /api/me/v1/collection?id=COLLECTION_ID` with `{ "action": "freeze", "revision": "CURRENT_REVISION" }` snapshots every matching track and retains the original rule. `action: "automatic"` restores that rule; it is refused when none exists. Clients must explain that restoring discards manual adjustments.
- The same PATCH with `action: "add"` or `"remove"` and `references: ["track:…", "release:…"]` edits manual content. Album additions expand only the currently admitted tracks. Removal can address an unavailable saved track. The operation validates all references and limits before one atomic save; partial additions are never published.
- `GET /api/me/v1/collection/members?id=COLLECTION_ID&offset=0&limit=50` returns `{id,revision,total,offset,limit,items}`. Each item contains `reference`, nullable `title`, `detail` and `available`. Missing saved tracks remain removable. Standard bounded pagination applies.
- `GET /api/me/v1/search?collection_id=COLLECTION_ID&revision=CURRENT_REVISION&offset=0&limit=50` returns the standard exact track page. It cannot be combined with `expression`. A missing/changed revision fails rather than mixing selections between pages. Legacy expression searches remain available.

Resolving the saved tracks of a manual collection through the search route does not require the external source store.

Selectors remain owner-scoped, including the local compatibility route. IDs survive freeze, rename and restoration; deletion/recreation never adopts the old identity. Stale content writes/searches return `409 collection_changed`; another owner's ID is unavailable. Auditors cannot mutate. The complete definition allows at most 4096 tracks and 512 KiB, with 4096 references per edit (at most 128 album selectors) and an 8192-byte retained rule. This collection PATCH accepts up to 512 KiB of JSON, allowing one atomic edit of a resolved selection; other personal writes retain the 16 KiB limit. No source audio/tag is changed.


### Radio snapshots in manual collections

`kind=radio` reads the saved station snapshots independently of the catalogue. Explicit member edits, restoring a retained rule and projecting the albums of a manual collection work independently of the retained source claims. Freezing an intelligent rule still evaluates it with the current source evidence.

`manual_collection_radios_v1` extends an explicit add/remove PATCH with an optional `radios` array. Each snapshot contains `uuid`, `name`, `country`, optional `countryCode`, `tags`, `codec`, `bitrate` and optional `image`. Stream URLs and credentials are never stored. Music references and snapshots are validated and saved together under the same owner/revision lock. Identity is the Radio Browser UUID; duplicate adds are idempotent. The total budget is 4096 music/radio members and 512 KiB. Restoring an intelligent rule discards manual radio additions along with other manual changes. UUID identity ignores ASCII case. An equivalent unchanged add keeps the stored spelling and revision. Older documents with multiple case variants remain readable without automatic merging; adding that ambiguous identity is refused, while an explicit removal by snapshot or `radio:UUID` removes every retained variant of that station.

Member pages include music first, then radios in stable identity order. Music rows optionally expose `release` for current-edition artwork. Radio rows expose `reference: "radio:UUID"` and a `radio` snapshot. Optional `kind=radio` filters before pagination; revisions remain mandatory when assembling a complete playback selection. The existing private search route remains a musical projection. Consumers must read the filtered radio pages too for mixed playback. File copies, CLI collection playback and M3U exports explicitly refuse a mixed manual definition rather than silently omitting its stations. Existing music-only documents retain their previous encoding; older engines refuse an unknown radios field, and clients must require the capability before writing it.

For ordinary accounts on SQLite, musical member pages read only the requested tracks and their releases. The manual album projection reads exact saved music references. Supervised accounts use the permitted catalogue projection for musical members and albums. An unavailable saved track remains in the member page and can be removed explicitly.

### Atomic frozen creation and rule editing

`collection_rule_edit_v1` adds `freeze: true` to smart-rule creation. `PUT /api/me/v1/collection?name=Evening` with `{ "expression": "genre:Jazz", "freeze": true, "create_only": true }` evaluates the rule with the owner's annotations/sources under the writer lock and creates one manual definition retaining that rule. An empty result stays empty. Invalid/oversized evaluation and name collisions leave no intermediate collection. `freeze` cannot be combined with `kind: "manual"`.

`collection_freeze_count_v1` accepts an optional `expected_track_count` from 0 to 4096 with `freeze: true`. Aède checks the count under the same writer lock before publication. A mismatch returns `409 collection_selection_changed` and leaves the personal store intact. A client freezing a rule made of exact track references can use this guard to reject a selection with missing tracks.

`PATCH /api/me/v1/collection?id=COLLECTION_ID` also accepts `{ "name": "New name", "expression": "loved", "revision": "CURRENT_REVISION" }`. Name and rule change together while ID/creation time remain intact. Omit `expression` for a revision-bound name-only edit, including manual collections. An expression replacement is refused for manual membership: restore its rule explicitly first. Invalid rules, collisions, stale revisions and foreign ownership cannot publish a partial rename. Legacy `{name}` renaming remains supported. Revisions now cover both name and definition; a rename retires previously captured content writes and paged selections.


## Visual rule editing

`query_editor_v1` advertises `POST /api/me/v1/search/editor`. A current authenticated owner (including an auditor) may send exactly `{ "expression": "genre:Jazz" }` or `{ "document": { "version": 1, "root": … } }`, with no query parameters. This read-only operation uses the shared catalog-query parser and writes no collection. It returns `expression`, a versioned `document`, canonical `fields` with their valid `operators`, and `browse_views`.

Document nodes retain `and`/`or` children, `not` child, `term` field/operator and string value (or low/high bounds), and complete root `browse` filters. Numeric duration values are seconds, matching the query grammar. The codec refuses manual membership, unknown fields, unsupported versions, ambiguous edits and nested navigation rules instead of dropping conditions. Documents are bounded to 64 KiB, 256 conditions and 32 condition levels; the compiled rule retains the 8192-byte query limit and ordinary HTTP body limits still apply. A client updates the same collection using the existing revision-bound name/rule PATCH; inspecting or compiling never creates, freezes or replaces a saved collection.

The existing `all` node remains valid inside boolean groups, negation and browse criteria as well as at the document root. Its compiled quoted-empty predicate preserves the document and its selection; negating it selects no tracks. Empty groups and malformed scoped conditions remain errors.

The editor codec reads no catalogue, conclusions, source assertions or user data. It remains available before the first scan and keeps a cold SQLite graph unloaded, even when those unrelated stores are unreadable. Current account and parental-policy admission still apply.

## Track visibility during album playback

The `album_track_visibility` capability advertises `album_hidden` on track annotations and `GET /api/me/v1/presentation/playback`. Omitted false flags may be absent from responses. `PUT /api/me/v1/annotation?ref=track:...` accepts `{"album_hidden":true}` or `false`; null and non-track targets are refused. Writes require a mutable current account; reads remain private and use `Cache-Control: no-store`.

With `album_video_visibility_v1`, the album video list supplies a stable `selection_key` per clip. PUT a `video_exclusion` object containing that key as `id` and a boolean `hidden` on the release annotation. Each write toggles only that clip for the active account. The response lists the retained keys in `excluded_videos` when nonempty. The streaming `id` still identifies the current file contents.

The additive `album_track_visibility_query` capability advertises `track.album_hidden:true` through the existing owner-private, paged `GET /api/me/v1/search`. This exact track predicate never inherits an album or artist annotation. False (including an absent legacy flag) selects included tracks. The public catalogue query API refuses this personal field. Re-inclusion uses the same annotation PUT; no second omission store is created.

Private playback expansion accepts `ref` (album, artist, label or explicit track) and optionally `track` for an explicit track within the selected album. Aède preserves original album positions while omitting hidden tracks. Explicit track selection always remains available. Album-to-private-M3U exports follow the same policy; explicit list contents retain their stored occurrences. Explicit administrative album/artist-folder publication applies the requesting owner’s omissions to both generated files; existing files change only when publication is requested. See [personal annotations](../design/annotations.md#personal-track-omissions-from-albums).

Explicit private playback expansion waits up to two seconds for a short store writer after its bounded reserved playback-preparation admission, reusing the history/profile lock primitive. The catalogue and personal data are still loaded under the same lock. Owner admission is checked before work and after the wait/read; shutdown is rechecked before publication. Exhaustion returns `personal_busy`, while unreadable storage remains a distinct error and is preserved. Ordinary personal mutations retain their existing immediate conflict policy.

The additive `album_disc_playback` capability permits an optional `disc` unsigned integer on this same private expansion for a release only. Positive values select that source disc; `0` selects absent/zero disc numbers. A nonexistent disc is refused, and an optional explicit `track` must belong to that disc. Original positions/order, owner omissions and explicit-row exceptions remain unchanged. A client must require this capability before asking an older engine to narrow playback, rather than silently playing the entire album.


## Personal album DSP bindings

`album_dsp_profiles` advertises the optional release annotation fields `album_dsp` (canonical document string) and `album_dsp_revision` (content revision). Both are omitted without a binding. Account login also includes the additive boolean `album_dsp_profiles` so native playback can retain capability intent without per-track discovery requests. Older clients ignore it; clients of older servers treat its absence as unsupported.

Use the existing private annotation GET/PUT, with `album_dsp` and `expected_album_dsp` together. An initial association uses `expected_album_dsp: null`; replacement or removal echoes the last read revision. Invalid fields/controls or a non-release target are refused. Auditors remain read-only. Other annotation fields are preserved, and their edits preserve this binding. See [the shared correction contract](../design/annotations.md#personal-album-dsp-corrections).

## Library folder browser

A relative configured data directory, such as `--data=./data`, retains the same browsing and companion-export behavior as its absolute path. Private directory and playlist exclusions still apply.

The `library_folders_v1` capability provides authenticated, read-only metadata under current watched roots. `GET /api/me/v1/folders` returns `{roots:[{id,rootId,name}]}`. Add `id` and optional revision-bound `cursor` for `{location:{id,rootId,name,trail},entries,revision,nextCursor}`. Add `id` and `resolve=true` to explicitly resolve a current selector to `{id,path,root,directory}` for copy-location or a separately admitted local OS action. With `library_track_location_v1`, `ref=TRACK` alone returns `{id,directory}` for the file of that catalogue track, without its path; a file that moved or is not mounted returns `404 library_file_missing`. Selectors are opaque path selectors, not authorization tokens. Unknown query fields and nonempty GET bodies are refused.

Every extension eligible for scanning receives the `audio` display kind, including alternate extensions such as `.oga`, `.m4b` and `.aifc`. Browsing does not open these files or establish whether they contain playable audio.

`POST /api/me/v1/folders/playback` accepts `{ids:[...]}` (1–200 entries within the existing personal body bound) and returns the canonical playback selection `{items,scanned_at}`. Selection uses currently indexed tracks only, deduplicates overlapping directories, retains selected-entry order and sorts each directory by catalogue filename. The shared album-omission policy applies to directory expansion; an explicitly selected file remains explicit playback. A selection exceeding 4096 tracks is refused rather than truncated. No decoder or file content is read while browsing. This explicit preparation uses the FIFO Play admission wait of at most two seconds; shutdown or revocation while queued cannot publish a selection.

Directory playback skips excluded tracks before checking their source files. A catalogued path uses the most specific matching watched root, including a nested alias explicitly configured as its own root. Folder and private M3U playback preparation share the data reader lock.

Child symlinks are visible but never followed. Current exclusions and Aède's complete private data directory are inaccessible, including under encompassing watched roots. Root aliases, session authority and catalogue generation are rechecked before publication; supervised accounts cannot use these filesystem routes. Listing is bounded to 20,000 immediate children and a cooperative three-second budget, with 200-entry revision-bound pages. Unknown sizes/timestamps are omitted. A denied child-directory read is marked `readable:false` in its parent; a later operating-system permission refusal returns HTTP 403 with code `library_folder_denied`, independently of account authentication and temporary unavailability. File access remains subject to filesystem errors and metadata-based TOCTOU limits; blocked filesystem syscalls are not forcibly interrupted. The server never executes an OS Open/Reveal operation and never treats a client-supplied path as authority.


### Library file content

`library_folder_content_v1` announces `GET /api/me/v1/folders/content?id=SELECTOR&offset=0`. Responses contain `{id,name,size,revision,offset,bytes,nextOffset}` with at most 64 KiB of exact original bytes. Subsequent offsets require the returned `revision`. A metadata/identity change refuses further chunks; this revision is not a cryptographic content digest. Empty files have an empty byte array and null nextOffset. The same authenticated roots, exclusions, private-data and supervised-account restrictions apply as for enumeration. Only regular files are read; no child link is followed. Browsing alone does not fetch content. Selecting an eligible file with preview enabled explicitly requests its preview. Aède never executes the file or embeds its text as HTML.


## Owner-private Home statistics

`GET /api/me/v1/home-statistics`, advertised by `home_statistics_v1` and additive `home_statistics_v2`, exposes bounded top albums/tracks/artists/genres, last and cumulatively completed albums, an owner-private inventory, seven civil-day buckets and distinct external-listening declarations. Unknown lifetime evidence remains null or a labelled lower bound; recent retained events never become an invented all-time duration. See [the shared Home statistics contract](../design/home-statistics.md) for request limits, IANA timezone/DST behavior, scopes, JSON fields and compatible cumulative evidence.

`POST /api/me/v1/external-listening` (`external_listening_v1`) accepts an authenticated user's monotone radio/podcast session declarations separately from music history. It has no owner selector; retries cannot add the same duration twice. A retry without new evidence leaves the store untouched. A delayed report can fill missing labels on a retained visit without changing its duration. See [the bounded update contract](../design/home-statistics.md#external-listening-update) for payload, roles, expiry and retention limits.

When the server advertises `radio_history_v1`, `GET /api/me/v1/history?radio=true` also returns radio visits in chronological page order (newest first). Each radio item identifies the station, visit and up to 32 broadcast labels. Up to 500 visits are retained per account. Clearing history removes these visits while preserving cumulative listening statistics.

The `podcast_history_v1` capability adds `podcast=true` to the same history route. A single row groups the retained labelled visits by hashed feed identity, with its latest visit date, retained time and distinct episode titles ordered by latest listen. The client sends one episode title in `broadcasts`. A retained visit appears once its episode title is known. Radio visits and episodes within a feed recorded in the same second use the journal order, newest first. Feed URLs remain private. When a supervised policy blocks particular podcasts, the history projection is omitted because the stored hash cannot be reliably matched to every equivalent URL.

`video_history_v1` adds `video=true` to the history route and accepts `kind: "video"` on the authenticated external-listening route. The client sends a SHA-256 identity for the video and a cumulative viewing duration. Each visit is returned with its title and opaque visit ID under `video`. These visits are private to the account and excluded from audio listening totals. The projection is omitted when a supervised account has artist restrictions. With `video_history_metadata_v1`, a video report can also include its album and artist. History returns these optional labels inside `video`. Earlier visits to the same clip can recover the labels when the account plays it again.

`GET /api/me/v1/radio-note?station=UUID` (`radio_note_v1`) returns `{"note":""}` if the authenticated owner has no text for that Radio Browser station. `PUT` on the same route accepts `{"expected":"previous note","note":"new note"}`. A blank note removes the record. An incompatible edit returns `409 radio_note_changed`; reissuing a write after the same text has already been saved is harmless. The route admits at most 2,000 characters per note and 256 notes per account. Auditors can only read. Notes use the existing private user store and are included in engine backups. The route neither loads the catalogue nor contacts Radio Browser.

The character limit applies to the new note. An old note above that limit can be shortened or cleared by sending its exact text in `expected`.

## Account-private Listen later

`GET`/`POST /api/me/v1/listen-later` (`listen_later_v1`) share idempotent track/edition selections, principal and performing artist expansion, and since-addition source-coverage retirement. Mutations use `{reference,selected}`; auditors can only read, and no owner/query selector is accepted. [The core contract](../design/listen-later.md) specifies payloads, source identity, multi-session evidence, backup and bounds. Clearing the pending list does not hydrate or require a readable catalogue/conclusions store. Indexed lists fall back to complete reconciliation when this owner’s retained track omissions may need reassociation; pending selections themselves keep their exact identity.


With `global_search_browse_v1`, the same route accepts `q=browse-v1:{…}` or `q=aede:<expression>` and `kind=albums|tracks`. Evaluation shares the intelligent collection engine. The album projection lists each matching edition once. A literal search returns `collection_expressions` for All, Albums, Artists and Tracks. The saved rule can include matching tracks, all tracks of matched albums or the principal albums of matched artists. All combines these sets and deduplicates track placements. An existing rule returns its exact expression. Collections remain owned by the connected library.

## Personal relationship annotations

`relation_annotations_v1` advertises authenticated `GET /api/me/v1/relation-annotations?ref=ENTITY&offset=0`. It returns a 50-row page of trusted, non-excluded exact graph edges incident to the focus, including the canonical recording when focused on a track. An edge contains its full 16-hex CLI `id`, type, provenance, endpoints, optional dates and the current owner's `annotation` (`{note,tags}` or null). Inferred summaries without a canonical edge do not acquire a second ID.

`PUT /api/me/v1/relation-annotations?ref=ENTITY&id=ID` accepts `{expected:{note,tags},value:{note,tags}}` and returns `{id,annotation}`. Use `{note:null,tags:[]}` for an absent or cleared annotation. A stale expected value returns 409. The shared catalogue visibility, writer lock and account authorization apply. An auditor can only read. The endpoint reuses CLI annotations and never mutates the graph or requests external information.

Duplicate tags in either `expected` or `value` return `400 invalid_body`.

Unsupervised owners can also omit `ref` to edit or remove one of their own saved annotations by its exact ID, including an annotation whose catalogue link is no longer available. This form cannot create annotations.

`relation_annotation_index_v1` advertises the same GET without `ref`. This returns only the authenticated owner's saved annotations, most recently changed first, with `reference: null`. Each row has an `available` flag for its current graph edge. Unavailable saved edges remain readable for the owner and are omitted under supervision when their visibility cannot be confirmed.

If an exact relation has duplicate saved records, the index and focused view both use the first record. Clearing it returns 409 if that would expose a retained duplicate.

## Artist folder images

`artist_folder_images_v1` advertises authenticated `GET /api/me/v1/folders/artist-images?ref=ARTIST`. The server derives the folders from the artist's principal local editions. It uses the common artist parent only when it is below a watched root and the catalogue does not place another artist's edition there. Otherwise it starts at the artist's own edition folders. The existing folder scope handles exclusions, child symlinks, private data and supervised accounts. The response `{reference,entries,partial}` lists up to 200 opaque image entries using the folder metadata shape. Large images beyond 8 MiB, unavailable directories and traversal bounds can produce a partial result. The existing folder content route reads selected images. Browsing does not fetch external artwork.

## GET /api/me/v1/reattachments

Capability `personal_reattachments_v1` exposes only the authenticated owner's unresolved personal references and reversible decisions. Query `view=waiting|history|candidates`, `offset` (0–1,000,000); pages contain up to 50 rows. Candidate search additionally requires `from` belonging to that owner's waiting inventory and nonempty `q` (maximum 256 bytes). Aède reuses catalogue search and restricts candidates to the same entity kind. Artist-filtered accounts are refused because unresolved identities cannot prove parental visibility.

Lists and previews use a shared read lock. They read their catalogue snapshot under that lock and leave the server's deferred SQLite graph unloaded.

## POST /api/me/v1/reattachments

An account allowed to mutate private data can send `{action:"preview",from,to}` or `{action:"preview_undo",id}`. The reply contains exact endpoints, affected counts and a `revision`. Explicit `{action:"apply",from,to,revision}` or `{action:"undo",id,revision}` uses the existing conflict-checked CLI/core operation under the account writer lock. Changed affected data returns 409; incompatible destinations are never overwritten. Undo is allowed only while the moved records still match the stored snapshot. Other owners, audio files and provider claims are untouched. These revisions are optimistic edit guards, not cryptographic integrity references.

The preview returns the canonical destination and binds the revision to it. An alias that resolves to a different destination requires a fresh preview. An undo preview binds its revision to the exact decision ID, including after a new reattachment of the same records.

Capability `personal_reattachment_forget_v1` adds `{action:"preview_forget",from}` and `{action:"forget",from,revision}`. The preview gives the affected counts and exact owner-bound revision. The confirmed write removes annotations, plays, counts, scrobbles, relation annotations and static playlist entries for that unresolved reference only. It keeps the playlists, their other entries, other accounts' records and audio files.

Capability `personal_reattachment_forget_all_v1` adds `{action:"preview_forget_all"}` and `{action:"forget_all",revision}`. The preview counts the account's entire unresolved inventory, across pages, and reports affected personal records. The write applies the same selective removal under one lock. A changed inventory or changed affected record requires a new preview. An empty preview is informational and cannot be confirmed as a write. Completed reattachment history is retained.

## Preferred playback editions

Conflicting imported choices keep the selector readable: the response returns `preferred:null`, `conflict:true` and the available `items`. Choosing an edition or explicitly clearing the preference repairs that group. Implicit preferred playback remains refused until the conflict is resolved.

With `preferred_album_editions`, `GET /api/me/v1/preferred-edition?ref=release:…` returns the requesting owner's local choices and nullable preferred edition. `PUT` on the same route requires `{"preferred":"release:…"}` or `{"preferred":null}`. The choices follow the canonical group and include unambiguous local CUE variants. Each item can expose its audio format. The existing private playback projection accepts opt-in `preferred=true` for implicit whole-album playback, before applying the selected edition's omissions. Explicit tracks/discs, public projections, collection members, M3Us and exports remain exact. See [the ownership and selection contract](../design/preferred-editions.md).

With `preferred_edition_covers_v1`, `GET /api/me/v1/preferred-edition-covers` returns `{items:[{reference,preferred}]}` for the current account's unambiguous preferred groups. It accepts no body/query, emits direct release aliases only and omits self-aliases, conflicts and unavailable editions. The response is bounded to 16,384 entries and a conservative 16 MiB budget. Supervised requests use the admitted visible graph. These private presentation aliases do not change public exact-edition artwork cache keys, catalogue facts or media selection.

The edition list reports the audio codec of each selected track, including tracks inside disc images. Cover aliases use the lightweight edition index for unsupervised SQLite accounts.


### Folder publication choice

The additive `library_m3u_scope` capability admits `library_scope: "album" | "artist" | "both"` on a library M3U publication. Omission preserves the previous both-folder behavior. Artist-only requires a shared principal-artist folder. The same original track exclusions apply to each destination; explicit inclusion remains independent. Only selected outputs are created or updated; other existing playlists and all audio originals are retained.

An artist playlist skips any catalogued album directory, including an album by a different artist, so the two playlists cannot claim the same destination.

Library publication validates the complete folder plan, output size and known non-regular destinations before saving the private playlist. An unavailable artist-only folder therefore refuses without creating a private export. Publication still rechecks each destination before writing; an independent filesystem failure during multi-file publication is not a cross-file transaction.


Original export plans accept optional `extras: "all"` (default `none`) with capability `export_companions_v1`. Companion selection and portable destination components come from the shared copy planner: non-audio files beside selected tracks and one subdirectory level, without hidden files, symlinks or M3U/M3U8 playlists. Streamed clients may stage a single original, while rewriting a playlist requires the complete selection. Each `extras` row carries an audio `anchor`, opaque folder `id`, precise metadata `revision`, `bytes`, `components` and portable `key`. Revision-bound `/folders/content` reads reuse the current authenticated library roots/exclusions, excluding the private engine data directory. A plan refuses more than 2,048 companions; source changes require a new preview. This revision is not a cryptographic digest.

The companion search skips the engine's private data directory even when it is nested beside selected audio.

A companion keeps its relative location beside the closest selected audio folder, including when a booklet subfolder is itself a watched root. Skipped playlists do not reserve destination names.


## Physical collection

These account-only routes require `physical_collection_v1` in `/api/v1/status`; there is no `/api/admin/v1` alias and no owner selector. Supervised sessions return `403 physical_unavailable`; auditors may read but cannot mutate or retrieve provider covers. Manual inventory does not need a scanned catalogue. Unknown parameters/body fields are refused. See [domain and persistence](../design/physical-collection.md).

### GET /api/me/v1/physical-items

When `q` contains only symbols or punctuation, it matches their literal spelling. For example, `!!!` selects copies matching that artist name.

Without `id`, returns `{items,total,offset,statistics}`. Filters: `q` (artist/title/location/barcode/tags, normalized), `format`, `status` (including `loaned`), exact `barcode`, exact `parent` copy ID; `offset` <= 50,000 and `limit` 1–100 (default 40). Rows are ordered by updated time descending, then stable ID. `statistics` covers the whole owner inventory: copies, roots, loaned, incomplete, valued, and minor-unit `values` by currency. Valuation counts owned/for-sale root objects once; child estimates never inflate a box total. `id` alone returns `{item}` for that owner's exact copy, otherwise 404.

### POST /api/me/v1/physical-items

No query. JSON discriminated by `action`; all operations require the exact 64-lowercase-hex `id` and current `expected` revision (zero for a new copy). Revision conflict returns 409 `physical_invalid`; domain refusal returns 400. Successful writes return `{item:Record}` or `{item:null}` after explicit deletion. Roles and the captured session are rechecked before publication.

- `save`: full editable `item` (artist/title/format/edition/barcode/year/label/catalogue_number/country/matrix/location/notes/tags/status/parent/condition/wear/acquisition/expected/details/musicbrainz/discogs/digital_reference/estimated/asking/sold/sold_at). Missing fields receive domain defaults; title, format and status must be valid. Original photo/loan metadata cannot be injected through this shape. Money uses `{minor,currency}`, never binary decimal amounts. The optional digital link is an exact `release:` reference.
- `delete`: refuses children and related outstanding loans; never cascades.
- `lend`: `loan` with borrower, optional contact, started/due ISO dates, returned=null and notes. The engine assigns a group and loans the current descendants atomically. Overlapping loans are refused.
- `return`: ISO `date`; returns this component/subtree, and closes its parent box loan when every component is returned. Returning the root explicitly acknowledges all remaining components.
- `photo`: `photo` metadata `{id,kind,caption,extension}` and lowercase `hex` original. Only JPEG (`jpg`) and PNG, fully decoded, <=6 MiB each and twenty per copy. Managed originals are immutable and private; client paths and forged provider provenance are refused. Only this endpoint accepts the larger 12 MiB+256 KiB envelope.
- `primary_photo`: `photo` ID to move to the first/main picture.
- `remove_photo`: exact `photo` ID; removes the reference, retaining the recovery original on disk.

Every record includes immutable owner/id, revision, Unix-second created/updated timestamps, editable item, loan history and photo metadata. Parents must exist in the same owner inventory, with no cycles and at most sixteen levels. Composition cannot change while a related loan is outstanding. Saved inventory is capped at 10,000 copies per owner and 50,000 overall.

### GET /api/me/v1/physical-photo

Required `item` and photo `id`; optional thumbnail `size` 1–1600 (default 400). Requires an existing reference in the authenticated owner's record. Returns `{hex,extension}` derived from the managed original; neither a local path nor a public artwork URL is exposed. Missing/foreign references return 404. GET accepts no body.

### POST /api/me/v1/physical-identify

No query. `{barcode}` must pass EAN-8/UPC-A/EAN-13/GTIN-14 check digits. Explicit rate-limited MusicBrainz search returns `{barcode,candidates}` with at most 25 matching release editions, fields `id,title,artist,date,country,label,catalogue_number,formats,source`. Candidates are evidence, not automatic writes; leading zeroes remain strings and equivalent UPC padding may match. Network failure leaves manual entry available.

### POST /api/me/v1/physical-cover

No query. `{id,expected}` retrieves the confirmed copy's MusicBrainz edition cover through Cover Art Archive. A missing edition image (HTTP 404 only) permits the authoritative release-group image as an explicitly labelled album illustration whose pressing must be verified; other provider errors never choose a substitute. After decoding and revision recheck, it adds one immutable main photo with provider URL and credit; it never changes scanned album artwork. Requires mutation role. Missing cover/provider failure does not change the inventory.

Exact MusicBrainz edition responses accept ASCII case variants of the confirmed UUID for cover fallback and Discogs resolution. A different edition remains refused even within the same release group; the stored confirmation and provider identifiers are not rewritten.

### POST /api/me/v1/physical-price

No query. `{id,currency}` supports EUR/USD/GBP/CHF/JPY/CAD/AUD and requires a confirmed positive Discogs release ID on the owned record, or one unambiguous exact release URL relationship from its MusicBrainz edition. A master URL, conflicting links or a title match cannot supply that identity. The explicit lookup does not rewrite the saved pressing. Public marketplace stats return `{source,fetched_at,expires_at,kind:"lowest_asking_price",lowest_price:{value,currency}|null,num_for_sale,attribution}`. The observation is ephemeral, expires within five hours, and never becomes a personal estimate or a completed-sale claim. Malformed provider values are refused. Provider routes return 501 in builds without `fetch` and bounded visible failure when a service is unavailable.

## Account-only backups

The additive `account_backup_v1` capability exposes `GET /api/me/v1/backup?kind=account` and `POST /api/me/v1/backup`. All account roles can export their own records, while auditors have read-only access. An export request has no body. No owner selector is accepted. Archive content comes only from the personal store and managed original photos. Account credentials, parental policies, shared source assertions and other owners' records are excluded. Transfers work independently of the catalogue and conclusions, with normal session and parental admission checks.

An export returns the native-only document wrapper `{filename:"aede-account.json",document}`. The version-one `aede-account-backup` archive contains the canonical personal document, capture time and exact managed physical photos. Its inert portable owner is `backup`; the authenticated destination always supplies the real owner. Shared artist filing and file-relocation identities remain installation state. Missing original photos or an unreadable personal store refuse export. The document is limited to 64 MiB, with a smaller original-photo budget before hexadecimal encoding.

Reattachment decisions include their original undo snapshots. Portable-owner conversion also applies to these snapshots, so an imported decision remains reversible under the destination owner while its records are unchanged. A supplied undo record that cannot be read refuses the archive instead of silently disappearing; this includes older exports with inconsistent snapshot owners. The import also refuses set-aside and relationship rows that would be dropped rather than restored. Exporting the retained source records again produces a consistent archive.

If an imported reattachment ID is already in use by another account on the destination installation, Aède assigns the imported decision a new local ID and preserves its origin and undo snapshot.

If a collection or playlist ID is already in use by another account, the restored record receives a stable new ID. Playlist undo snapshots use the same new ID. A retry of the same archive with the same retained records keeps the new IDs.

Import accepts `{kind:"account",document,apply:false}` for a no-write preview. The result carries `revision`, `document_revision`, `summary`, `applied:false` and `reconnect_required:false`. Explicit application sends the identical document with `apply:true` and both revisions from the same preview. The state revision also covers the reviewed document. A change to the requesting owner's snapshot, destination or IDs assigned to the import returns `409 account_backup_changed`. Activity from another account affects this revision only if it changes the IDs assigned to the imported collections, playlists or reattachment decisions. `preserve_local_admin:true`, foreign portable owners and installation archives are refused. Body admission shares the two inspection slots before buffering, with a bounded envelope and 30-second read deadline.

The import POST accepts no query parameters. Its envelope must be an object, and the archive rejects repeated JSON keys, including within nested records. Unsupported URL parameters are refused before body reception or parsing, and positional arrays cannot replace the named fields.

The bounded worker decodes the upload before acquiring the store lock. Previews take a shared read lock, while confirmed applications take the writer lock.

Restoration replaces exactly the authenticated owner's records under the shared writer lock and preserves every other owner, credentials and parental usage. Combined personal-store limits and immutable photo collisions are checked first. Aède stages the replacement personal file before publishing photos. Original photos still publish before their referring metadata, so an interruption after photo publication can leave unreferenced immutable originals that a retry can reuse. Existing photos are never overwritten. Audio playback must stop before applying. Sessions and credentials are unchanged. Personal JSON exports are not encrypted: keep their private contents in a protected backup location. Phémios separately exports its selected account's portable interface/podcast/article documents.

Whole-installation archives remain a trusted-operator maintenance operation. A named administrator session, like any other account, cannot export/import them and uses the account route instead.
