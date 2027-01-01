# aede-jobs

Aède and Zénodote share the in-process task lifecycle, positive decimal IDs, bounded command output, progress and retention policy. The host serializes transitions under its registry lock, authorizes access, runs the worker and decides where publication becomes irreversible. Cancellation is a request. Only an acknowledged stop ends in `cancelled`. A successful command can still fail if validation or publication fails.

Task context and cancellation handles are omitted from the wire representation. Keep credentials outside the registry. Never evict active work. A process restart discards task records.
