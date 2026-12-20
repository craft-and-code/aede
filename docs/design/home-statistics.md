# Owner-private Home statistics

`aede_core::home_statistics::report` is the shared read-only projection for modular Home views. It reads the current visible catalogue and one immutable owner's personal store. It performs no decoding, file modification, enrichment or network access. The HTTP adapter exposes `GET /api/me/v1/home-statistics`, advertised by `home_statistics_v1` (with `home_statistics_v2` for expanded ranking windows and a separate latest compilation); it accepts no body or owner selector, permits auditors to read their own report, and rechecks the captured account before publication. Responses are private and carry `Cache-Control: no-store`.

For an ordinary SQLite account, the server reads just the tracks named by its plays, counters or completion proofs, their album membership, relevant credits and genres, and directly favourited editions. The report uses the same projection as the CLI. Full album membership is preserved even when only some tracks have been heard. Supervised accounts and legacy references that may need to be reattached still go through the full reconciliation and visibility rules.

## Bounded request

| Parameter | Default | Accepted values |
| --- | --- | --- |
| `albums_limit` | 10 | 5, 10, 25, 50, 100; legacy 20 |
| `tracks_limit` | 10 | 5, 10, 25, 50, 100; legacy 20 |
| `artists_limit` | 10 | 5, 10, 25, 50, 100; legacy 20 |
| `genres_limit` | 10 | 1–20 |
| `timezone` | absent | Recognized IANA name, at most 128 UTF-8 bytes, such as `Europe/Paris` |
| `timezone_offset_minutes` | 0 | −840 through +840, used only when `timezone` is absent |

Unknown parameters, unsupported sizes, malformed offsets and unknown zones are refused. An IANA zone takes precedence over the explicit fixed-offset fallback. No zone is inferred from the server's locale. Seven civil dates are returned oldest first, including the client's current day. Each date carries its actual UTC start and end; daylight-saving days can contain 23 or 25 hours. The client can supply its `Intl.DateTimeFormat().resolvedOptions().timeZone`.

## Report and evidence

The version-1 response contains `account_created_at`, `generated_at`, `scanned_at`, the requested timezone, `semantics`, `coverage`, `duration`, `top_albums`, `top_tracks`, `top_artists`, `top_genres`, `last_album`, `last_compilation`, `completed_albums`, `daily`, `personal_summary` and `external`. Dates are Unix seconds except daily ISO calendar labels; listening durations are milliseconds.

Rank items contain `{reference,title,play_count,completed_track_visits,known_native_ms,last_played_at}`. Counts come from persistent owner-private counters, including native `Play` records and duration-less client scrobbles. Album counts mean **visits to their tracks**, not complete album listens. Equal counts use normalized title then canonical reference ordering, independently of traversal or annotation order. Missing current track identities are excluded from catalogue rankings and counted in `coverage.unresolved_track_visits`; their retained private duration evidence is not discarded. Only `top_tracks` entries may include a canonical `release` reference when an album is available. Clients can request that album’s cover directly, even when the track catalogue is paged.

Artists receive an album's principal-artist attribution. When a track has no principal album artist, its performing track credits are used, once per artist. Writers and other non-performing credits do not receive listening credit. Genres combine the track, recording, release and those selected artists, deduplicated per track. A track can have several genres or performers; those groups must not be added together to reconstruct a global total.

`last_album` uses the newest retained non-compilation native visit with positive heard duration and a known positive timestamp; `last_compilation` independently uses the latest compilation visit, or null. Completed editions use the shared album-completion rule: every nonempty catalogue placement needs a completed native `Play` record or a current-source cumulative proof from [Listen later](listen-later.md), possibly across separate sessions. Scrobbles cannot complete an album. Each completed item carries `completed: true` and `last_completed_track_at`, the latest known date from a retained complete visit or a current completion proof, otherwise null. A proof alone does not count as a visit or change duration coverage. A zero legacy timestamp is unknown, never a date on 1 January 1970.

