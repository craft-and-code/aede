# What the user writes

## What the user writes: favourites, ratings, notes, history

This is the part that needs deciding **first**, before any of it is built,
because it is the only data in the whole program that cannot be recovered. Lose
the catalog and a scan rebuilds it in a minute. Lose the notes and they are
gone.

## Shared editing rules

The CLI applies the four common edits through [`aede-annotations`](../../crates/aede-annotations/README.md), also used by Zénodote. Aède lends only its favourite, rating, note and label fields. The edit reports actual changes so repeated assignments preserve the last update time. Removing the last shared value still leaves an Aède record in place when it has playback or release settings. The owner, reconciliation, saved reference and storage formats stay in the application.

The same crate exposes `NoteEdit` and `TagEdit` individually. Zénodote uses them on selected passages. Both hosts preserve the same whitespace, append and label rules. Zénodote owns page coordinates, EPUB locations, colours and the reference to the original file.

[`aede-reconciliation`](../../crates/aede-reconciliation/README.md) decides which record wins an import collision. Aède applies it to entity and relationship annotations. The same crate checks source and destination eligibility and protects both sides of undo. Aède supplies the catalogue resolution and owner-scoped snapshots, including playback and playlist records. Its portable data format and local reattachment IDs stay unchanged.

## One shape, not five

Favourites, ratings, notes and free-form user tags look like four features. They
are one: **something the user wrote about an entity of the catalog.** They
should be one table, one file, one reconciliation, one import/export — and one
place to get right.

```rust
struct Annotation {
    owner: UserRef,             // whose opinion it is — see below
    target: EntityRef,          // what it is about
    loved: bool,                // a favourite
    album_dsp: Option<String>, // release-only validated EQ/preamp document
    album_hidden: bool,         // track-only omission from implicit album selection
    preferred_edition: bool,    // release-only preference within an explicit release group
    rating: Option<u8>,         // 1..=5
    note: Option<String>,       // free text
    tags: BTreeSet<String>,     // free labels: "to rip again", "vinyl"
    created_at: u64,
    updated_at: u64,
}
```

One record per target rather than one per fact, which makes the operation of
copying everything said about one album onto another a single record copy
rather than a loop over four kinds.

Any entity can be a target: track, release, artist, label, genre. Not just
albums — a note on a label ("great remasters, bad pressings") is exactly the
kind of thing that gets lost otherwise.

A graph relationship is not an entity, so it has a parallel annotation keyed
by the complete directed edge: stable source endpoint, relation kind, stable
target endpoint, provenance, and the source's relationship ID when available.
That is what lets a user say “this producer credit is dubious” without putting
the doubt on the artist or recording as a whole:

```sh
aede relation <ID> --text="Check the original booklet" --tag=dubious
aede relations --tag=dubious
```

Like entity annotations, relationship annotations carry an owner and remain in
`user.json`. A missing edge leaves the annotation waiting; it never deletes
what the user wrote.

**Tags are the one annotation that is naturally plural**, and the command reads
that way. A record is vinyl _and_ rare _and_ to-rip-again, so all three go on in
one go, and come off the same way:

```sh
aede tag album "Legion" vinyl,rare,to rip again   # or: vinyl, rare, to rip again
aede tag album "Legion" rare --remove             # that one
aede tag album "Legion" rare,vinyl --remove       # those two
aede tag album "Legion" --remove                  # every one of them
```

The comma is what makes this readable without quotes, and it has to be, because
a name is often several words and nobody quotes them: `aede tag album Kind of
Blue jazz` has always worked by taking the last word as the label. A list cannot
therefore mean "every word after the name" — nothing would say where the name
stopped. So the rule is that **a comma binds the words around it into the
label**, and the old single-word shape keeps its exact meaning. The one case the
comma cannot settle is an unquoted multi-word name with no label at all
(`aede tag album Kind of Blue --remove` reads "Blue" as a label, as it always
did); quoting the name settles it, and every confirmation names both the thing
and the labels, so a misreading shows on screen rather than passing silently.

**A favourite does not deserve a table of its own.** It looks like it should:
one boolean, one index, done. But the hard part of any of this is not the value,
it is the stable reference and the reconciliation that keeps it attached across
a rescan — and a second table means a second copy of that, kept in step by hand
for ever. One record per target, and `loved` is a field on it. Fast lookup is an
index, which is not the same thing as a table.

The `owner` is there from the first version, and has a section of its own
further down. On a single-user installation it always holds the same value
and looks like dead weight; it is the cheapest field in the whole design.

## Why the note is not the comment tag

Tempting, and worth saying why not — because the answer is not "purity", it is
the direction of writing.

