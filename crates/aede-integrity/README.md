# aede-integrity

Shared by Aède and Zénodote. The default library supplies container reports, stable verdict keys, reference validation and ordered parallel batches. It has no dependency on either catalogue, any codec or SQLite.

- Split the work into slices of `SAVE_EVERY` (250) or fewer. `run_batch` schedules each input once and returns results in selection order. Zero workers selects available parallelism. Limit concurrency further for memory-heavy formats. The caller commits each completed batch and owns cancellation, stale evidence and retry policy.
- Keep a missing checksum (`NothingToCheck`) distinct from a successful checksum (`Intact`), a structural or checksum failure (`Damaged`) and a read that could not finish. Only complete checks produce persistent reports. Aède owns audio verification. Zénodote owns archive and PDF checks.
- With `sha256`, `audit_file` compares all bytes of a regular file with an optional 64-digit hexadecimal SHA-256. A first observation yields `MissingReference`. The caller decides where a trusted reference comes from. Enable `json` alongside `sha256` for the version-1 `whole_file_bytes` response.
- The reader uses the size at open time and probes at most one byte beyond it. Growth, truncation or replacement ends the comparison with an error. A continuously appending writer cannot prolong the read indefinitely.
- Use `Source` to retain one handle across a digest and format check. `audit` rewinds before reading and checks file identity afterwards. When using `reader` directly, seek to the intended position and call `validate` before using the result. A file can change after the final check. Applications must still guard their own publication step.

Run `cargo test --locked --offline -p aede-integrity --all-features` from the workspace. Publish this library before the consumers that depend on it. During development each application resolves the shared source through its local path dependency.
