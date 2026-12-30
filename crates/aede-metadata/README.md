# aede-metadata

Shared text edit rules for Aède and Zénodote. A field maps to an ordered list of values. An empty list clears it. The round-trip check only compares requested fields, including value order and multiplicity.

The host owns the field vocabulary, revisions, persistence, attribution and undo. Aède verifies a staged media file. Zénodote checks catalogue projections and explicitly staged book edits. Both applications delegate byte-exact backup and replacement to [aede-file-edit](../aede-file-edit/README.md). This crate has no dependencies.