**The comment tag lives inside the audio file.** Storing a note there means
Aède rewrites tags, which is the one thing this project has refused from the
start. Rewriting a FLAC to record "great remaster" changes the file: it moves
the mtime, so the next scan re-reads it; it invalidates the integrity verdict
that a whole subsystem exists to produce; and it cannot be undone. A note is not
worth touching the audio for.

**The comment tag belongs to whoever tagged the file, and often already says
something.** A library where tracks carry `comment=Vinyl rip, needs replacing`
is a library where writing notes into that field destroys real information —
information Aède reads and can already search on.

**And it does not reach.** A comment is a field on a file. There is no file for
an artist, a label or a genre, and no obvious file for an album — the note would
have to be copied onto every track and kept consistent, or written to one of
them and lost when that one moves.

So: a separate field, in Aède's own store. But the good half of the idea stands,
and it is the half worth keeping — **read the comment as a note, never write
it.** An entity then shows what the tagger wrote and what the user wrote, side
by side, each labelled with where it came from, exactly as this project already
distinguishes a fact read from a tag from one it inferred. `--comment` and
`--comments` then search both, which is a feature nobody has to build twice.

## The identity problem, which is the whole problem

Catalog identifiers are **positions in a vector that every scan renumbers.**
Annotations must therefore never be keyed by them — the same lesson the imported
FlacCompagnon analyses already taught, and it cost a rewrite to learn. An
`EntityRef` is a kind plus a **stable key**:

| Kind         | Stable key                                                    |
| ------------ | ------------------------------------------------------------- |
| Track        | the file path, with persisted identity evidence for conservative relocation                 |
| Release      | album artist + title + folder, the key it is already built on |
| Artist       | the normalized canonical graph name key                |
| Genre, label | the normalized key                                            |

And the same reconciliation as the analyses: an annotation whose target is not
in the catalog is **kept waiting, never dropped.** A reference reattaches when its path comes back. Automatic relocation requires one candidate matching the previous basename, size, stream properties, identifying tags and any known fingerprint. Legacy records without evidence remain waiting. Evidence is captured while the old catalog is still available and travels with personal exports. Silently deleting what a user wrote because a file moved
is the one unforgivable failure in this program.

Track relocation remains a conservative heuristic, not a checksum or an external identity assertion. Album references use the canonical release folder; former disc-folder references migrate only when unambiguous. A manual relink cannot overwrite existing personal data and records an owner-scoped snapshot for undo. Undo refuses subsequent edits or conflicting data rather than replacing them; an undone decision also suppresses automatic relocation of that old track reference.

When title normalization erases a release title, the literal spelling distinguishes that release from other albums by the same artist in the same folder. On the first scan of an older catalogue, the displayed release keeps its previous reference. The catalogue retains that association while the album is missing, so its notes and favourites can return with it.

Track identity evidence includes plural `ARTISTS` and `ALBUMARTISTS` alongside their singular variants, matching the graph builder's plural-first interpretation. Different plural values prevent automatic relocation even when the basename and singular fallback tags agree. Older evidence lacking those retained fields stays waiting when the candidate has them; reconciliation while the original path is still present refreshes the evidence for a later move. This adds no store version or automatic source read.

Personal-store reads and imports refuse malformed relocation evidence before a track can be matched. Optional fingerprint and stream properties may still be absent or null in older documents.

## Its own file, and it is the one worth backing up

Not in `catalog.json`. Two reasons, and the second is the real one:

- the catalog is derived from disk and reproducible; annotations are not
  reproducible from anything;
- the catalog is written whole. Ratings and play events change constantly, and
  rewriting the entire library to record a click is absurd.

A separate file, human-readable, hand-editable, and small. Export and import are
then almost free, and worth having from the first day: `aede notes --export` /
`--import`, merging rather than replacing, because a merge is what someone
restoring half a backup actually wants. Relationship annotations follow the
same merge rule, and `aede rules --export` carries them with the personal
corrections and source-review decisions that can be replayed on another
catalog.

Complete personal imports reconcile incoming references against the current catalogue before merging. Confirmed relocations therefore retain timestamp/max-count/multiset rules and repeated-import idempotence. Both incoming and current undone track reattachments veto inferred moves; ambiguous or unsupported identities remain waiting, and importing audit history never replays its commands. The 64 MiB incoming and normalized persistent byte budgets both apply before admitting a personal document, including legacy defaults.

