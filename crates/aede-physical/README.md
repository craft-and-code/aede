# aede-physical

Shared Rust domain logic for physical music and book inventories. The host resolves the owner, generates random copy and photo IDs, implements `InventoryItem` and persists the result atomically. Use a validated inventory before editing. A loan or return can change several records in one call. Persist every changed revision together with any original photo bytes.

The library checks containment within one account, history and reference limits, optimistic revisions, amounts in minor units, packing lists and GS1 check digits. Statistics cover one owner's entire inventory. Only top-level owned and for-sale objects contribute to the value per currency.

Lending requires an owned or for-sale copy and eligible contents. A new loan may start on the previous return day. A partial return closes each completed enclosing box in the same loan group, using its latest component return date. An explicit return cannot predate an already returned component. These checks apply to new edits so older histories remain readable and outstanding loans can still be returned.

Aède keeps its music-specific fields, provider attribution, [private photographs and backup format](../../docs/design/physical-collection.md). Zénodote owns book formats, ISBNs, links to catalogue editions and SQLite storage. Neither application depends on the other's store.
