# The attributed layer (M1.0)

Where a value that did not come from your files is kept, and why it is kept whole.

The roadmap settled the principle before any of M1 was written: **a value from MusicBrainz sits beside the tag, never on top of it.** This note settles the four structural questions that follow from it, so the client written next has somewhere to put its answers rather than inventing one under time pressure.

None of this needs the network. That is the point of building it first: the whole layer can be filled from a JSON fixture and tested offline, and the day the client arrives it changes where the values come from and nothing else.

## Why not simply write into the fields

Writing a fetched genre into `Release.genre` would cost three things at once — saying where the value came from, noticing that the source and the tag differ, and undoing it. And it would not even survive: a scan rebuilds the catalog from the files, so the tag would overwrite it on the next run.

That is not a hypothesis. It is the fault the `analysis` store was designed around, and the same one the scan exclusions hit in their first version. The rule the codebase already follows: **a scan may not destroy what it cannot recompute**, and anything a scan cannot recompute must live where a scan does not reach.

## 1. What it is keyed on: `EntityRef`, which already exists

An imported analysis is keyed on a **path**, because it describes a file and a file is a path. A fetched fact usually describes something that is not a file: an artist has a country, a release has a type, a band has members. Catalog identifiers are positions that a scan renumbers, so they are out.

`user::EntityRef` is exactly the answer and it is already written, already persisted, already reconciled: `artist:…`, `release:…`, `track:…`, `label:…`, `genre:…`, each keyed on what the entity calls itself rather than on where it currently sits. It carries the two behaviours this layer needs and would otherwise have to reinvent — a record whose entity is not in the catalog **waits** instead of being dropped, and a track that moved is found again by name and size.

So the layer reuses `EntityRef` rather than growing a second identity scheme. One identity problem in this codebase, not two.

## 2. Where it lives: a file of its own, `sources.json`

There are three voices in this program and it is worth naming them, because the storage falls out of the distinction:

- **what the files say** — the catalog, rebuilt from disk by every scan and therefore able to hold nothing else;
- **what you say** — favourites, ratings, notes, tags, in `user.json`, which no rescan touches;
- **what others say** — MusicBrainz today, another source tomorrow.

The third belongs beside the second, not inside the first. Imported analyses do live in the catalog and are carried over scan by scan, which was the obvious precedent to copy, and it is the wrong one here for two reasons.

**A rebuild would cost a re-fetch.** An analysis lost costs re-running an import over files that are sitting right there; a fetched value lost costs hundreds of network round trips at one request per second — for a six-hundred-artist library, ten minutes of politely waiting on somebody else's server. That is a different order of loss, and it is the argument that decides it.

**And `reset` would take it with it.** `reset` removes `catalog.json` and nothing else — it already prints _"your notes stay: they are not in this file"_, because annotations live elsewhere. A fetched layer inside the catalog would be destroyed by an operation whose stated purpose is to rebuild from the files, and rebuilding from the files is exactly the case where you least want to ask MusicBrainz for everything again. In its own file it survives, and `reset` says so in the same breath as it says it about notes.

The cost is honest and should be stated: a third store, a third load and save, a third reconciliation pass. The reconciliation is the only part that is hard, and it is not new work — it is `EntityRef`'s, already written for `user.json` and reused here, which is the second reason decision 1 above pays for itself.

## 3. Its shape: typed fields per entity kind, not a bag of strings

The tempting shape is a generic `(entity, field, value, source)` row. It is refused for the reason the catalog is not a table of strings: the display, the query grammar and `doctor` all have to know what a field _means_, and a generic bag pushes that knowledge into string literals scattered across the program. `FileAnalysis` made the same choice — typed optional fields, every one of them absent-able — and that is what lets `doctor` compare two sources of the same measurement.

One record per (entity, source), so two sources describing one artist are two records that can disagree in the open. Each carries:

- the **source** (`musicbrainz`) and the **identifier that source uses** (the MBID), which is what makes a second fetch an update rather than a duplicate;
- **when it was fetched**, so a value can be shown as old;
- a **confidence**, for anything reached by matching rather than by identifier — the roadmap's rule is that a file matched to a release approximately is never treated as certain;
- then the fields themselves, typed per entity kind: an artist's area, begin and end dates and type; a release's primary and secondary types; and so on as each is actually needed.

Fields are added when a fetcher fills them, not in advance. A field nothing writes is a field nothing tests.

Loading preserves that one-record-per-entity-and-source contract. Duplicate snapshots and malformed tables are refused before an unrelated save can pick an arbitrary answer or replace unreadable data with an empty array. Valid version 1 documents still migrate without inventing review decisions. A missing or unreadable confidence is retained as `matched` with score zero; it cannot become an identifier lookup merely because the field could not be read.

