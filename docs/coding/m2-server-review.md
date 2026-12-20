# M2 server, persistence and publication safeguards

This combines the server and former M0–M2 interaction reviews. The API contract lives in [API v1](../api.md), the [route inventory](../../crates/aede-server/README.md) and [operating guide](../operating.md); storage design remains in [architecture](../design/architecture.md). [Current state](current-state.md) records qualified verification.

## Authentication and request boundaries

Ordinary HTTP defaults to loopback. Remote non-loopback service uses direct HTTPS, configured authority/origin policy and named accounts. Argon2id credentials, bounded bearer sessions and role checks apply to HTTP/WebSocket operations; expiry, revocation, password/role changes and logout are rechecked. Credentials never enter catalogue exports, request URLs or delegated child arguments. Named administrators may administer over HTTPS; the trusted legacy installation token remains HTTP-local. The public browser root is a static connection/help page, not a private catalogue/account UI.

Native Bearer admission shares the case-insensitive scheme and ASCII-space separator rules from [HTTP authentication](https://www.rfc-editor.org/rfc/rfc9110.html#section-11.1) and [Bearer credentials](https://www.rfc-editor.org/rfc/rfc6750.html#section-2.1). Sessions and local installation tokens retain exact secret bytes, including legacy spaces, duplicate-header refusal and their separate role/owner boundaries. Protected `401 unauthorized` responses advertise `Bearer realm="aede"` through `WWW-Authenticate`, including HEAD and refused upgrades. The JSON login exchange and `invalid_credentials` password failures remain distinct; a post-password login race cannot gain a misleading Bearer challenge.

Browser origin validation, connection/body/frame/time limits, TLS handshake slots and request/decode admission are separate safeguards. Partial Unix command connections cannot indefinitely prevent shutdown. The private Unix socket is a same-OS-user capability with protected permissions; delegated commands reuse typed CLI validation and strip installation secrets from children.

The Unix `serve` executable retains ignored SIGPIPE for delegated child-input pipes. A child finishing or being cancelled while its unused stdin is under backpressure stops that relay without terminating the server; task results and subsequent delegation remain available. Standalone CLI output, including server help/version, retains its existing short-reader behavior.

Server shutdown is terminal state retained by a Tokio watch channel, not a transient notification. Existing and late subscribers observe the same stopped state, including when authentication or policy preparation finishes after shutdown and only then constructs a media worker or upgrades a socket. Consuming or cancelling a wait cannot clear that state. Restart creates a fresh server state; blocking filesystem work still retains its existing admission and cleanup limits.

Notification upgrades refuse nonempty query parameters before slot reservation or upgrade, retaining authentication and the ordinary no-query snapshot. Unsupported replay/filter selectors are explicit `400 invalid_query` errors.

Owned startup observes parent control/EOF before waiting for the data writer. A closed owner cannot remain blocked behind that writer or announce readiness afterwards; ordinary startup and already admitted work retain their existing wait/drain rules.

Notification upgrades retain shutdown from handshake admission. Waiting for the initial catalogue snapshot remains cancellable by shutdown and peer disconnection, handles control/forbidden frames and periodically rechecks the captured login; publication rechecks that login after the catalogue wait. A disconnected peer releases its notification slot without waiting for a catalogue writer. The initial snapshot has the same revocation boundary as subsequent events.

Initial snapshots and the catalogue date attached to scan/fetch completion use retained publication metadata when the SQLite graph is still cold. They do not materialize the graph merely to recover its scan date, and reconnecting retains the same known publication date.

Established notification streams also monitor shutdown and peer input while a periodic or per-event credential check is pending. Retiring that connection does not release the separate credential-read admission before its queued blocking worker actually exits.

Session metadata uses the same captured-login publication guard as administrative account reads. Logout or revocation while its metadata worker is queued cannot publish an obsolete successful identity response.

Unknown native paths and unsupported methods are resolved from the actual application router before catalogue preparation. Their 404/405 refusals neither warm a cold SQLite graph nor depend on the catalogue writer lock. Transport, authentication, policy and final captured-access checks retain their normal boundaries.

All native API GET/HEAD responses repeat the captured-access check after preparing their result, including administrator reads without a parental projection and initially anonymous reads. Logout, revocation or activation of account mode while a catalogue read waits must refuse publication. The trusted installation token retains its explicit administrative boundary; accepted mutation jobs keep their separate lifetime contract.

Relation neighbourhoods refuse detail-only flags rather than silently ignoring them, including explicit false values and HEAD requests. Supervised source projections resolve artist visibility against the original artist identities before graph compaction. Blocked artists cannot return as external contributors through credits or memberships; the retained sources and other accounts' views remain unchanged.

Reference batches are validated before edition-layout options are consumed. Only offset and limit may accompany them, including when a supplied layout, alphabet or histogram flag is false. An exact requested edition cannot be removed by representative-edition grouping.

Singular exact-name selection applies the same UUID equivalence as its Core candidate lookup. An identifier/title collision remains ambiguous after a UUID case change rather than opening the title homonym; exact reference selection remains available.

Musical cards and relation neighbourhoods classify duplicated recording and release-group MusicBrainz identities as conflicts. Exact local recording selectors still select the intended performance. Later pages of a card group require a valid revision from the previous page, while offset zero can open a fresh snapshot.

Music search merges work UUID spellings, keeps performances reached through any trusted title, and omits ambiguous works and release groups whose cards cannot open. Label and release-group neighbourhoods skip the separate source store. Hexadecimal group revisions accept both letter cases.

Track version previews and their relation links use the same explicit work-identity comparison as work cards. UUID case changes between local works and trusted sourced links cannot hide another recording in either direction. Opaque legacy identifiers remain literal, and trust, title independence, qualifiers and retained source spellings remain unchanged.

Public query complexity is counted by the Core tokenizer. Hyphens within UUIDs, paths and fully quoted terms are literal. A leading minus that the parser interprets as negation still consumes one part, including when a quoted fragment is joined to unquoted syntax. GET/HEAD retain the same admitted selections and pagination.

Synchronous artist-display edits and selective source/analysis forgetting recheck the captured administrator after preparation, immediately before saving. Logout during a source read refuses publication and preserves the retained source, catalogue and conclusion bytes. This does not change the separate lifetime of accepted background jobs or cancel an atomic file replacement already in progress.

Login prepares its fallible account/policy view before allocating a bearer. An unavailable view must neither consume session capacity nor evict an existing login.

Credential snapshots read outside the writer lock may predate a later login. Session checks refuse mismatched credentials without deleting sessions from an unorderable generation: pruning on those reads requires a strictly newer revision in the same epoch. New-login admission, serialized with credential writers, still purges all obsolete sessions before enforcing capacity limits.

Credential mutations recheck the captured login after in-memory preparation, including password hashing, immediately before saving under the account writer lock. A process-local logout during that work refuses publication and preserves the credential store. This admission check does not interrupt an atomic filesystem replacement already in progress.

Artist-discography grouping chooses representatives only among eligible main-page editions before category filtering and pagination. Full catalogue evidence still establishes group/CUE identity, while unrelated editions and owner preferences outside the selection cannot empty an artist’s page. JSON and SQLite share this scoped choice.

Ordinary album filters intersect edition identities directly, retaining valid empty editions under artist, label, release-genre and year selections. Text filters preserve all substring matches; unknown names remain explicit errors and no track is invented.

Grouped album pages choose representatives among the matching editions. Counts and alphabet landmarks use the same grouped selection, and each histogram regroups after dropping its own bounds. Composer search examines every eligible credit while keeping the first name as the sort key. Edition comparison uses unique shared local recording identities even without MusicBrainz tags and refuses a request body.

Explicit private-search sorts retain catalogue order at equal keys, independently of a browse rule’s reverse selection. Unsorted rules preserve their requested ordering. Track discovery compares shared work UUIDs through the same identity key as catalogue work cards, retaining literal opaque identities and source trust.

## Shared persistence and private state

Track discovery captures the catalogue, owner selections and retained source claims under the shared reader lock. It remains available during other reads and refuses a concurrent writer before reading that snapshot.

Advanced search revisions bind the complete ordered track references even when a publication reuses catalogue ordinals at the same scan timestamp. Advanced and global searches share the data reader lock and still refuse an exclusive writer. Collection-name search bypasses retained music sources. Only an all-kinds global search accepts the `music` parameter.

`scan --replace` requires an explicitly named folder before traversal or publication. Ordinary scans still accept an intentionally empty watched list after the final root was removed, including a deferred rescan; replacing the list cannot interpret an omitted folder as permission to erase the catalogue.

Fresh metadata reads reattach matching native conclusions even during an incremental scan with an existing catalogue. A reintroduced unchanged file therefore retains its integrity verdict and fingerprint in JSON and SQLite. Complete path/size/timestamp checks remain required, and the fresh reconciled analysis snapshot retains its paths and date priority rather than replaying older waiting evidence.

Personal cleanup checks exact owner/reference duplicate precedence before deleting any empty annotation or relation row. If removing an empty first annotation would expose a retained nonempty duplicate, all cleanup is refused without replacing the private store. Native writes return generic `409 annotation_changed`; the CLI and adapter propagate an error before success or publication. This also protects an already ambiguous store during an unrelated cleanup, without revealing another owner's reference or note. Ordinary singleton/all-empty cleanup and nonempty updates retain their existing behavior; no new marker, read precedence or storage format is introduced.

Native catalogue, conclusion, source and personal JSON readers refuse non-regular targets before opening them, so a retained FIFO cannot stall startup or exhaust inspection workers. Regular-file JSON symlinks remain readable, initial absence remains distinct from an error, and personal reads retain their byte limit. SQLite applies its existing regular, nonlinked-file admission to the shared connection path, including indexed readers and startup preparation; an absent indexed database remains an error rather than an empty publication.

Data-image release dates and missing-tag diagnostics use the selected member metadata rather than the container tags, without broadening source identity or changing ordinary-file and CUE date priorities. Missing member dates remain unknown; see [data images](../design/data-images.md).

Inspection byte totals deduplicate physical file identities within each root, year, country and whole decade, including images shared between different albums. Counts and durations remain track/album measures, sums remain saturating, and no member receives an estimated share of its image. JSON and SQLite retain the same projections.

The unrestricted statistics cache supplements source size/mtime with shared native file-identity evidence. Atomic source replacements retaining both invalidate country aggregates, while unreadable replacement claims remain explicit errors. Supervised views still bypass the shared cache, and unchanged snapshots retain their cached report.

Desktop bootstrap after an explicit catalogue reset validates retained conclusions, then creates the empty catalogue without rewriting independent conclusions. JSON and SQLite retain waiting imported analyses, complete provenance and original conclusion bytes; corrupt retained conclusions still refuse creation.

Interrupted SQLite index transactions are recovered under the data writer lock before index preparation or catalogue replacement. Only `SQLITE_READONLY_ROLLBACK` permits the targeted writable recovery, followed by strict validation/readback. An explicit restore cannot swallow a recovery failure or retain a journal belonging to the former main file. Pure reads and unrelated corrupt/future-format checks preserve their existing boundaries.

Catalogue publication stamps include the shared native file-identity evidence for both the active catalogue and conclusions, supplementing size/mtime. Unix atomic replacements that retain date and size reload once and preserve the untouched store; this is metadata change detection, not a content digest.

Native annotation pages and Subsonic favourites retain first-record precedence for exact legacy duplicates. Canonical artist/release annotations outrank retained conflicting aliases in read projections; no reconciliation evidence is erased.

The relationship annotation index and focused view use the first saved record for each exact relation. Clearing it refuses to expose a retained duplicate. Relationship and preferred-edition reads share the data reader lock. Preferred-edition format labels use the selected track properties, and private cover aliases use the lightweight SQLite edition index without hydrating the shared graph.

Home statistics use the same first stored annotation for each owner and exact target, including current-edition favourites and rating, note and tag counts.

Album completion respects first-record precedence for legacy duplicate listening counters. History reset uses only the personal store. Pending editions reflect zero eligible tracks while retaining their selection. If obsolete member coverage exhausts a pending entry's budget, new members can reuse that space once the edition's complete current membership is available.

Podcast history retains unlabelled visits privately until an episode title arrives. A late title can complete an existing visit without adding time, and later duration reports preserve the label. Retried sessions cannot restore a cleared visit. Same-second radio visits and episodes within a feed follow journal order. Backup merges retain known programme labels when one copy carries a greater duration without labels.

Personal account backups retain reversible reattachment snapshots through both portable-owner substitutions. Nested snapshots reuse the exhaustive owner/installation-state selection, while restoring one owner preserves other owners' histories. An unreadable supplied undo record refuses the archive rather than silently shortening its history.

Reattachment previews bind the canonical destination and undo previews bind the exact decision ID. Reattachment lists and previews read under a shared lock without populating the deferred SQLite graph. Account backup imports decode under bounded worker admission before taking the store lock, and previews share the reader lock.

Missing-album decisions and cover selectors use the shared MusicBrainz UUID comparison. Idempotent writes preserve retained spelling and timestamps; removal and batch duplicate checks share that identity without affecting other owners.

Subsonic now-playing replies validate every report's own key and expiry after catalogue preparation, independently of the key reading the list. An old account snapshot cannot purge a newer report; bounded report retention does not create listening evidence.

The read-only visual query codec uses catalogue-independent routing. Inspection and compilation require current account/policy admission but do not load the graph, sources, conclusions or user data; unrelated damaged stores cannot block editing or warm a cold SQLite graph.

Achievement projections are read-only even when the preference table is full. Reserved achievement state does not consume the 64 application-setting entries per owner; new persisted state retains the shared 8192-entry and personal-store byte limits. Before publication, the resulting achievement record also respects its 8192-byte and 256-unlock bounds, preserving readable legacy unlocks rather than saving a record the next read would refuse. Private M3U summaries refuse the shared-file-only album selector, while library M3U lookup retains its explicit album selection.

Rule preview and application summaries report newly imported or replaced collection definitions separately from other record counters. Stable-ID collisions, including IDs held by another local owner, retain the existing row and are reported as kept. Rule revisions include the sorted shared collection-ID namespace, because another owner reserving or releasing an ID changes the merge result. Foreign collection values and unrelated listening remain outside that dependency. Global artist search retains original local sort names and aliases alongside projected display names; saved Artists search rules use the same matcher and retain complete principal albums.

Genre release counts and detail membership retain direct edition links even when the edition has no tracks. The same stored graph is represented by JSON and SQLite reads.

Global track text search and SQLite search-index publication use the selected data-image member's own raw tags, matching track detail and browse filters. Tag names and values remain isolated between members; ordinary tracks retain their physical-file tags. Existing container-only member indexes are rebuilt by a normal scan after upgrade, as described in [track presentation](../server/presentation.md#complete-track-catalog-and-entry-dates).

All writers and legacy migrations coordinate through the data-directory lock. Reloading under the lock prevents stale mutation; exact canonical entity references are resolved before personal reads/writes without widening a supplied reference to homonymous display names. Alias navigation retains known source attribution.

Manual radio collection membership uses the validated Radio Browser UUID without case sensitivity. Equivalent additions preserve the retained spelling and unchanged revision. Legacy case-duplicate snapshots remain readable; ambiguous additions refuse without mutation, while explicit removal retires all variants of that station. Music references, ownership and network radio protocols remain separate.

Radio-only member pages read the owner's saved station snapshots independently of the catalogue. Explicit member edits, retained-rule restoration and manual album projections work independently of source claims. Freezing an intelligent rule reads current source evidence.

Private M3U summaries and repeated saves prefer the newest matching creation timestamp, including after older rows are imported out of order. Listing and downloading private M3Us share the data reader lock and still refuse an exclusive writer.

Folder playback applies track omissions before source checks and resolves catalogue paths through the most specific watched root. Folder and private M3U playback preparation take shared read locks. Shared M3U metadata listing and detail leave the SQLite catalogue cache cold, and album lookup uses the release index and inspects only the exact expected file.

An administrative scan that saved its catalogue is not reported as failed merely because a later lock/reload step raced. Existing unreadable optional stores and backups remain intact; parts recover independently. Personal-data and account-state backup policy is separate from catalogue format compatibility. See [isolation](account-isolation.md) for final session checks, per-owner capacity and the trusted-operator boundary.

SQLite validates a publication before installing derived indexes, including when its catalogue payload comes from an unsupported version. Unfiltered track windows require the expected dense identities as well as the correct row count; a missing index row cannot shift a page to its neighbour. Valid offsets beyond the result, including beyond SQLite's signed integer range, yield empty filtered and artist track pages with their original totals.

Indexed artist selectors match graph resolution: the exact local key wins, a MusicBrainz UUID fallback ignores ASCII case and must resolve uniquely, and opaque legacy identifiers retain literal equality. Retagging case alone cannot empty the artist or credited-track pages; equivalent UUID collisions remain ambiguous.

Indexed album artist and composer filters use that same resolver before selecting related releases. Composer unions retain one resolved ID per supplied reference, with an empty list selecting all composers and a nonempty unresolved list selecting none. A supplied unknown or ambiguous artist retains an active empty filter, including requested histogram/alphabet metadata, rather than widening to an unfiltered catalogue.

Library metadata acquires its process publication marker with the snapshot used for its counts. Waiting for a catalogue writer cannot pair the next catalogue with the preceding marker. Scan, reload, restore and analysis-forgetting publication retain the catalogue guard through marker invalidation; SQLite counts do not materialize the graph. The marker remains process-local rather than a multi-request snapshot guarantee.

A confirmed backup restore can replace an unreadable SQLite catalogue while retaining the selected storage format and absent backup parts. This recovery path is separate from ordinary catalogue publication, which still refuses an unreadable prior database. Readable prior revisions retain their monotonic publication rule. Independent target parts remain restorable when a preserved catalogue or conclusions part is unreadable. Target writes/readbacks remain strict; an unavailable coupled readback retains the last publication/stamp, reports `summary.catalog_reload` and emits the existing reload error rather than misreporting successful target writes as failed.

Large library-document imports reserve shared inspection admission before receiving or parsing the body. Capacity is retained through the blocking inspection worker and released on refused, cancelled or completed requests. Administrator preservation is valid only for backup restoration, never silently ignored by source/rule imports.

Native metadata document/report/image uploads, maintenance confirmations and nonempty session-revocation bodies require an object envelope before publication. Positional arrays are refused through the shared JSON admission while preserving each route's limits, deadlines, permissions and error mapping. Account-backup imports also reject URL parameters before receiving or parsing their body.

Nested HTTP records enforce the documented object shape for maintenance filters, relation/video changes, radio snapshots, file-tag changes, physical-copy structures, parental days/windows, service keys and drawing settings. The map-only adapter retains typed unknown/duplicate-field validation without changing Core storage deserialization. Optional missing/null semantics, record lists and RGB arrays remain distinct; refused payloads cannot publish private state, media edits or jobs.

Administrative document exports read only the stores required by their kind under the shared lock. Sources and rules remain exportable on a running server without a catalogue snapshot and when unrelated catalogue/conclusion data is unreadable; catalogue-derived exports do not require unrelated personal/source stores. Required-store failures remain explicit, with owner filtering and strict graph/complete-backup reads preserved. Document handlers perform their own disk reads without preloading the shared catalogue graph.

Document downloads take a shared reader lock. Structural JSON and the manual source template remain exportable when conclusions are unreadable. CSV exports still require readable conclusions for their integrity column.

Indexed album initial intervals and histograms use the title initial, retaining leading articles, as saved browsing collections do. Sort keys and alphabet landmarks retain their existing purpose and ordering. Saved artist collections use their projected sort names and aliases, including retained administrator overrides, for initials and search; original names and aliases remain searchable, while local tags and artist identities remain unchanged.

Ordinary indexed artist and album name sorts retain catalogue order between equal keys in either direction, including across page boundaries. Descending catalogue-order selection still reverses the catalogue itself.

Indexed artist text searches normalize the stored MusicBrainz identifier and the query alike, so full hyphenated UUIDs are searchable in either case. The full-catalogue descriptor is attached only to the initial unfiltered artist window. Filtered windows still carry their catalogue revision.

Account-only backup and physical-inventory routes use catalogue-independent admission. A cold or unreadable shared catalogue/conclusions store cannot block private transfers, manual edits or managed-photo reads. Authentication, role/owner checks and supervision remain enforced; these routes neither warm the shared graph nor treat a catalogue publication as a private-store conflict.

Account backup exports refuse a request body. Restore previews bind the assigned collection, playlist and reattachment IDs alongside the owner's current data. Another account's activity requires a new preview only when it changes the restored owner's ID assignments.

Listen-later clear defers catalogue loading to selection updates, retaining private authorization and completed evidence even with cold or unreadable catalogue/conclusions stores. Indexed pending lists reuse the annotation evidence fallback for the requesting owner’s track omissions, so legacy reassociation retains complete-catalogue ambiguity/conflict rules and does not infer a move of a pending entry.

Physical-provider metadata admission accepts only the confirmed edition identity, including UUID case variants, before the existing cover fallback or unique Discogs relationship resolution. It does not substitute another edition or rewrite inventory evidence.

Missing-album HTTP pages only expose release-group UUIDs that both the cover and decision endpoints accept. Existing legacy source claims remain readable. Cover selection uses a shared catalogue/store reader lock, and archive index fallback tries distinct supported sizes of the same selected front before reporting that no candidate was usable.

Source review captures the catalogue and source claims under one reader lock and compares against current disk identity when the published graph is behind. Accepted, rejected and undone decisions announce the change after persistence, while refused writes emit no event. Source-review and lyrics GETs refuse unexpected bodies. The lyrics timing summary treats only a removed adjacent sidecar as absent and retains the complete reader’s refusal of invalid recorded paths.

Positive external listening updates reclaim expired retry slots across owners before capacity validation, retaining earlier history and totals. Late reports may fill only missing programme, episode or video labels on a matching retained visit. A repeated report with no new evidence skips personal-store publication. Preference reads refuse unexpected bodies.

Album-document selection captures its revision with the catalogue view it reads. Booklet downloads avoid a redundant listing, and all adjacent-video ranges verify the selected container at open. Provenance uses the latest observation per provider across equivalent references and returns an explicit missing-entity response. These read routes refuse bodies. Artist display edits require named objects for both snapshots.

Indexed artist, album and composer pages apply literal name, title and alias searches when normalization would erase the query, keeping their regular sort and histogram semantics. The analysis coverage title/artist search and quick track search follow the same rule. Indexed literal track searches check the existing title, album, artist, credit and member-tag columns without hydrating the graph or rebuilding the normalized text index. Catalogue and composer selectors reject blank or NUL-containing reference keys, facet GETs reject bodies, and biography linking accepts only its named JSON object and no URL parameters.

Account replacement refuses set-aside, relationship and undo rows that would disappear during legacy decoding. It stages the personal file before publishing immutable photo originals, then publishes the personal document after those originals and a fresh account check. Import documents reject repeated JSON keys without changing legacy store reads. Source and rule imports derive preview revisions from the relevant records without capturing unrelated installation stores.

## Analysis and derived-file publication

Doctor takes a shared reader lock and does not populate the deferred SQLite catalogue cache. SQLite FlacCompagnon downloads project the requested source or edition and its retained measurements. Supervised statistics revisions cover the visible catalogue scope even when two views have equal counts. Artwork coverage refuses a request body.

Stored/imported analysis fields use strict supplied-type/range validation, including bit depth and exact dates. Current-byte identity, source and measured date remain paired through scan attachment, reconciliation, reuse and export. Unknown measurements survive complete native reuse; partial reports cannot suppress complete requested analysis. Legacy unknown dates remain unknown instead of becoming the download/rewrite time. A report's unrelated entry cannot assign another file's date.

Cache invalidation cannot silently omit a selected file or duplicate/override a fresh result when a cache later becomes applicable. Report generation rejects catalogue/private-store output aliases before publication and revalidates the destination. Native task results and CLI batch exits retain partial failures while preserving successfully completed independent albums; an unavailable album folder does not abort useful work in available folders.

Spectrogram caption attempts and fallback render into private staged output with the correct PNG extension. Only successful output is published; final links/special files are refused before work and publication. Failed batches return failure rather than a misleading completed task. Killing a process may leave staging, but partially rendered pictures are not intentionally published as final output.

M3U equality checks admit regular nonlinked destinations, compare the expected length and use an 8 KiB buffer plus EOF validation; FIFOs and oversized files cannot block or allocate their entire contents. Catalogue-derived album/artist M3Us require existing directories and do not recreate unavailable mount paths. Explicit user-chosen export directories retain their intentional creation policy. Ordered selections preserve repeated occurrences; unsafe/ambiguous paths refuse the whole selection. Shared discovery always excludes the private export subtree.

These rules retain the existing filesystem metadata/open and parent-directory TOCTOU limits; they do not establish snapshot isolation or defend against an equally privileged hostile process replacing ancestors.

Server-owned private-directory exclusions resolve configured relative data paths before entering the strict folder scope. Folder reads, shared M3U discovery and companion export plans retain the same confinement as absolute configurations; catalogue roots/exclusions and alias/account confirmation remain unchanged.

Owner-filtered original exports repeat selection and account/policy admission after source preparation, before creating the blocking response reader. A concurrent uncheck refuses publication without waiting behind a reader whose bounded queue could occupy the needed worker. Existing transfers retain their authorization checks and lifetime rules; legacy explicit originals keep their separate selection contract.

Export plans check the current source size and precise scanned modification time using the same metadata admission as the download. GET requests refuse unexpected bodies. Owner-filtered planning and selection confirmation use the shared data reader lock. Companion discovery excludes the private engine directory before traversal and destination naming.

Streamed companions follow the closest selected audio folder even across nested watched roots. Skipped playlists leave the portable destination namespace available to the files and directories that will be transferred.

## Jobs, progressive results and cancellation

A bodyless scan remains server-owned through catalogue publication and its final activity event after the HTTP waiter disconnects. Tasks in catalogue publication refuse cancellation. Album decode progress starts at the first remaining physical file in catalogue order. Selective-forgetting previews share the data reader lock.

Administrative jobs use typed selections, captured roots, bounded process-local state and source/account authorization. Completed provider answers persist as work progresses; a final partial failure does not erase them. Subprocess status and sequential generation retain an earlier nonzero stage outcome. Client disconnection is not task cancellation; server restart is a different registry boundary. See [jobs](../server/jobs.md).

Notification streams close with a retryable WebSocket status when their receiver falls behind the buffer. A new subscription provides a current catalogue snapshot, and known jobs can be polled independently. A targeted lyrics task binds worker progress to its canonical track reference, while targeted credit tasks retain their own phase and reference.

Integrity and EAC task admission repeat the captured administrator check after catalogue preparation and immediately before registration. A logout or credential change during a catalogue wait refuses the request without registry changes or task-start events. The trusted installation token retains its independent authority; already accepted jobs retain their server-owned lifetime.

A native job cancelled before gaining a worker skips the callback and finishes as cancelled. Numeric progress is broadcast while its registry update is still locked and is refused after work enters publication or reaches a terminal state. Ordinary jobs look up the completion date before finalizing. The final activity event is sent before the job releases its reservation and wakes the shutdown drain.

Cancellation between enrichment stages retains the completed stages' bounded output and returns exit code 130, allowing the registry to report `cancelled` rather than `failed`. A genuine failed stage retains its own result, and no subsequent stage starts after either outcome.

Generation, restoration and selective forgetting share exclusion with Unix-delegated commands. Reservation precedes child creation and lasts through descendant output draining, catalogue refresh and terminal output; command failure also releases it. Ordinary HTTP jobs and delegated commands retain separate capacities, IDs, result registries and shutdown drains, and cancellation requests remain admissible while exclusive work is active.

Progressive album decode accepts bounded cumulative completed rows, validated for exact catalogue files, monotonicity, consistency and task ownership. Published rows form the unchanged prefix of any later snapshot, preserving each verdict for the client's progress and resume view. Terminal tasks reject later publication. Cancellation, truncation or a final report that cannot reproduce the published rows preserves the last accepted snapshot alongside the terminal result. Intermediate and final diagnostics share credential masking across raw, trimmed, percent-encoded and JSON-escaped spellings, including truncated fragments; generated redaction markers are not rematched as raw source text. An exact admitted catalogue path that disappears remains in the decode selection and receives a failure row without suppressing available files. Unknown paths and missing folder selectors remain refused.

Cancellation tracks owned descendants even after the command leader exits while inherited pipes remain open. On Unix, reserving the leader identity through reader completion permits process-group cancellation without targeting a recycled PID. Independent cleanup attempts retain errors rather than skipping later release steps.

## Dependency and deployment limits

The explicit registry audit is `python3 -B tools/audit-dependencies.py` after locked fetch; it sends package names/versions to OSV. Failed/malformed lookup or non-allowlisted findings fail. The existing `paste` maintenance warning and desktop-specific GTK findings stay visible; [desktop dependency policy](desktop-dependencies.md) describes the exact approved exceptions and corrected Rustls version. Pinned Git sources/external tools are outside registry matching.

Target-NAS memory, CPU, concurrent-client capacity, large-library behavior, service startup/recovery and real client/device buffering still need measured deployment acceptance. Use [storage benchmarks](m2-storage-benchmark.md) rather than assuming SQLite is mandatory or JSON scales without limits. Authentication tests, loopback TLS fixtures and offline checks do not establish acoustic output, every browser protocol or physical renderer interoperability.
