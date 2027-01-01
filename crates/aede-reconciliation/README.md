# aede-reconciliation

A dependency-free library used by Aède and Zénodote. A newer imported annotation replaces a whole record. Existing data wins ties. A reattachment requires a waiting source, a compatible destination and no occupied target. Undo requires an unused decision, an empty source and a matching destination snapshot.

Each host owns identity evidence, owner selection, snapshots, persistence and transactions. The crate does not infer a match from a catalogue ID, a path or a title.

For automatic matches, filter on host evidence first. Use `unique_candidate` on all matching copies, then `retain_uncontested` on the proposed moves keyed by owner and source. Test destination occupancy separately. Removing an occupied copy before deciding uniqueness could silently choose its neighbour.

For explicit review, `revision` binds the owner, both endpoints and the ordered snapshots supplied by the host. Aède supplies two personal snapshots. Zénodote supplies the operation and ordered file decisions for a SQLite transaction. Compare the preview again when committing. This process-local edit guard provides no authentication or persistent integrity guarantee.