The same completion rule supplies the client album corner marker. Excluding a track from album playback does not remove that catalogue placement from full-album completion. A partial visit or source cursor at the end is insufficient without the full cumulative source proof. Persistent completed counters keep the result after recent-event eviction; another owner's listens do not contribute.

Native history includes acknowledged playback and the existing explicit client-history POST. The latter is a declaration, not an independent verification of a physical output. `semantics.native_history_evidence` preserves this distinction. Radio/podcast declarations are kept separately under `external` and do not become native history or album-completion evidence.

## Duration, retention and compatibility

The recent native journal retains 500 events per owner, independently of the 500-event scrobble journal. Counters outlive those journals. The additive optional `PlayCount.native_ms` records known native duration; `native_count` is present only when that counter has complete native-duration coverage. A new native counter starts with its actual recorded duration and one native visit. A new scrobble-only counter starts with zero native duration and zero native visits; no track length is substituted for a scrobble.

Legacy counters retain unknown coverage. New measured visits can add a durable duration lower bound, but do not turn an unknown earlier lifetime into a complete one. `duration.known_native_ms` sums the larger of each track's recorded lower bound and its retained measured duration, without adding overlapping evidence twice. `retained_native_ms` describes only retained events. A durable interval sum can raise the global known lower bound when counter evidence is missing; it is never added to overlapping counters. `recorded_native_ms` is non-null only when all counters have complete duration coverage; its scope remains recorded history. Exact-JSON range overflow is refused instead of silently rounding a duration.

`since_account_creation_ms` remains null: a legacy history clear or unrecorded earlier activity cannot be reconstructed from the account creation date. `account_created_at` is an independent known account fact, not a proof that collection covered its entire lifetime. Clients must not label a retained subtotal as a verified total since account creation.

Undo subtracts the pointed-to native visit from known cumulative evidence; complete history reset clears its counters and journals. Relinking carries their optional duration evidence with the exact owner/reference. Backup import preserves identical counters, keeps a conservative maximum duration for differing snapshots and downgrades their completeness rather than adding overlapping backups. Optional JSON fields preserve the existing personal-store format. Missing legacy values are not backfilled with guessed historical durations.

## Seven-day view

Daily items contain `{date,start_at,end_at,native_ms,native_visits,coverage}`. A visit's recorded duration belongs to its recorded start date. The current history format does not contain a wall-clock timeline of pauses, seeks or every consumed frame, so the projection does not interpolate those intervals across midnight. `semantics.daily_attribution` states this policy.

Future native collection also stores UTC fifteen-minute intervals in the optional `native_buckets` table, with at most 3,360 intervals (35 days) per owner. `native_coverage` captures the first receipt time of continuous collection, independently of the event's start time. The first civil day stays partial. These intervals survive the separate 500-event journal: a listener with more than 500 recent visits keeps the accepted weekly totals. No source audio, decoder or per-track timeline is copied into this table.

Daily projection takes the maximum of durable and retained evidence in each UTC interval, never adds overlapping representations twice, and then sums complete intervals inside each civil day. Modern hour, half-hour and quarter-hour zones and DST boundaries retain their proper day lengths. Historical boundaries that split a fifteen-minute interval retain the exact available recent events and lower-bound coverage rather than inventing an interval split.

Coverage is `complete` for days strictly after the durable coverage origin. A first or intersecting day is `partial`; earlier or retired coverage is `unknown`. Legacy fallback can also establish complete recorded-history days when native counters prove the entire journal is retained and every visit has a known date. The oldest retained date alone cannot prove a complete day: an evicted undated legacy visit could belong to that day. Zero known milliseconds with unknown coverage is not proof of no listening. Dates before a known account creation are `not_started` when there is no contradictory retained event evidence.

A named account with no native visits, complete zero native counters and no positive owner-native interval evidence has measured zero recorded listening on its existing days, including today. The account creation date still limits `not_started` days. Another owner's events cannot turn that zero into unknown or contribute duration; an empty legacy account without a creation date retains unknown daily coverage. This describes recorded history, including after an explicit reset, rather than proving that the person never listened before.

