# aede-sources

Shared review decisions, confidence and compact proposal selectors for Aède and Zénodote. Hosts own provider identity, conflicts, storage, and the eligibility of each link. Persist exact keys. A selector is only a display and selection aid. The optional `serde` feature serializes decisions as `accepted` or `rejected`.

The [walkthrough](src/walkthrough.rs) supplies the choice vocabulary, session position and action counts used by both local CLIs. An empty line skips a card. EOF ends the session. A save request does not advance until the host persists the decision and replaces the displayed card. When undo removes a card, its successor takes its place. The host chooses how to validate the displayed evidence, handle an unavailable record and present the summary.

Use `Session::read_action` for line input. A reply is limited to 4,096 bytes including its line ending. An error stops the session so an oversized reply cannot become several actions. The shared `literal` formatter escapes controls, Unicode line separators and explicit bidirectional formatting marks on review cards. It leaves the stored evidence intact.
