# aede-mcp-runtime

Aède and Zénodote share the lifetime of a local MCP session and its CLI jobs. Both products define their own tool schemas and permissions. This crate has no catalogue, media, account or HTTP client dependency.

## Integration

With the default `stdio` feature, create one `Local::configured(Profile { ... })` per connection. The host chooses the executable and environment variable names. Supply an absolute data directory. An explicit executable must be absolute, otherwise the companion looks for the named sibling binary. A missing data directory can be created by the CLI. An existing regular file is rejected as a directory. The configured CLI cannot be the MCP launcher itself.

Keep a clone of `Local` in the product's tool handler. Forward literal argument arrays and optional finite text to `start`, then use `status` and `stop` with the returned job number. Run the handler with `run(local.serve(handler))`. The shared transport observes broken responses even when the input pipe stays open. Disconnection and handled signals retire the job registry and stop owned process groups. The transport cancels blocked writers when the SDK finishes its response drain. On Linux and macOS the runtime checks for leader exit without releasing the process ID before retiring remaining group members, even when they have closed all inherited pipes. On Windows the Job Object keeps the group under ownership. Stopping a job cannot undo completed writes.

The child inherits the working directory and local user permissions. It receives the fixed catalogue via the configured home variable. The runtime rejects `--data` overrides and NUL in arguments. It invokes the executable directly and supplies no terminal. These controls do not restrict access to files that the operator can open using the CLI.

- Each connection can run four jobs and retain sixteen records. When full, it evicts the oldest finished record only after another job has started. A launch failure preserves the previous records and the next identifier.
- Requests accept up to 1,024 arguments totalling 128 KiB and 1 MiB of stdin text. OS limits can be lower.
- Each stream retains its last 256 KiB with total byte count, truncation, UTF-8 conversion, completion and read errors. Check both streams, input completion and CLI exit status. A failed CLI command remains a readable job. A stopped group has `success: false`, even if the group leader had already returned exit code zero.
- With `default-features = false`, only `owned_process` is available. The Aède HTTP server uses this API for its own workers without the MCP SDK. Unix uses process groups and Windows uses Job Objects.

## Checks

Run `cargo test --locked -p aede-mcp-runtime -p aede-mcp` and the [Aède stdio smoke test](../aede-mcp/README.md) from the Aède workspace. The Zénodote workspace exercises the same runtime through its own `tools/check.sh`. Each application maintains its own dependency lockfile.