Reset removes the owner's intervals and leaves an unknown-coverage marker. Undo rebuilds the affected interval from the remaining retained evidence and retires exact coverage. The next accepted visit starts a new coverage origin. Import takes interval maxima, never replays snapshots as new visits, and retires coverage for differing native histories; identical snapshots remain idempotent. Native counters keep lifetime lower bounds independently of interval expiry. `coverage.native_buckets_since` and `native_bucket_limit` expose the origin and retention bound.

## Personal summary and external declarations

`personal_summary` contains owner-scoped counts for favourite albums/artists/tracks, rated/noted items, distinct personal tags, playlists and collections, plus current-catalogue distinct played tracks/albums/artists and cumulative completed editions. Favourite albums count current editions explicitly favourited by the owner. Rating/note/tag inventories describe stored personal annotations, including retained unresolved targets; catalogue listening counts name only current visible entities.

If an older store has several annotations for the same owner and exact target, the summary uses the first stored record, matching annotation reads.

`external.radios` and `external.podcasts` return the top five stored keys by declared cumulative duration, with `{key,title,duration_ms,listens,last_at}` and `client_declared: true`. Neither favourites/subscriptions nor a declared station/episode length imply an actual listen. The separate `external_listening_v1` update route accepts bounded monotone session reports; it never fetches a supplied key or URL. External backup totals remain conservative maxima when snapshots overlap.

### External listening update

`POST /api/me/v1/external-listening` requires an authenticated user or administrator, accepts no query or owner field, and rechecks the current account before saving and responding. Auditors cannot mutate. The private response is `{ "accepted": true, "client_declared": true }` with `Cache-Control: no-store`.

```json
{
  "kind": "radio",
  "event_id": "session-token-1",
  "key": "station-identity",
  "title": "Radio des Horizons",
  "started_at": 1793700000,
  "duration_ms": 30000
}
```

`kind` is `radio` or `podcast`. The nonempty opaque retry token is at most 128 UTF-8 bytes; the stable station/feed key is at most 256 and the display title at most 512. Control characters are refused. Phémios uses station UUIDs and SHA-256 keys of canonical podcast feed URLs; an episode visit gets its own session token. The server does not resolve these keys or load their media.

`started_at` is the original Unix-second session start, at most 24 hours old and at most five minutes ahead of receipt. `duration_ms` is cumulative playing time for that session, bounded to 24 hours. Reusing an owner/session token with a different kind, key or start is refused. Only a positive increase reaches the durable total. Repeated or out-of-order reports without new evidence leave the personal store untouched. Receipt time is supplied by the server. A session contributes one listen when its first positive duration is accepted.

A positive visit can be retained before its programme or episode title, or its video artist or album, arrives. A report with the same or an older cumulative duration can fill those missing labels on the exact retained visit. It keeps existing labels, duration and listen count. Later duration increases can omit labels. A cleared or expired history row cannot be recreated by another report for the same retained session.

The retry journal is capped at 4,096 sessions per owner and 32,768 globally; durable totals at 2,048 keys per owner and 16,384 globally. On a positive increase, expired sessions are removed across all owners before checking capacity. Their retained visits and durable totals stay available. Full stores refuse new identities rather than silently deleting earlier evidence. Durable totals and import merges retain exact JSON integer bounds and conservative maxima for overlapping backups.

Phémios measures playing intervals with its existing monotonic consumption clock, excluding pauses, buffering and seek jumps. It flushes cumulative updates periodically and on transport transitions, independently of the mounted Home view. Its bounded in-memory retry queue reports failures and coalesces updates under the same token. Closing the process can lose an unsent final interval; it is not a durable offline outbox or proof of physical output. Short competing profile/statistics writes receive bounded waiting during external playback lease admission; this does not extend the client's original permission deadline.
