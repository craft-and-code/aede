# Aède — Claude Code instructions

Aède is a local-first music library engine written in Rust. It scans music folders into a persistent graph-based catalog of releases, recordings, tracks, artists, credits, relations, user annotations and external source claims.

The project is developed incrementally through the milestones defined in `docs/design/roadmap.md`.

## 1. Before changing code

At the start of a session:

1. Read `docs/coding/current-state.md`.
2. Read the relevant milestone/task documentation.
3. Inspect the existing implementation before proposing changes.
4. Follow the architecture and invariants already established in the repository.
5. Do not re-implement behaviour that already exists elsewhere.

Do not read unrelated documentation unless the current task requires it.

When a milestone is completed, the next milestone should normally start in a new Claude Code conversation.

## 2. Project priorities

These are fundamental properties of Aède:

- Local-first: no network access unless explicitly requested by a command.
- Ordinary catalogue operations never modify audio files or their tags. The explicitly reviewed, named-administrator file-tag API is the sole exception: preserve encoded audio, require original-administrator approval for other administrators, and retain original-file backups.
- External metadata is stored beside local data, never over local truth.
- External claims retain their source and provenance.
- The catalog is a graph, not an album/artist hierarchy.
- Persisted data must remain compatible across versions unless an incompatible change is explicitly designed.
- Derived data must remain distinguishable from data read from files or supplied by external sources.
- Deterministic catalog construction is required.
- A command must either answer the question it was asked or refuse; it must never silently ignore an argument or option.
- User data must not be destroyed implicitly.
- Every important behavioural rule must have a test.

## 3. Architecture

### Workspace

- `crates/aede-core` — domain model, catalog, storage and library logic.
- `crates/aede-accounts` — account identities, credential policy, roles and client keys.
- `crates/aede-moods` — explainable tag/genre atmosphere rules, bounded audio descriptors and private exemplar proximity, without decoder/filesystem/network dependencies.
- `crates/aede-dsp` — decoded audio sample processing, independent of the catalog.
- `crates/aede-audio` — shared optional progressive decoding, bounded PCM handoff and minimal device playback, without accounts or catalog dependencies.
- `crates/aede-presets` — shared local presets and protected document publication.
- `crates/aede-autoeq` — explicit optional prepared-profile discovery/download and its cache.
- `crates/aede-devices` — explicit discovery, control and original-audio transport for LAN players.
- `crates/aede-server` — local HTTP/JSON/WebSocket API over the core.
- `crates/aede-cli` — command-line interface and user-facing behaviour.
- `crates/aede-mcp` — stdio MCP companion: local CLI jobs or account-scoped HTTP reads.
- `docs/` — architecture, design decisions, milestone plans and behavioural documentation.
- `tools/` — development and verification scripts.
- `site/` — project website.

Keep catalog domain logic and protected file persistence in `aede-core`. Keep account and credential rules in `aede-accounts`, without a dependency on the catalog or HTTP. Keep network-player protocols and selected-original media transport in `aede-devices`, without a dependency on `aede-server`. Keep catalog HTTP routes, authorization and process-local sessions in `aede-server`. The CLI should orchestrate commands and presentation, not duplicate domain rules.

### Domain model

The model is graph-based.

- `Release` represents what users commonly call an album.
- `Recording` represents a recorded performance.
- `Track` represents the position of a recording within a release.
- Credits and relations are first-class data.
- Do not simplify the model into an album → artist hierarchy.

Domain vocabulary follows MusicBrainz terminology.

### Storage

`crates/aede-core/schema.sql` is the executed catalogue schema. Typed tables hold stable catalogue fields; tags and variable metadata remain JSON. Independent personal/account stores and portable backups retain their JSON representations.

- Catalogue tables retain domain vocabulary; independent personal/account JSON stores must not be moved into this schema.
- Incompatible portable JSON changes require a `FORMAT_VERSION` change; the SQLite backend schema has its own version and migration.
- Adding an optional field is normally backward-compatible and does not require a format bump.
- Derived/inferred data has its own rule/versioning mechanism where required.

## 4. Rust rules

- Rust 1.89+.
- Follow the existing `rustfmt.toml` and `clippy.toml`.
- Prefer simple, readable Rust over clever abstractions.
- Minimize visibility: prefer `pub(crate)` over `pub`.
- Borrow rather than clone when practical.
- Do not introduce `unsafe` without explicit justification and discussion.
- Library code must not use `unwrap()` or `expect()`.
- Parsers must handle truncated, corrupt and malformed input without panicking.
- Never silently swallow errors.
- Comments explain why, not what.
- All repository-facing text is written in English.

See `docs/coding/engineering-rules.md` for detailed project-specific rules.

## 5. Tests

- Every bug fix starts with a failing test.
- Keep tests out of production `.rs` files. Put unit tests in sibling
  `*_tests.rs` files and declare them with `#[cfg(test)]` and `#[path = "..."]`
  so they retain access to private implementation details.
