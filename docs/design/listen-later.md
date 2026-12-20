# Account-private Listen later

`aede_core::listen_later` owns selection expansion, private persistence, interval union and automatic retirement. HTTP and client adapters do not calculate membership or completion independently. It shares the owner’s album exclusions with playback, has its own list and does not modify source files or tags.

## Selection and private API

`listen_later_v1` advertises `GET` and `POST /api/me/v1/listen-later`. Both require the current authenticated account, accept no query/owner selector and return private `Cache-Control: no-store` responses. Auditors may read but cannot mutate. The existing protected personal-store writer rechecks account/policy before publication.

A mutation is `{ "reference": "release:/music/Example", "selected": true }`. Explicit booleans make retries idempotent. A track selects that placement; a release selects the current edition. An artist expands through the catalogue's principal-discography and performing-collaboration rules, excluding writing-only credits. Artist additions/removals apply atomically to those release entries. They are a selection snapshot, not an automatically expanding subscription to future albums. Repeating an addition preserves progress; removing and re-adding starts a new generation.

With `listen_later_label_v1`, a label reference selects the editions issued by that label through one atomic update. Only album entries are stored. The optional `labels` projection reports which labels are fully or partly selected. SQLite reads these states using indexed counts for labels of pending editions.

An edition counts once per label, and each eligible track placement counts once within its edition. Repeated associations retained by older catalogues leave these counts unchanged.

With `collection_cover_actions_v1`, a mutation can instead supply `collection_id`, the saved definition's `revision`, and `selected`. Aède resolves the owner's current collection and removes their excluded tracks from the selection. When at least two matches cover every eligible track of the same edition, it stores that edition once. Partial editions and single matches use explicit track placements. Live radios do not become pending music. The existing 256-entry account limit counts the resulting targets. The summary and toggle use the same target calculation.

With `listen_later_clear_v1`, the same POST accepts exactly `{"clear":true}`. It clears every pending entry for the authenticated account on that engine in a single locked update, including unavailable items. The response is the empty version-1 projection. This operation preserves completed listening proofs and does not read the catalogue. A cold or unreadable catalogue/conclusions snapshot cannot block this clear operation; selection updates still load their own coherent catalogue when needed.

The version-1 response has `items` and `artists`. A nonempty response advertises `"order":"insertion"` and returns pending items in stored insertion order. New additions follow the previous entries even when multiple writes share the same second. Each pending item carries `reference`, nullable `title`, `available`, Unix-second `added_at`, `completed_tracks`, `track_count` and `progress_limited`. A track item also carries the optional canonical `release` reference when its edition is available, so the client can use its cover without loading the Tracks view. Artist rows with any selected album carry `reference`, `selected` and `partial`; complete and partial selection are distinct. Missing targets remain stored, removable and explicitly unavailable. No inferred relocation is attempted for these entries.

An edition with every track excluded retains its title and selection indicators, with `track_count: 0` and `available: false`. An edition whose current programme exceeds the tracking limit reports limited progress and remains pending.

When a legacy disc-folder reference resolves to one current edition, both spellings address the same pending selection. Repeating an addition preserves the stored reference, generation and progress. Either spelling removes the selection, and artist indicators use the resolved edition.

On SQLite, read-only lists use the selected tracks and editions plus the album associations of the relevant performing artists. This preserves partial artist selection without loading the full catalogue. Supervised accounts still use the filtered catalogue. An owner’s legacy track omissions that require reassociation use complete catalogue reconciliation before projection, preserving its ambiguity and conflict rules without relocating pending entries or rewriting the personal store.

## Evidence since addition

An entry's admission generation is an exact Unix-nanosecond decimal string, independent of floating-point JSON precision. Only native source occurrences admitted at or after this generation contribute. An already-playing occurrence begun before addition is conservatively excluded; start it again to collect new coverage. Earlier history, declared scrobbles and previous completion proofs never pre-complete a newly added entry.

The native socket ledger supplies original source-time microsecond intervals from acknowledged programme frames. Pauses, buffering, unsent/discarded output, DSP drain/padding and seek gaps do not create heard source ranges. Repeated and overlapping passages merge rather than adding duration twice. Original DSD output converts its existing original-sample cursor; PCM uses its admitted source position and output clock. A real decoder end marker must also have been consumed. Completion requires a continuous union from zero through that confirmed end, possibly across sessions. A cursor at EOF alone is insufficient.

For decoded PCM, the server uses the source frame count at EOF to establish the end of the heard range and the confirmed duration. This keeps completion evidence stable across output clocks that round the converted frame count differently.

For original DSD, a Stop or interrupted connection can contribute acknowledged ranges. Only a successful final ACK after native drain and device restoration can confirm the source end.

Existing millisecond history and individual full-visit counters retain their contract. Sub-millisecond source evidence can contribute without inventing a millisecond visit. A seeked or partial individual visit remains partial even when separate sessions collectively prove full source coverage.

Coverage is bound to canonical track identity and catalogue size, mtime/subsecond and metadata revision. Changed evidence resets that queued source's old ranges. This is catalogue identity evidence, not a cryptographic checksum or proof of physical DAC output. Every eligible member of a pending edition must qualify. Newly scanned members acquire their own evidence, subject to the same budgets. An edition with no eligible members stays pending. Missing members/editions do not fabricate success.

Once a track leaves an edition, subsequent playback cannot add to that edition's retained ranges or create a completion proof from them. An explicit track selection can still collect its own coverage. If a new member needs space at the coverage limit, Aède can reclaim obsolete ranges from that entry after confirming its current membership. Current members, including excluded tracks, retain their ranges.

APE CUE coverage also records the start and end frames of the selected slice. The server verifies the sheet on disk at track completion and before saving the listen. A missing sheet or retimed slice prevents coverage and history from being assigned to stale bounds before a rescan. Coverage and completion proofs saved before those bounds were recorded are excluded from current CUE progress. The limit indicator reflects only current source revisions.

Completed tracks retain source-qualified private completion proofs after pending entries disappear. The shared album-completion projection can reuse these proofs without inventing a complete individual visit. Private Home dates use the proof confirmation time when available. History reset removes the owner's proofs and resets pending coverage, preserving membership; undo of a retained track visit conservatively retires its cumulative proof and pending source coverage. Previously retired selections are not recreated by undo/reset.

## Compatible persistence and limits

The optional `user.json.listen_later` object stores `entries` and `completed`, mirrored by the schema tables. Missing legacy data means no selections or proofs. Personal backups retain them; overlapping imports keep the existing same-owner entry/proof instead of adding overlapping progress. Missing-source rows are never silently deleted. Corrupt or oversized personal data is refused without replacing the existing file.

Pending selections are bounded to 256 per owner/1,024 globally, source coverage to 4,096 placements per entry/16,384 globally, and each source to 64 disjoint intervals and seven days. Fragment/duration overflow retains a conservative lower bound and sets `progress_limited`; a later full interval can establish completion. At the global limit of 262,144 durable proofs, Aède can still retire a completed selection and save the visit. It keeps existing proofs and skips a new additional proof; an individually complete visit still supplies its usual history evidence. Other full-store mutations refuse rather than evicting another selection. Publication still obeys the existing private-store byte budget.

The installed engine must advertise the capability before a client enables writes. Phémios keeps a single source/account coordinator independent of Home's lifetime, refreshes on confirmed playback milestones and retires old-owner replies. FlacCompagnon preview, optical playback and radio/podcast declarations do not acquire music-account completion credit through this route. Software tests exercise native acknowledgements; they do not qualify physical listening output.
