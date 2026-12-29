# Manual and intelligent collections

## UX decision and scope

Keep one Create action in Collections. Its form defaults to **Intelligente** and offers **Manuelle — contenu choisi** in a labelled mode selector. Creation from a selection adds **Figer les résultats dès la création**, unchecked by default, to snapshot current results in one atomic save. Each saved row has a text-and-icon mode badge immediately after its name, before duration and action icons. The badge is informational in every mode. The pencil reveals **Figer** for an intelligent collection or **Réactiver la règle** for a manual collection with a retained rule. Both actions require confirmation in a native top-layer dialog. Outside editing those actions are hidden.

This is a heuristic UX assessment and implemented task walkthrough, not a participant study. Fewer permanent buttons alone does not establish better usability. Discoverability, visible status, reversibility and an efficient empty-collection task also matter.

| Option | Benefit | Cost | Decision |
| --- | --- | --- | --- |
| Two permanent Create buttons | Both entry points immediately visible | More toolbar controls; users must choose before seeing explanations | Unnecessary for a secondary creation mode |
| Intelligent creation only, then a freeze icon | Compact toolbar; natural snapshot task | Building an unrelated collection requires an artificial rule; an unlabelled icon hides both action and state | Retain freeze, but not as the sole manual entry point |
| One Create form with a mode choice, plus labelled mode actions | Existing default unchanged; manual empty and snapshot tasks both available | One extra field in the form; contextual actions require opening the pencil editor | Implemented |

The recommendation applies [Nielsen's visibility, recognition, user control, error prevention and minimalist-design heuristics](https://www.nngroup.com/articles/ten-usability-heuristics/). These principles guide this design; they do not prove user preference for it.

## Task walkthroughs

- Snapshot: open the pencil, then activate **Figer** beside the intelligent badge and confirm to freeze current results. The same collection ID and shortcuts remain, and the badge becomes Manual.
- Freeze at creation: check the snapshot option in the selection pop-in (or intelligent-rule form). Aède evaluates the captured rule under its writer lock and creates manual membership together with the retained rule. Failure creates neither a temporary intelligent collection nor partial membership.
- Edit a rule: the row pencil opens a form directly below the collection. Change its name and intelligent rule together, with one revision-bound save. **Modifier dans la Recherche avancée** projects the current rule draft through Aède’s shared visual codec, retaining grouping, scoped fields and complete navigation filters. **Ajouter une condition** can narrow the navigation results while leaving the original filters in place. Graphical edits use **Mettre à jour la collection** with its original ID/revision and captured owner; they never create a replacement collection. Cancel makes no write. Unsupported engines show an explicit upgrade message.
- Build from scratch: use Create, choose Manual, enter a name, then open Edit content. Search and add current albums or individual tracks through the existing shared library picker.
- Adjust: the row pencil opens the existing library picker below the name form for a manual collection. Additions/removals save immediately; the name form saves separately. Remove a stored track or add a current selection. Adding an album snapshots its tracks now; later scans do not silently add new tracks from it. Missing tracks remain visible as unavailable, with explicit removal.
- Return to automatic updates: open the pencil, restore the original rule and confirm replacement of manual adjustments. A collection created empty has no original rule, so it offers no restore action.
- Recover: stale revisions, unknown references, oversized selections and unsupported engines produce visible errors without silently replacing the collection or widening its result. Auditors can read but cannot change content.

Keyboard users activate ordinary editing buttons. Confirmation dialogs use the native modal top layer, above navigation and scrolling/transformed parents; cancellation receives initial focus, Escape cancels, and focus returns to the initiating action. Creation uses the existing native modal, with a fixed introduction and the shared inline checkbox below Name. Toggling never changes dialog geometry. Collection editing expands below its row, with a compact heading and the shared queue/library picker. Mode is communicated in text, not color alone. Storybook exercises freeze/restore confirmation, manual editing, unavailable entries and empty states with fictional data. Physical touch and user preference still need participant/native acceptance; browser scenarios are implementation checks.

## Shared domain and persistence

[`aede-collections`](../../crates/aede-collections/README.md) shares mode detection, name and ID rules, revision input, rule validation, bounded snapshot creation, set edits, reactivation and the storage envelope with Zénodote. Each engine supplies its own evaluator and stable references. Aède keeps the existing digest, wire format, track and radio validation and album expansion in `aede-core`. The existing expression field stores either a query or `manual-v1:` followed by a version-1 JSON object containing sorted unique original track references and an optional retained rule. No personal-store format bump or second membership store is needed. The same query evaluator selects musical membership. Mixed radio playback additionally reads the private snapshot pages; file/M3U exports and CLI collection playback refuse mixed definitions. Collections are sets, not ordered playlists: repeated occurrences and insertion order are not retained.

Bounds are 4096 stored music/radio members, 512 KiB for the complete encoded definition, 8192 bytes for a retained rule and 4096 references per edit, including at most 128 album selectors. The collection PATCH alone accepts a body up to 512 KiB; other personal writes keep their existing limits. Every edit is validated in full before the personal store is atomically saved. An opaque revision includes the name and definition, binding edits and paged playback to the selected state. Renaming therefore retires stale metadata edits as well as membership edits. It is an optimistic-concurrency token, not an authentication or audio-integrity checksum.

Freezing checks the same named catalogue values as a direct query, including exclusions and extra browsing criteria. A valid rule with no matching tracks can still be frozen as an empty collection.

The server owns account authorization and the writer lock. Phémios only renders modes, forwards source-qualified references and admits captured-owner responses. It reuses the existing library search, member-row presentation, private query paging and exact collection playback. Its full picker resolves artists, albums, tracks, collections and M3U files through the existing selection service, then submits one deduplicated track snapshot. No link to a source collection or recursive membership is stored. The native federation adapter translates reference arrays; it does not expand albums or implement membership semantics.

## Compatibility

`manual_collections_v1` advertises membership endpoints and metadata. `collection_rule_edit_v1` additionally advertises atomic frozen creation and name/rule editing. `query_editor_v1` exposes the read-only core visual codec for graphical rule edits; clients render its document without implementing another query parser. A manual public view has an empty expression, preventing older clients from accidentally replaying its retained automatic rule. Clients resolve by immutable ID and revision. Older engines preserve the reserved expression as stored text but refuse its unknown query grammar; they do not downgrade it to a smart rule. A Phémios write requires the capability and never retries as a legacy replacement.

See the [personal API](../server/personal.md#manual-collections) for wire details. The CLI can run/list/copy/play/export music-only manually authored collections through the same evaluator; its existing `--query` operation intentionally replaces a definition. Interactive membership creation/editing is exposed through the personal API and Phémios.


Explicit station snapshots use the same manual definition and revision, with no second catalogue or playlist persistence. The `radios` field is omitted when empty, preserving existing music-only documents. Phémios uses its existing mixed playback queue for playback; the core stores public identities and never resolves streams. See the [radio wire contract](../server/personal.md#radio-snapshots-in-manual-collections).
