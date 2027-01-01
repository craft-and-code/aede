# aede-doctor

Offline diagnostic reports for Aède and Zénodote. Each application gathers evidence in its own snapshot and implements `Diagnostic` on its existing issue type. Application code owns the catalogue, owner selection, domain checks, presentation and JSON fields.

`Report::new` applies the severity filter and orders errors, warnings and information, then the domain comparison. The stable sort preserves ties. `summary` and `categories` cover the entire selection. `page` borrows a zero-based window of details, with `DEFAULT_LIMIT` for the CLI or `usize::MAX` for all remaining rows. Enable the optional `serde` feature for lowercase severity values in stored data.

`missing_numbers` formats up to twelve gaps from a lazy sequence. The caller chooses whether numbering starts at one or at the first known position. Supply normalised names to `initialism` and `shortened`. The latter requires separate evidence of a shared edition or release. Review suggestions before changing a catalogue.

Run `cargo test --locked --offline -p aede-doctor --all-features` from the workspace. The crate can be released independently after both applications pass report ordering, pagination and compatibility checks.