Supplied non-null annotation fields retain their types at the shared personal-document boundary. Notes and relationship source IDs are strings, tags are arrays of strings, favourites are booleans, ratings fit unsigned 32-bit integers, and annotation dates fit unsigned 64-bit integers. Malformed values refuse the complete document before import or protected rewriting can replace current notes. Missing/null legacy defaults, existing 1–5 rating clamping and unknown additions retain their previous compatibility. This applies to entity and relationship annotations, including portable rules and backup admission, without changing the storage version.

Native listening admission validates supplied non-null event dates/durations and last-listened dates as unsigned 64-bit integers, counters as unsigned 32-bit integers, and completion markers as booleans. It preserves missing/null legacy defaults and completed-count recovery without inventing evidence from malformed values. Relink rows and their flat undo snapshots must decode completely; an invalid row refuses the personal document rather than disappearing. Non-null optional origin IDs and undo dates retain unsigned integer admission, while absent/null/zero legacy origin fallback and zero undo dates keep their existing meaning. Valid audit imports still never replay reattachment or undo, and these guards do not change the storage version.

## Which is the same question as "several users"

The [account model](accounts.md) preserves the owner boundary prepared here.
Accounts share the catalog and retain personal data under their stable owner:

|                                                                      | Belongs to  | Same for everyone?                  |
| -------------------------------------------------------------------- | ----------- | ----------------------------------- |
| Files, tracks, releases, artists, credits, relations, genres, labels | the catalog | yes                                 |
| Integrity verdicts, imported analyses                                | conclusions | yes — a measurement, not an opinion |
| Favourites, ratings, notes, tags                                     | a person    | no                                  |
| Play history and counts, queues, saved queries                       | a person    | no                                  |

Facts about the files are read from the disk or measured on it: two people
looking at the same library see the same ones. Everything a person _said or
did_ is theirs, always — including when there is exactly one of them.

**So the rule is: no per-user field ever lands on a catalog entity.** A
`rating` on a release, or a `play_count` on a track, looks harmless while there
is one user and becomes a question with no answer — _whose?_ — the day there are
two, by which time every read in the program assumes the single answer. As of
M0 that boundary is intact: every table in the catalog is a fact. It stayed that
way by luck rather than by intent, which is exactly why it is written down now.

**The data shape prepares for several users:** a per-user record carries an
**owner from the first version in which it exists**. Account-aware reads and
writes must filter by that owner, including on a single-user installation.
Keeping that field now avoids having to invent ownership while migrating
existing personal data later. It is the same approach as `Window` for paging
and the stable `EntityRef` for annotations: define the general shape early.

M0 prepared ownership; the server now enforces it through [account sessions](../server/accounts.md).
The first administrator inherits `local`; other accounts receive stable random IDs.
CLI personal commands remain scoped to `local` as the trusted OS owner. The
library is shared and annotations private; installation mutations require
administrator privileges. A user may change only their own annotations, while
an auditor can only read their own personal views. Compatibility authentication
stays outside the model.

## Storage choices remain independent of accounts

The catalogue uses `catalog.json` or, after [explicit migration](../cli/migrate-sqlite.md), `catalog.sqlite3`. Separate versioned JSON stores retain
`conclusions.json` for integrity verdicts, fingerprints and imported analyses,
`sources.json` for attributed external data and
private `accounts.json` for salted credentials. Sessions stay in bounded process memory.
Personal data defaults to `user.json`. The explicit `migrate-sqlite personal` command switches to an independent `personal.sqlite3` with a version marker in `user.json`. Its ordered tables preserve owner IDs, stable music references, duplicate events and conflicting annotations. Selected fields have typed columns, with nested and variable fields retained in per-row metadata. Unsigned time and duration columns use fixed-width decimal text. Normal saves apply changed rows and remove obsolete suffixes in one transaction. Staged multi-store operations prepare and verify an entire replacement.
Current Aède writers use a shared data-directory lock to coordinate updates.
The retained JSON snapshot is not the active catalogue when SQLite exists. The [storage benchmark](../coding/m2-storage-benchmark.md) records measured scope and deployment limits.

Accounts do not inherently require SQLite. Their storage, sessions and frequent
history updates may justify a database independently of the catalog's size;
that decision belongs to the account design. Whatever store is chosen, authentication and owner-scoped
authorization remain explicit responsibilities of the server.

Any future migration must preserve personal annotations, play history, saved
queries and decisions, external claims with their provenance, and the conclusions
that would otherwise require expensive computation. A scan can rebuild local
file metadata, but cannot replace those stores. Migration needs a versioned
format, backups and tests that verify all preserved data; it must not silently
discard them. `aede export` and `aede rules --export` remain portable interchange
formats independent of the active storage implementation.