- Integration tests live in `tests/`.
- New supported audio formats require real fixtures.
- Tests must assert behaviour, not implementation details.
- Avoid process-global state in tests.
- Test names describe observable behaviour.
- Do not weaken an existing test merely to make a change pass.
- For filesystem or path tests, follow [Portable path tests](docs/coding/engineering-rules.md#portable-path-tests).

Do not update test counts manually during normal development.

The current verified test count is maintained in `docs/coding/current-state.md` and should only be updated when the test suite has actually been run.

## 6. Verification

The repository's verification script is authoritative:

```sh
tools/check.sh
```

Before committing, run:

```sh
tools/check.sh
```

Useful individual commands:

```sh
cargo test
cargo fmt
cargo clippy --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps
```

When testing locally, use the smallest relevant command first. Run the complete verification before committing.

Claude Code may inspect and reason about Rust code, but if Rust execution is unavailable in the current environment, do not claim that compilation or tests passed. State clearly what was and was not verified.

## 7. Network and external services

Network access is explicit.

- Do not add automatic network access to normal catalog operations.
- External services are accessed only through the appropriate explicit command/pass.
- Respect service rate limits.
- Never overwrite local metadata with external metadata.
- Keep source attribution with externally supplied data.
- Avoid network requests when the required identifier/data is already available locally.

## 8. Dependencies

Do not add a dependency automatically.

Before proposing a new dependency:

1. Explain why the existing standard library or current dependencies are insufficient.
2. Explain what the dependency replaces or enables.
3. Consider dependency-tree size and maintenance.
4. Ask before introducing it.

Current important dependencies include:

- `lofty` — supported audio/container/tag formats where the project does not provide its own parser.
- `ureq` — optional network functionality.
- `flaccompagnon-core` — decoded-audio analysis, pinned to a FlacCompagnon Git tag.

## 9. CLI behaviour

The CLI is part of the public contract.

- Invalid options are errors.
- Invalid option values are errors.
- Options that a command cannot honour are errors.
- Never silently ignore user input.
- Output must remain understandable for humans.
- JSON/CSV/M3U output must remain machine-readable.
- Long-running commands should report progress and preserve completed work where appropriate.
- Destructive operations require explicit confirmation unless an explicit non-interactive confirmation option is supplied.

## 10. Documentation

Do not duplicate information unnecessarily.

Do not enforce a maximum line length in Markdown files; write and wrap lines
for readability.

Use fictional account names and generic paths in repository examples. Do not
copy personal identifiers, machine-specific paths or private anecdotes from
conversations or screenshots into documentation, comments or test fixtures.
Verification records should preserve technical evidence without identifying
the person or their private library.

- `CLAUDE.md` contains permanent instructions required during every coding session.
- `docs/coding/current-state.md` contains the current project state.
- `docs/coding/engineering-rules.md` contains detailed, stable engineering rules.
- `docs/design/roadmap.md` contains milestones and future direction.
- Topic-specific files under `docs/` contain detailed domain behaviour.

When a decision becomes permanent, document it in the appropriate documentation file rather than adding historical explanation to `CLAUDE.md`.

## 11. Working method

Work on one defined task at a time.

Before coding:

1. Identify the relevant files.
2. Explain the intended change briefly.
3. Check whether existing abstractions already solve part of the problem.
4. Implement the smallest coherent change.
5. Add/update tests.
6. Run the relevant verification.
7. Report exactly what was changed and what was verified.

Do not perform unrelated cleanup or refactoring while implementing a task.

Do not modify documentation merely to reflect transient implementation details.

Work is finished only when every new or changed user-visible name and text has an English version: CLI output, error and Doctor messages, API messages, setting names and documentation. Check the changes for text in another language before reporting completion.

## 12. Git

Commit messages:

- English.
- Imperative mood.
- Maximum 72 characters for the subject.
- One commit = one coherent idea.
- Do not mix unrelated formatting or cleanup with behavioural changes.

Do not create commits unless explicitly requested.

### Pull requests

Open a pull request as a draft and keep it a draft until the checks below are done. Before requesting review, its description must state:

- **Checks run:** each command with its result, and the platform it ran on. Name CI jobs that failed, were cancelled or are still pending.
- **Tried in the app:** the actions performed and what happened, with the operating system version and the exact Aède and Phémios revisions used together. If the tested build contains other branches or uncommitted changes, say so.
- **Test material:** what was really used, such as a physical disc in a drive, a decrypted folder on disk, an image or a generated fixture. A folder test is not a physical-disc test. For playback, say whether seeking and crossing chapter, clip and track boundaries were tried, and whether anyone listened to the output.
- **Not tested:** everything relevant that was not checked, including other platforms and hardware.

Claim only what was observed. When a maintainer reports a reproducible problem, add a failing test, fix it on the same branch and update the description before requesting another review.

## 13. Current milestone

The authoritative current state is:

`docs/coding/current-state.md`

Do not infer the current milestone from the conversation history. Read the file.
