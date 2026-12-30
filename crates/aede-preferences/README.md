# aede-preferences

Aède and Zénodote use this dependency-free crate for private application settings, preferred editions and pending selections. Each application supplies the authenticated owner, JSON decoder, catalogue identities and storage transaction.

- `ClientPreference` and `validate` check key syntax, stored JSON size and unique owner/key pairs. Aède keeps its existing public type and on-disk representation.
- `Patch::new` accepts 1–32 distinct settings for one application namespace. Hosts reject duplicate JSON members before decoding to a map. A value of `Some("null")` stores JSON null. `None` removes the key where the host exposes removal. Validate stored rows first. Apply the patch under the writer lock and publish only on success. A host loading one owner's rows passes the number of omitted rows in that transaction. The resulting limits are 64 keys per owner and application, 8,192 rows per store and 8,192 bytes per JSON value.
- `choice` resolves available selections within a group already checked by the host. Duplicate references to one edition agree. Conflicting choices require explicit resolution. Aède owns MusicBrainz and CUE eligibility. Zénodote uses work and edition IDs.
- `additions` keeps the first occurrence of each new identity, leaving existing selections in place. The owner and store limits are 256 and 1,024 pending entries. Each engine determines availability, batch membership and completion evidence.

Run `cargo test --locked --offline -p aede-preferences`. The two workspaces currently use versioned paths. This package can be published independently before its consumers once both suites pass.
