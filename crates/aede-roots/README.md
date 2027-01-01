# aede-roots

Aède and Zénodote use this library to plan changes to watched folders. Each application owns its catalogue, CLI and publication transaction.

- `resolve_path_identity` resolves native paths and links, retaining missing suffixes on disconnected volumes. It refuses to interpret a parent component after a missing path. `resolve_utf8` also checks that a stored name can round-trip through UTF-8.
- `plan` takes the watched folders for `Action::RemoveRoot` or the exclusion list for `Action::Exclude` and `Action::Include`. Pass the current rules from the same revision that will be updated. Exact stored names take priority on removal, including a relative argument or trailing separator that names the same stored directory. Raw parent components still require a valid traversal. Removing a nested exclusion reports a surviving parent rule.
- `alternate_spelling` checks the current volume for a change in directory spelling, retaining any missing suffix. A renamed entry on a case-sensitive volume remains distinct. On Windows, a different spelling from the parent directory is accepted only when same-file confirms the directory identity. Replacement links do not transfer a rule to the new target. `exclusion_paths` adds these spellings to the scan lookup without rewriting the saved rule.
- `covers` matches whole path components. `traversal_roots` collapses ordinary overlapping walks while preserving explicit hidden, unavailable or otherwise unreachable children. Applications choose which roots to persist. Zénodote retains explicit subfolders for relative copy paths.

A caller still checks access to newly selected directories and decides when to prune excluded entries, follow links, rescan or defer. Planning an edit does not write to the filesystem or start a watcher.

Run `cargo test --locked --offline -p aede-roots` in the workspace. The two applications use versioned path dependencies during development. Publish this package before `aede-core` and dependent CLI packages.
