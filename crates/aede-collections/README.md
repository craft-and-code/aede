# aede-collections

Aède and Zénodote share the rules for saved queries and manual sets. The library depends on `aede-query` for name folding. It has no database, account or transport dependency.

- `Mode` distinguishes live queries from the bounded `manual-v1:` JSON envelope. Each engine defines and checks its own versioned payload.
- `parse_rule` and `replace_rule` check user input before dispatching to the engine's parser. Replacing a manual set with a query requires an explicit return to automatic updates.
- `freeze` evaluates a rule once under the caller's lock, caps the distinct members and keeps the original query even for an empty selection. `edit_members` applies set changes. `reactivate` restores the retained query and refuses a manual collection created without one.
- `write_revision` feeds the original field encoding to the caller's digest. The ID, name and complete stored definition determine the revision. The favourite mark and changes in live query results are independent.

Aède resolves tracks, albums and radio snapshots. Zénodote resolves editions and expands works. Each application owns authorisation, locking, revision checks, reference validation, count checks at commit, and persistence. See the [collection design](../../docs/design/manual-collections.md#shared-domain-and-persistence).

Use `cargo test --locked --offline -p aede-collections` in the workspace. The initial local version is 0.1.0. Release the compatible `aede-query` dependency before publishing this crate.