Version 1 source documents can omit review and exclusion tables or supply them empty. Nonempty decision tables require a version that supports them. Direct MusicBrainz release imports validate supplied type fields before merging. Missing legacy types and unknown future type names remain readable.

A source document also admits only one review per exact `(entity kind, entity key, source, source_id)` tuple. Duplicate review rows are refused even when their decisions agree; array order must not decide which identity is trusted. Importing a separate valid document can still intentionally replace the existing decision for that tuple.

A source document admits one exclusion per exact directed relationship, including its provenance and provider ID. Repeated rows are invalid independently of their timestamps. Separate valid documents can still update previously retained exclusions when merged.

The optional MusicBrainz edition and queried-alias fields accept text or null. An unreadable supplied selector refuses the source document before merging, since treating it as absent could turn an edition answer into a release-group claim. Legacy textual selectors keep their existing interpretation.

A MusicBrainz recording with an absent header ID can use the recording ID retained in its facts as the review selector. Older source documents bind a null-keyed review to that headerless recording only when both are retained in the same document. An existing exact decision takes precedence. Version 2 documents written by the current engine include `recording_review_ids_explicit: true`, so a retained detached null decision cannot acquire a known recording through a later import and reload. When a legacy recording has an exact decision, save and export also fill the missing header with that review's equivalent ID so older version 2 readers can match the decision. A supplied header keeps its spelling.

Replacing a source snapshot clears only the replaced identity's decision. Reviews retained for other identities remain independent, including a prior rejection of the incoming candidate. A verified MusicBrainz redirect carries an alias decision only when the canonical identity has no explicit decision of its own; its existing decision takes precedence regardless of timestamps. An explicitly imported decision can still replace that exact choice.

For MusicBrainz, valid UUID case variants identify that same claim. Reading, refreshing, replacing or undoing its decision preserves this equivalence; an uppercase/lowercase change cannot bypass a rejection or silently discard a review. The same rule applies to the recording MBID retained by AcoustID and the explicitly MBID-keyed Fanart families. Cover Art Archive selectors retain their exact archive host and edition/group namespace while comparing the final UUID. Other providers, arbitrary URLs and legacy non-UUID identifiers retain literal comparison. Import rejects equivalent duplicate review keys; stored source identifiers keep their original spelling.

Indexed recording/edition credit coverage uses the same provider identity key as direct source review, including UUID case variants. Its faster lookup cannot omit a rejection or lose an acceptance that ordinary source navigation honors. Scope and completion requirements remain independent. Decisions can also precede a matching snapshot: acquisition checks the requested identity directly, so an imported rejection cannot be bypassed merely because the currently cached answer describes another identity.

Unreadable supplied review/exclusion rows and source selectors refuse the document before any store is merged. Optional absent/null source selectors remain valid; malformed values cannot silently disappear or become unscoped decisions. A retained MusicBrainz recording whose canonical header contradicts its recording fact establishes no usable recording scope, even after acceptance. Its evidence and decision remain available for diagnosis and a successful explicit refresh.

A supplied artist, recording or release relationship-completion marker must be boolean. Completed recording/release snapshots require readable credit, work, parent-work and attribute collections, including each credit's role/artist ID, each work/parent ID and each attribute's name. Completed artist snapshots likewise require readable member collections: each membership retains its artist ID, player/group side and supplied attribute strings. Unreadable nested evidence refuses the document before import can replace a retained answer. Absent collections and genuine empty lists remain valid completed answers; legacy snapshots without a completion marker or explicitly marked incomplete retain their tolerant reader.

## 4. Agreement is stored, but the verdict is derived

The roadmap requires that agreement be recorded: _"checked against MusicBrainz and it matches"_ and _"never checked"_ are two different states, and a layer that only kept disagreements could not tell them apart.

The way to honour that is **not** to store a verdict. A stored "agrees" goes stale the moment the user re-tags the file, and then the catalog holds a claim it has stopped being able to justify. What is stored is the **answer itself, whole**; the verdict — agrees, differs, no tag to compare — is computed on read, from the value beside the tag.

That is what makes "does my tag still match?" an **offline** question, answerable from the catalog the day after a re-tagging, with no second fetch to re-derive something the program had already been told. A few hundred bytes per release buys it. The precedent is again in the codebase: raw tags are kept per file for exactly this reason, so the graph can be rebuilt without touching the disk.

## Relationships and decisions

A source claim may participate in navigation when it is an exact attachment without a conflicting local identity, or when the user explicitly accepts that claim. Rejection removes its authority to supply links while retaining the original evidence. Acceptance does not rewrite its confidence or local tags.