Worth noting while on the subject of where things live: `--data <folder>`
chooses the location for one command, and `AEDE_HOME` chooses it for good. The
second is the least discoverable thing in the program, which is why the error
for a `--data` with no value names both.

## Play history, which has a different shape

An annotation is a statement; a play is an event. Append-only:

```rust
struct Play { owner: UserRef, track: EntityRef, at: u64, ms_played: u64, position_ms: Option<u64>, completed: bool }
```

The log itself should be **bounded** — the last few hundred events, shown as
"what did I listen to last night", filterable by artist, album, period. But
counters must **not** be bounded: a `play_count` and a `last_played` that never
forget, because M3's `discover` shuffle asks "what have I never heard", and a
truncated log cannot answer that. Two structures, because they answer two
questions.

The counters are per **owner and track**, not per track — "played eleven times"
is not a fact about the file, and a shared counter would make one listener's
history drive another's shuffle. The library-wide figure is then a sum, computed
when someone asks for it, which is what a total should always be.

`completed` matters more than it looks: a track skipped after eight seconds is
evidence _against_ it, and a rating system that cannot tell a skip from a listen
is measuring the wrong thing.

**And it can be taken back**, which every other thing the user writes could
already do:

```sh
aede played "So What" --remove     # undo the last listen, log and counter together
aede history --remove              # forget the lot, after confirmation
```

Undoing a retained visit keeps a newer last-listened date already held in the same owner's counter, including a date imported without its original visit.

The two structures move together or not at all. The log is bounded and the
counter is not, so a removal touching one only would leave a track "played
three times" with two plays behind it and nothing on screen to say which was
right. Clearing the whole history is confirmed like `reset` — nothing on disk
remembers what was played, so there is no undo — and it reports how many
listens and how many counters went, because "your history is cleared" is a
claim nobody can check and a number is.

## The commands it would take

Sketch, following the shape already in use — the page commands already resolve a
name to an entity, and that resolution is what should be reused:

```sh
aede love album "To Hell With God"      # and --remove
aede rate artist Ozzy --stars 4
aede note album "Animals" --text "…"    # --remove, --from album:"…" to copy
aede notes                              # every annotation, filterable, --export/--import
aede favourites                         # and aede history --limit 100
```

and, more usefully, as **filters on what already exists**, which costs nothing
because the filter machinery is built:

```sh
aede albums --loved --rating 5
aede artists --tag "to rip again"
```

None of this needs the network, SQL, or M1. It needs the identity design above
to be right, which is why it is written down before anything is typed.

## Explicit reattachment

`aede notes --waiting` lists every unresolved personal reference, including history and relationship endpoints. `notes --relink <old-token> --to <new-token> --dry-run` validates and previews the move without writing; omit --dry-run to apply it. Both references must have the same kind, the source must be waiting, and the target must exist. `notes --relinks` lists decisions and `notes --undo-relink <id>` reverses an unchanged move. Relink history and identity evidence are optional version-2 user-store fields, preserved by export/import and backup/restore.

## Personal track omissions from albums

`Annotation.album_hidden` is an optional track-only boolean, false when absent in an older store. A true value retains an otherwise empty annotation. Invalid values are refused rather than erased by a later write; exports, imports and conservative relocation retain the same owner and stable track identity. Copying annotations carries the flag only to another track.

The canonical query field `track.album_hidden` exposes this flag only at the current owner's exact track scope, including its boolean inverse for absent legacy flags. The private paged search advertises this through `album_track_visibility_query`; public catalogue queries refuse personal omission state.

`user::AlbumSelection` indexes one owner's omitted references once per selection. Album, artist and label expansion omits those tracks, preserves original positions and does not change catalogue facts or another owner's selection. An explicitly selected track remains playable; a row Play may include that track as an exception in its album context. Existing queues and saved playlists retain their explicit occurrences. An album with every track omitted cannot start or create an empty album export. Direct CLI file/folder playback and explicitly started tracks remain explicit selections. The library folder-browser API treats directory expansion as implicit album selection and applies omissions; selecting an individual file remains explicit.

The private `GET /api/me/v1/presentation/playback?ref=...` projection uses this policy. Optional `track=...` admits one explicit row play only when that track belongs to the selected release. The original public projection remains owner-neutral. New private M3U creation applies the same policy by default to album and explicit-track input; previously retained lists and their explicit playback remain unchanged. Explicit administrative publication of album/artist-folder M3Us applies the requesting owner’s same omission policy to both files. These shared files reflect that owner’s selection at publication time; another owner’s annotations are not applied. Existing files are not rewritten merely by toggling a checkbox. CLI artist/album name playback uses the local owner's same policy. No source audio, tags, scan counts, analysis inputs or album loudness measurements are modified by an omission.

