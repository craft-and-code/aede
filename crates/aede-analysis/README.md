# aede-analysis

Aède and Zénodote share the work selection and publication checks for local analysis. Each application owns the measurements, their validity rules, the persistent store and the report format. The library uses `aede-copy` for file identity checks and has no audio, book parser or database dependency.

## Contract

1. Call `plan` with the selected inputs and a reuse predicate. It preserves order inside each group. Forced work skips the predicate. Keep the original groups when rechecking cache hits after decoding.
2. Before expensive work, call `report_snapshot` for each requested destination. A missing file is a potential new report. A symlink or another non-regular entry is an error. The host checks reserved paths and decides which existing reports it can replace.
3. Save measurements separately from optional reports. Call `publish` with the original snapshot, an atomic create-only writer and a replacement writer. A replacement requires a matching file snapshot immediately before the callback. This check is optimistic. It does not lock the directory against concurrent writers.
4. Aède keeps FlacCompagnon cache and report handling in its [analyze command](../aede-cli/src/commands/analyze.rs). Zénodote keeps versioned, file-specific observations in SQLite and optionally writes its own JSON format.

## Verification

Run `cargo test --locked --offline -p aede-analysis` for ordering, forced work, substituted reports and symlinks. Each workspace exercises its own analysis and report writers through CLI tests.
