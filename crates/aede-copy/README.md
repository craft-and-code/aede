# aede-copy

Shared filesystem support for Aède and Zénodote. The applications choose sources, check permissions and watched roots, and interpret the results. This crate has no catalogue, account, media parser or encoder. It uses `aede-query` for portable name folding. On Windows it also uses `same-file` to compare the live staging directory handle with the directory at the original path before publication and cleanup. Adding a child can change the creation time reported by compatibility layers.

## Planning

- Use an existing canonical destination that is separate from all watched roots. The host checks both directions of overlap.
- Reserve paths in deterministic order with `Placement::place`. Supply a slash-separated output path, a source identity, a spelling policy and a function that understands the source's directory syntax. Files and folders share each parent namespace. The returned path uses native separators.
- Use `names::restricts_names` only for real transfers. Previews must skip all filesystem probes. `validate_destination` checks the existing components of a planned relative path, including every parent.
- Before a real transfer, call `validate_filesystem_names` with the complete set of relative paths. For new outputs without explicit replacement, call `validate_new_publication` to test hard-link support. `free_space` provides a best-effort estimate when the host can run POSIX `df`.

## Transferring originals

`copy_one_checked_below` stages a single regular file under an existing base. `copy_guarded_below` adds a host admission check within the source snapshot. The admission check also runs on resume. The crate checks the destination tree again after admission and rejects a destination that resolves to the source. On Unix it compares the device and inode as well, so a separate hard link to the original cannot count as a copy or qualify for replacement. Zénodote compares the source with the SHA-256 stored at scan time. Aède keeps its own source and media admission.

A matching size is the default resume heuristic. `verify_existing` compares the existing output with its source. `verify` syncs and reads back new staged copies. Mismatches retain the destination until explicit replacement. Temporary output uses a private sibling directory. A new file is published with an exclusive hard link. Replacement uses rename. Before publication, `TemporaryOutput` checks the private directory's identity and requires a regular staged file. Cleanup checks the directory again. If it has been redirected or replaced, the new occupant is left alone.

A host must control access to its directory tree throughout a transfer. Filesystem probes and repeated checks cannot exclude an external process changing parent directories concurrently. Abrupt process termination can leave private staging directories. Never infer a successful copy from one of those directories.
