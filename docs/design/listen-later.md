# Account-private Listen later

`aede_core::listen_later` owns selection expansion, private persistence, interval union and automatic retirement. HTTP and client adapters do not calculate membership or completion independently. This feature is independent of favourites, album playback exclusions and playback queues; it never modifies source files or tags.

## Selection and private API

`listen_later_v1` advertises `GET` and `POST /api/me/v1/listen-later`. Both require the current authenticated account, accept no query/owner selector and return private `Cache-Control: no-store` responses. Auditors may read but cannot mutate. The existing protected personal-store writer rechecks account/policy before publication.

A mutation is `{ "reference": "release:/music/Example", "selected": true }`. Explicit booleans make retries idempotent. A track selects that placement; a release selects the current edition. An artist expands through the catalogue's principal-discography and performing-collaboration rules, excluding writing-only credits. Artist additions/removals apply atomically to those release entries. They are a selection snapshot, not an automatically expanding subscription to future albums. Repeating an addition preserves progress; removing and re-adding starts a new generation.

The version-1 response has `items` and `artists`. Each pending item carries `reference`, nullable `title`, `available`, Unix-second `added_at`, `completed_tracks`, `track_count` and `progress_limited`. Artist rows with any selected album carry `reference`, `selected` and `partial`; complete and partial selection are distinct. Missing targets remain stored, removable and explicitly unavailable. No inferred relocation is attempted for these entries.

## Evidence since addition

An entry's admission generation is an exact Unix-nanosecond decimal string, independent of floating-point JSON precision. Only native source occurrences admitted at or after this generation contribute. An already-playing occurrence begun before addition is conservatively excluded; start it again to collect new coverage. Earlier history, declared scrobbles and previous completion proofs never pre-complete a newly added entry.

The native socket ledger supplies original source-time microsecond intervals from acknowledged programme frames. Pauses, buffering, unsent/discarded output, DSP drain/padding and seek gaps do not create heard source ranges. Repeated and overlapping passages merge rather than adding duration twice. Original DSD output converts its existing original-sample cursor; PCM uses its admitted source position and output clock. A real decoder end marker must also have been consumed. Completion requires a continuous union from zero through that confirmed end, possibly across sessions. A cursor at EOF alone is insufficient.

Existing millisecond history and individual full-visit counters retain their contract. Sub-millisecond source evidence can contribute without inventing a millisecond visit. A seeked or partial individual visit remains partial even when separate sessions collectively prove full source coverage.

Coverage is bound to canonical track identity and catalogue size, mtime/subsecond and metadata revision. Changed evidence resets that queued source's old ranges. This is catalogue identity evidence, not a cryptographic checksum or proof of physical DAC output. Current edition members must all qualify; newly scanned members acquire their own evidence, subject to the same budgets. Missing members/editions do not fabricate success.

Completed tracks retain source-qualified private completion proofs after pending entries disappear. The shared album-completion projection can reuse these proofs without inventing a complete individual visit. Private Home dates use the proof confirmation time when available. History reset removes the owner's proofs and resets pending coverage, preserving membership; undo of a retained track visit conservatively retires its cumulative proof and pending source coverage. Previously retired selections are not recreated by undo/reset.

## Compatible persistence and limits

The optional `user.json.listen_later` object stores `entries` and `completed`, mirrored by the schema tables. Missing legacy data means no selections or proofs. Personal backups retain them; overlapping imports keep the existing same-owner entry/proof instead of adding overlapping progress. Missing-source rows are never silently deleted. Corrupt or oversized personal data is refused without replacing the existing file.

Pending selections are bounded to 256 per owner/1,024 globally, source coverage to 4,096 placements per entry/16,384 globally, and each source to 64 disjoint intervals and seven days. Fragment/duration overflow retains a conservative lower bound and sets `progress_limited`; a later full interval can establish completion. Durable proofs are capped at 262,144 globally. Full-store mutations refuse rather than evicting another selection. Publication still obeys the existing private-store byte budget.

The installed engine must advertise the capability before a client enables writes. Phémios keeps a single source/account coordinator independent of Home's lifetime, refreshes on confirmed playback milestones and retires old-owner replies. FlacCompagnon preview, optical playback and radio/podcast declarations do not acquire music-account completion credit through this route. Software tests exercise native acknowledgements; they do not qualify physical listening output.