Credited artist identity and local navigation destination are separate. A trusted artist claim can resolve its canonical MusicBrainz ID and verified merged-ID alias to a uniquely identified local artist. Both remain usable after the local tags move from the alias to the canonical ID, so earlier credits do not become duplicate external contributors. Conflicting local tags without that proof, pending/rejected claims and ambiguous local identities cannot establish this destination. Core queries, contributor grouping, CLI role pages and server cards share the same derived index. Contextual name/initial matching remains a display link for an exact placement/edition, not an identity proof for queries or stored corrections. The credit retains its explicit external endpoint even if its local destination changes, so notes and exclusions do not acquire a different musical scope.

Credit exclusions and owner-private relationship context recognize valid case variants of a MusicBrainz relationship UUID. Provider, role and both musical endpoints must still agree. Other providers and legacy non-UUID relationship IDs retain literal comparison; this equivalence neither rewrites stored selectors nor combines ambiguous saved annotations.

Scope remains a separate requirement. Recording performances, composition credits on a work, and credits on one release edition are distinct relationships. A fetched edition credit needs a non-empty source edition ID matching the local release ID; two absent IDs do not establish an edition identity, and a release-group answer cannot supply edition credits. A manual correction explicitly targeted at a local release key may omit that external ID: its scope comes from the user's selection and survives the later addition of an edition tag. When the manual record carries an edition ID, that ID must still match.

MusicBrainz album evidence normally retains a release-group ID, but the supported lookup fallback without a group retains the edition ID in both `source_id` and `edition_mbid`. Trust, review and credit coverage compare only the corresponding local namespace; an edition ID is not a conflicting group ID. Explicit decisions keep their precedence and legacy snapshots without the edition field keep their established group interpretation. Artwork uses the same classification: Cover Art Archive can request the retained edition, whereas Fanart album artwork requires an actual group ID. Local tagged identities keep priority, and no missing group is inferred or written back.

Ordinary MusicBrainz refreshes and edition-credit refreshes carry forward a legacy cover address only while the retained provider identity and namespace stay the same and any prior edition scope matches the queried or returned canonical edition, including a verified alias. Valid MusicBrainz UUID case variants retain that scope; manual and other sources keep literal edition matching. A changed group, edition or namespace cannot acquire the former answer's image attribution. A legacy group-only cover keeps its group scope; separately stored artwork claims and local image files retain their own lifecycle.

A new manual direct recording credit similarly captures the known recording MBID in the existing optional track facts. Its direct projection requires that identity to remain the observation's current recording; a mismatch or removed identity retains the evidence without reassigning the performance. Adding another direct credit to the same observation then refuses the mismatch while earlier direct credits remain. Removing every direct credit releases that empty recording/edition scope for a new explicit correction after retagging; independently scoped work claims remain intact. Exclusion alone keeps a claim retained and cannot release its scope. Legacy and local-only manual snapshots without a captured ID retain their path attachment, without read-time backfill or a format migration.

A composition credit attached to a local recording applies to local performances of the same exact work MBID, whether the work link comes from tags or trusted source evidence. A matching title under another work ID is not enough. The recording that carries the original source claim remains its observation host; derived applicability does not create more source observations, alter graph IDs/weights or claim that another recording's credit lookup completed. Review decisions and individual exclusions still control the claim's authority. Direct recording and edition credits retain their narrower scope. A claim whose host no longer resolves stays retained as waiting evidence, as before.

New manually added composition credits mark their work container with optional `credit_only:true`. This stores a credit on the work without asserting that its observation host performs that work. After a rescan changes the host's recording or work, applicability follows the actual tagged or trusted sourced realizations; with no such realization, the global credit remains available without affecting a recording. Independent parent-work evidence remains separate from that performance scope. Supplied scope markers must be boolean. Older work links without the marker retain their explicit relationship meaning: the reader cannot infer whether an ambiguous historical row was intended only as a credit container.

An explicit trusted child-to-parent work relationship uses the same exact child-work applicability for queries and existing parent navigation. The recording that supplied it remains the observation host, without duplicating the graph edge or inferring transitive parent relationships. Recording-to-work attachments themselves still describe only their observed recordings.

`aede credits` audits both scopes offline. Canonical recordings and local editions have independent coverage, including completed empty answers. Edition coverage requires the exact release ID and a complete trusted MusicBrainz lookup; sharing recordings does not supply that answer. Manual edition corrections are reported separately and do not count as an external lookup. Excluding one relationship preserves the completion evidence: the audit describes retained answers rather than the number of graph links currently visible.

Edition detail, the graph, coverage and lookup reuse resolve a former disc-folder reference to its current edition. The canonical snapshot takes priority for each provider. A sole legacy snapshot can supply the answer with its existing review when the former folder resolves unambiguously. Conflicting legacy snapshots remain stored until a canonical answer resolves the selection. An explicit refresh of the same provider identity preserves the prior decision at the current reference unless that reference already has an explicit decision. Trust also checks the edition's tagged release-group identity when the legacy catalogue has no separate group row.

