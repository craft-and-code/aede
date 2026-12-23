# MusicBrainz and AcoustID identity review

This is an explicit administrator operation on the common catalogue, equivalent to the CLI `review` command. It never retags or modifies source audio. It does not expose personal annotations or accept an owner argument. `source_review` in `/api/v1/status` advertises the routes when administration is configured; they use the existing HTTP/HTTPS administrative authentication and same-origin rules. Users, auditors and anonymous callers cannot read or change this review queue.

## GET /api/admin/v1/source-review

Lists stored MusicBrainz claims and AcoustID track proposals attached to the current catalogue that require or retain a human review. No external service is contacted. The GET accepts no body. Aède reads catalogue identity and source claims under the same reader lock, consulting the current disk catalogue if its published graph is behind. Query fields are `offset`, `limit` (the ordinary catalogue page bounds), `q` (local-name substring, at most 1024 bytes), and `all` (boolean, false by default). Name queries use folded matching and preserve punctuation-only queries literally. Unknown parameters are errors. The default excludes accepted/rejected claims; `all=true` includes them. Orphaned claims and unsupported providers remain stored but are not listed here. AcoustID claims about artists, labels or releases are likewise retained outside this recording-review route and cannot be changed through it. `source_review_acoustid` advertises AcoustID support.

The response contains `items,total,offset,limit`. Each item contains:

- `id`: the full review selector, not a prefix.
- `provider`: `musicbrainz` or `acoustid`; AcoustID proposals link to the proposed MusicBrainz recording.
- `revision`: an opaque optimistic content stamp; it is not a credential.
- `reference,name,kind`: the current local catalogue entity.
- `source_id,url`: the proposed MusicBrainz identifier and an official HTTPS entity link, or null when no valid link can be constructed. A URL is never copied from arbitrary stored source content.
- `score`: the original search score, or null for identified claims.
- `decision`: null, `accepted` or `rejected`.
- `local_mbid`: the local identifier in the same MusicBrainz namespace as the claim, when available (artist, edition or release group, recording, label). It is also part of the optimistic revision, including for fuzzy proposals.
- `details`: bounded `[field,value]` evidence pairs such as type, region, country, dates and disambiguation. Local names and external facts remain distinct.

## PATCH /api/admin/v1/source-review

No query parameters. The bounded JSON body must contain exactly `id`, `revision` and `decision`, where the decision is `accept`, `reject` or `undo`. Both identifiers require 16 hexadecimal characters and accept either letter case. The route takes the shared writer lock, rechecks the administrator session, reads current catalogue/source records from disk, and compares the revision before using the core review rules. It retains unrelated decisions, including decisions without a current source record.

A refreshed/replaced claim returns `409 review_changed`; reload the card instead of automatically replaying consent. A busy writer returns `409 store_busy`. Unreadable data refuses the operation without replacing the store. Successful writes notify catalogue and activity subscribers with `catalog_changed` after saving the decision, and return the updated item. `undo` removes that claim's explicit decision; it does not delete the external claim. A request already committed before client cancellation remains committed.

Listing and saving reviews use the catalogue and source snapshots independently of the audio conclusions store.

## Explicit biography retrieval

Review persistence and online retrieval are independent. `fetch_artist_summary_links` advertises an exact artist selector for `POST /api/admin/v1/fetch`: `{"summaries":true,"artist":"artist:example ensemble","full":true,"yes":true,"lang":"fr"}`. The `artist` value is a local stable reference, limited to 4096 bytes without NUL. It excludes positional targets and every other fetch pass. The CLI counterpart is `fetch --summaries --artist-ref=<reference>`; absent/ambiguous references fail rather than expanding by name.

For an already trusted artist whose abbreviated search claim lacks a Wikidata link, the summaries pass explicitly fetches detailed MusicBrainz relationships first. It preserves the reviewed source ID, original score, discography and human decision. Successful answers are saved progressively; a completed absence is retained with an optional `relationships_complete` marker, while malformed/failed answers remain retryable. Old records without that marker are incomplete, not confirmed empty. Provider rate limits and the existing background-job/cancellation rules still apply. MusicBrainz may genuinely have no Wikidata link or usable article. No Wikipedia name search is promoted into an identity automatically.

