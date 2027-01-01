# aede-process

Run an explicitly selected local helper without a shell or interactive input. The caller chooses the program and arguments and checks the output before publishing it. Aède uses this for FFmpeg conversions and Zénodote for EPUBCheck. The program and its environment must be trusted.

`capture` drains both output pipes concurrently under separate byte limits. The caller supplies the deadline and cancellation check and interprets the returned exit status. Aède keeps fingerprint parsing and path admission in its core. Zénodote owns page rendering, recognition and confidence checks. These commands require a direct local executable that does not pass its pipes to background jobs.

`run` discards stdout, drains stderr, retains at most 4 KiB and reports the last two nonempty lines on failure. Streaming decoders can use the same tail reader directly. The crate uses only the standard library. It does not discover, download or install programs.
