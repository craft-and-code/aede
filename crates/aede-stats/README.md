# aede-stats

Deterministic catalogue statistics used by Aède and Zénodote. The library operates on values supplied by the caller. It opens no files, databases or network connections.

- `Breakdown::record` counts observations and adds their byte sizes with saturation. `ordered` sorts by the original key before formatting each label. `ranked` orders by descending frequency and then by ascending label.
- `Decade::of` groups years chronologically, including years before 1000. Zero and absent years form the final `No year` row.
- `top` ranks counts by descending frequency and ascending stable key, then applies the requested limit. The caller deduplicates members according to the host's catalogue identity rules.
- `ratio` returns a fraction with zero for an empty population. Compute it before slicing subsidiary lists.

The default build uses the standard library. The optional `serde` feature lets a host serialize `Bucket` rows directly. Aède keeps the existing `aede_core::stats::Bucket` path and JSON renderer.

Aède handles track placement, album membership, credits, audio quality and listening evidence. Zénodote handles works, editions, files, bibliographic evidence and owner-scoped reading records. Each product defines the units and access rules for its own report.