Bulk copy and all new CLI M3U output apply the same indexed policy for the local owner, including query/collection copies and album/artist playlist sidecars. Copied M3U companions are narrowed to the selected destination audio even without requesting an additional selection playlist. All-omitted exports refuse before writing; a CLI folder-playlist batch refuses an all-omitted folder rather than reporting an unchanged old file as updated.

The additive `export_track_visibility` capability supports `omit_hidden: true` on original-export plans. It returns `omitted_references` alongside the ordered retained items, accounting for every requested reference. Phémios requires that capability for bulk copies and validates the complete partition instead of accepting an incomplete plan. Its per-original request also opts into the current owner's omission check; a track unchecked after preview refuses that download and requires a refreshed preview. Earlier completed destination files are retained. The legacy explicit-original API remains available for direct retrieval; this is a selection preference, not a new access-control boundary. Analyses, integrity checks, catalogue facts, source files and backups remain complete.


## Personal album DSP corrections

An optional release-only `Annotation.album_dsp` stores one owner's immutable `AlbumProfile`. The SDK owns its strict version-1 codec, at most 8192 UTF-8 bytes, and all EQ/gain preparation. A correction contains parametric/graphic and linked/independent EQ plus preamp, never a device clock, headphone convolution, crossfeed, loudness evidence or filesystem resource. Independent EQ requires a stereo source; linked EQ supports known source layouts through eight channels. An explicit preset association copies EQ/preamp into the annotation; later preset edits cannot silently change an album.

The correction composes with the listening profile in an explicit DSP route: source EQ before rate conversion, fixed album preamp once before the existing gain/headroom rules, then the usual listening/headphone effects and protection. Identical controls retain IIR history across compatible natural track joins. An unbound album clears the source filter. Source/owner changes, seeks and incompatible clocks/layouts follow existing epoch boundaries. Prepared visits capture their correction; an edit takes effect on subsequent preparation, not as a promised live change to already queued PCM.

CLI DSP playback resolves the local owner's binding using the catalogue's canonical source key, including selected image/SACD members. Private network playback resolves the authenticated owner's release, with explicit server/client delivery negotiation. Without-effects, original integer and DoP playback do not apply album corrections. Source samples used for integrity and loudness measurement remain unchanged. Public catalogue projections, other owners, audio files/tags and playlist contents never carry the personal correction.

API updates compare the correction's content revision before changing any annotation field. This revision is an optimistic concurrency token, not a cryptographic integrity guarantee. Removing the correction preserves notes, favourites, tags and ratings; copying annotations carries it only to another release. Older stores omit the optional field. Malformed stored controls refuse loading rather than disappear on a subsequent save.


## Consumed history positions

Acknowledged network playback retains an optional `Play.position_ms`, derived from the same occurrence/source-clock cursor as interactive playback. It includes the original starting offset and excludes output tail padding; `ms_played` continues to count time actually consumed rather than infer a cursor after seeks. Missing legacy positions remain unknown, and client-declared/local records without a source cursor do not invent one. The optional JSON member is omitted when unknown, accepted without a format-version change and bounded to one year of milliseconds. Import can enrich an otherwise identical legacy visit without adding another play/count; existing known positions win conflicting supplemental evidence. Relinking, backups and owner-scoped retention preserve the field.

Phémios uses this cursor for history-title playback through its existing initial-offset transport. Completed visits restart, while an old unknown cursor is explicitly labelled as starting from the beginning. No second timing ledger or analysis input is introduced.

When several visits share a timestamp and elapsed duration, personal imports pair exact occurrences first, including their positions. A position already present on one matched visit cannot be copied to another occurrence whose position is unknown.

Explicit export inclusion never clears `album_hidden`. The M3U publication contract advertises `include_hidden: true` through `m3u_track_visibility_override`; it applies consistently to the retained private selection and administrator-requested album/artist folder files. Original copies use the existing owner-neutral original plan/retrieval when inclusion is explicitly requested. Default copies retain the current omission partition and late per-file recheck. A client must retain the full canonical album selection until the export planner evaluates this choice; reusing already-filtered playback rows would make the override ineffective.

## Direct ratings and favourites

An artist's rating or heart belongs only to that artist. Notes/Favourites browsing, saved browse rules and Home album counters do not expand it onto the principal discography or supporting credits. Direct album and track annotations remain independent; changing this projection does not delete or materialize annotations. Explicit scoped queries such as `artist.rating:>=4` or `artist.loved:true` still ask about the credited artist deliberately.
