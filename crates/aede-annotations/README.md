# aede-annotations

A dependency-free library for the personal fields shared by Aède and Zénodote. Each application resolves a target in the current owner's catalogue and passes mutable references to four fields through `Fields`. No record layout or database format is shared.

- `Edit::Favourite` sets the direct preference. `Edit::Rating` accepts one to five stars or an explicit removal.
- `Edit::Note` preserves nonblank text, including line endings. Append inserts a blank line after the previous text. `ClearNote` removes only the note.
- `labels_of` reads comma-separated CLI labels. `Edit::Tags` validates the request before changing the set and reports the labels actually added or removed. `ClearTags` is separate so an invalid label list cannot erase existing tags.
- `Change::changed` indicates whether to save. `updated_at` preserves monotonic timestamps. `is_empty` checks only these four fields. The host checks any additional preferences before removing a record.

For a target with just a note and tags, use `NoteEdit::apply` on an `Option<String>` and `TagEdit::apply` on a `BTreeSet<String>`. These are the same operations that `Fields::apply` calls. Zénodote uses them for passage notes without assigning ratings or favourites to book excerpts. It checks the complete selection and saves its changes in one transaction. Clearing a note leaves deletion of the passage to the host.

Aède uses the library through `aede_core::user::Annotation::edit`. Its existing JSON, SQLite records, relationship annotations and audio-specific preferences remain in Aède. Zénodote applies edits during an immediate SQLite transaction. Owner selection, target resolution, file identities, copying, recovery and query inheritance are application responsibilities.

Run `cargo test --locked --offline -p aede-annotations` from the Aède workspace.