An individual credit exclusion retains its artist's MusicBrainz ID when that reference resolves uniquely to the same selected local artist, even if the displayed relationship uses the artist's existing local name. If the ID is ambiguous or resolves elsewhere, the precise selected reference is retained instead. This keeps the decision effective when that contributor enters or leaves the local tags without changing existing local relationship selectors or notes. Older name-based exclusions remain usable and reversible when the current catalog can resolve both references to the same artist. Equal names with different MusicBrainz IDs do not establish that equivalence. A legacy name whose identity has disappeared stays stored; the program cannot invent the missing identifier.

The graph view groups repeated observations of the same attributed relationship and adds their observation counts. Its displayed snapshot prefers trusted evidence, then the latest fetch, so an earlier untrusted placement cannot conceal a trusted relationship on another edition. The underlying per-entity source records and their reviews remain in `sources.json`; the graph view does not replace those records.

## What M1.0 delivers

The layer, `sources.json` and its round trip, the reconciliation across a rescan, the display beside the tag with its source, the disagreement report in `doctor`, and an offline way to load values from a fixture so all of it is tested without a network. No client, no rate limiter, no matching.

M1.1 then adds MusicBrainz — `ureq` with `rustls`, decided ahead of time and recorded in [Architecture](architecture.md#dependencies) — a throttle honouring the **one request per second per IP** MusicBrainz enforces, and the descriptive `User-Agent` it requires. The matching problem and its confidence score belong there, on top of a layer that already exists.

## M1.2 — prose, and the licence that comes with it

MusicBrainz answers with identifiers, dates and relationships. It never answers with a sentence about the artist, because that is not what it is for. The sentence exists on Wikipedia, and the way from one to the other is the `wikidata` relationship MusicBrainz already returns: the entity holds a _sitelink_ per language, and the sitelink is the article title.

So reaching a paragraph is two requests on top of the one already made:

```
MusicBrainz artist  →  wikidata: …/wiki/Q11649
                       Special:EntityData/Q11649.json   →  sitelinks.enwiki.title
                       en.wikipedia.org/…/summary/<title>  →  extract
```

That is why it is `fetch --summaries` rather than part of `fetch`: it triples a run that already takes ten minutes over a large library, and the summary is the one thing here nobody needs in order to file their music. The article is looked for in the reader's own language first — taken from `LANG`, so nobody has to say it twice — and in English after, because for a great many artists that is the only article there is.

### Why the text and its credit are one value, not two fields

Wikipedia text is **CC BY-SA**. It may be reused, and attribution has to travel with it. A `summary` field beside a separate optional `source_url` would make it _possible_ — and therefore eventually certain — to hold the words without the credit: one code path that fills the first and forgets the second, one export that copies one and not the other, and the project is quietly out of compliance.

So they are the same value. `Prose { text, url, lang, licence }` cannot be constructed without all four, is written to `sources.json` as one nested object, and is read back only when all four are present — a row that lost its attribution somewhere is a row this build will not repeat. There is deliberately no function anywhere that returns bare article text as a `String`.

### Why the licence is stored on every row

It is the same string for every Wikipedia article, so a copy per record looks like waste — about twenty-four bytes each, ten kilobytes over a large library. Reading it from a constant at display time would save that, and cost two things.

The licence is a **fact about the fetch**, like `fetched_at`: it says what these words were taken under, not what the current build believes they would be taken under now. Wikimedia has already moved once — CC BY-SA 3.0 to 4.0 — and a constant makes that upgrade silently relabel every paragraph fetched before it, which is exactly the class of claim this layer refuses to make.

And `Prose` is not Wikipedia's type. It is prose with its terms, so the next source of a biography — a plugin, a label, a discography site under quite different terms — files it in the same field and the record says which. Putting the licence in the module of the source that usually supplies it would make the second source a special case of the first.

The normalised middle ground — a table of licences at the top of the file, rows pointing at a key — is the one option to avoid outright. It re-creates, at the file level, the very thing the type exists to prevent: a row whose credit is somewhere else and can go missing.

### What a record with no article means

An entity with no Wikipedia article in any language asked for is stored as a record with an empty summary, not skipped. "Asked, and there is no article" is exactly what this layer exists to keep apart from "never asked" — and without it, every run would ask about the same artists forever.

A recognized Wikipedia summary type with an absent or null extract permits the next linked language to be tried. A Wikidata response marked as a missing item cannot confirm a completed absence of prose or images. A legacy extract with blank text or attribution stays in the source store and does not satisfy a language lookup or hide a usable label profile from another source.