The detailed lookup must return a syntactically valid MusicBrainz UUID before its facts or completion marker can be published. A merged UUID may differ from the requested one; a malformed identifier is not evidence of a completed absence and leaves the stored claim unchanged and retryable.

Clients must capture the source and exact login across accept → fetch. If the login is replaced or the view disposed before fetch submission, they must not dispatch it. A failed fetch launch does not undo a successful acceptance. Once accepted by Aède, a job belongs to the existing task registry and survives client navigation; [task cancellation](jobs.md) preserves completed source answers.

A valid `artist:mbid:<UUID>` reference is resolved to the artist's catalogue key before summaries are scoped, just like the ordinary catalogue-key reference. A completed Wikipedia cache suppresses a new request only for the same Wikidata entity. If a newly trusted MusicBrainz identity provides a different Wikidata link, the older article stays stored but is not presented as that identity's biography; a pending proposal cannot invalidate independent evidence, and explicit reviews of the Wikipedia claim still take priority. An interrupted or failed retrieval retains completed link updates and the old article without displaying a known identity mismatch.

The same identity rule applies to Discogs label biographies: a recent profile for a different validated Discogs ID cannot suppress retrieval of the newly linked profile or establish trust in the old one. Cache age alone does not prove identity. A rejected profile for the same ID is not automatically downloaded again merely because it was rejected.

## Biography language and retained answers

Clients requesting summaries should send their current UI language as `lang`. It takes precedence over the engine process locale. A regional locale such as `fr-CA` selects its base language. The summaries pass tries the preferred language and then English when the preferred page is absent or has no usable extract. Returned source prose keeps its actual language, URL and licence.

Wikipedia artist and label facts optionally retain `summary_languages`, the ordered language preference of a successfully completed lookup, including a fallback or a genuine empty answer. An old extract already in the preferred language remains usable without a request. A legacy extract in another language, or an old empty answer without this context, cannot suppress an explicit enrichment in the preferred language. A confirmed fallback/absence is reused only for the same preference; `full` still explicitly retries. This field is additive and older source stores remain readable. Unreadable present context is refused without rewriting the store.

A cached claim must be trusted before its extract or completion preferences can suppress retrieval. A valid Wikidata link from trusted MusicBrainz evidence can replace an unreviewed Wikipedia proposal through an exact lookup. A Wikidata sitelink's declared site must agree with its index key when supplied. For attribution, the canonical article URL must belong to the requested Wikipedia edition. If it is unusable, Aède credits the article it queried.

A retained, unusable artist Wikidata link remains eligible for an exact MusicBrainz refresh. An unreadable link in the new answer preserves the retained artist record and leaves the lookup retryable. A successfully confirmed absence of a link can still be reused.

Network errors, malformed responses and wrong-language summary responses retain the prior attributed biography and stay retryable. Existing rejected claims remain rejected; a language change alone never bypasses that decision. Label biographies prefer trusted Wikipedia prose; the Discogs profile is retained as an original-language fallback. Browsing or changing the client language performs no provider request: already retained text stays visible with its actual language until explicit enrichment completes and the client synchronizes. The common source layer retains one current Wikipedia answer per entity; it is not a simultaneous per-client translation store.

Source imports use the same completion contract: with recorded language preferences, a present non-null summary must retain nonblank text, URL and licence, with a language among those preferences. Inconsistent artist/label snapshots are refused before merging, preserving the previous text and reviews. Absent/null prose remains a valid completed absence; legacy biographies without this context retain their earlier compatibility rules.

For AcoustID track proposals, `local_mbid` is the recording identifier already read from the current local track, just as for MusicBrainz. Changing it invalidates the exact review revision; a decision based on the previous identifier must be reviewed again. This comparison neither promotes a proposal to a tag nor changes its confidence.
