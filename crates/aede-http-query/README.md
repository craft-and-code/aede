# aede-http-query

Shared request rules for the two local catalogue APIs. Pass already decoded values without trimming. Hosts select the allowed parameters, choose the searchable fields and translate errors into their native HTTP responses. The window applies after filtering and ordering. The expression grammar remains in `aede-query`.

The crate has no runtime dependencies.
