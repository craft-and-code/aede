# aede-contents

Aède uses `find_titles` for tracks and Zénodote for the entries of a book. An exact normalized match displaces all partial matches. Literal punctuation, empty input, homonyms and source order retain the semantics of `aede track`. Every candidate title is normalized at most once.

Apply `Window` after matching and any application filters. Offset counts rows from zero. The visible bounds are one-based. Track IDs, chapter numbers, hierarchy and destinations belong to the caller. An empty window has no visible bounds.

Use `Window::find_titles` when paginating a stream of titles without further filters. It counts every hit, retains only the selected rows and resets both when an exact match supersedes earlier partial matches. Aède keeps the full title lookup so its artist, album and comment filters run before pagination.

Run `cargo test --locked --offline -p aede-contents` from the workspace. Publish after `aede-query` and before the consuming releases.
