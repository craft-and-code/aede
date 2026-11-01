# Manual and intelligent collections

## UX decision and scope

Keep one Create action in Collections. Its form defaults to **Intelligente** and offers **Manuelle — contenu choisi** in a labelled mode selector. Each saved row has a text-and-icon mode badge. The intelligent badge exposes **Figer les résultats actuels**; the manual badge exposes **Modifier le contenu** and, when a source rule exists, **Réactiver la règle d’origine…**. Restoring the rule explicitly confirms that manual adjustments will be replaced.

This is a heuristic UX assessment and implemented task walkthrough, not a participant study. Fewer permanent buttons alone does not establish better usability. Discoverability, visible status, reversibility and an efficient empty-collection task also matter.

| Option | Benefit | Cost | Decision |
| --- | --- | --- | --- |
| Two permanent Create buttons | Both entry points immediately visible | More toolbar controls; users must choose before seeing explanations | Unnecessary for a secondary creation mode |
| Intelligent creation only, then a freeze icon | Compact toolbar; natural snapshot task | Building an unrelated collection requires an artificial rule; an unlabelled icon hides both action and state | Retain freeze, but not as the sole manual entry point |
| One Create form with a mode choice, plus labelled mode actions | Existing default unchanged; manual empty and snapshot tasks both available | One extra field in the form; contextual actions require opening the badge | Implemented |

The recommendation applies [Nielsen's visibility, recognition, user control, error prevention and minimalist-design heuristics](https://www.nngroup.com/articles/ten-usability-heuristics/). A labelled disclosure exposes related secondary actions from one control, consistent with the purpose of [Apple pull-down buttons](https://developer.apple.com/design/human-interface-guidelines/pull-down-buttons). These principles guide this design; they do not prove user preference for it.

## Task walkthroughs

- Snapshot: open the intelligent badge, read that its rule is retained, freeze current results. The same collection ID and shortcuts remain, and the badge becomes Manual.
- Build from scratch: use Create, choose Manual, enter a name, then open Edit content. Search and add current albums or individual tracks through the existing shared library picker.
- Adjust: remove a stored track or add a current selection. Adding an album snapshots its tracks now; later scans do not silently add new tracks from it. Missing tracks remain visible as unavailable, with explicit removal.
- Return to automatic updates: open the manual badge, restore the original rule and confirm replacement of manual adjustments. A collection created empty has no original rule, so it offers no restore action.
- Recover: stale revisions, unknown references, oversized selections and unsupported engines produce visible errors without silently replacing the collection or widening its result. Auditors can read but cannot change content.

Keyboard users activate ordinary buttons, tab through the disclosure and editor, and dismiss the disclosure with Escape. A native modal confines editing focus. Mode is communicated in text, not color alone. Storybook exercises freeze/restore confirmation, manual editing, unavailable entries and empty states with fictional data. Physical touch and user preference still need participant/native acceptance; browser scenarios are implementation checks.

## Shared domain and persistence

`aede-core::collections` owns validation, snapshot evaluation, album expansion, membership edits and the versioned codec. The existing expression field stores either a query or `manual-v1:` followed by a version-1 JSON object containing sorted unique original track references and an optional retained rule. No personal-store format bump or second membership store is needed. The same query evaluator selects manual membership for CLI display, playback, copying and exports. Collections are sets, not ordered playlists: repeated occurrences and insertion order are not retained.

Bounds are 4096 stored tracks, 512 KiB for the complete encoded definition, 8192 bytes for a retained rule and 128 album/track references per edit. Every edit is validated in full before the personal store is atomically saved. An opaque revision binds content edits and paged playback to the selected definition. It is an optimistic-concurrency token, not an authentication or audio-integrity checksum.

The server owns account authorization and the writer lock. Phémios only renders modes, forwards source-qualified references and admits captured-owner responses. It reuses the existing library search, member-row presentation, private query paging and exact collection playback. The native federation adapter translates reference arrays; it does not expand albums or implement membership semantics.

## Compatibility

`manual_collections_v1` advertises these endpoints and metadata. A manual public view has an empty expression, preventing older clients from accidentally replaying its retained automatic rule. Clients resolve by immutable ID and revision. Older engines preserve the reserved expression as stored text but refuse its unknown query grammar; they do not downgrade it to a smart rule. A Phémios write requires the capability and never retries as a legacy replacement.

See the [personal API](../server/personal.md#manual-collections) for wire details. The CLI can run/list/copy/play/export manually authored collections through the same evaluator; its existing `--query` operation intentionally replaces a definition. Interactive membership creation/editing is exposed through the personal API and Phémios.
