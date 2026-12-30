# Aède MCP

This workspace crate is the single maintained MCP implementation for Aède and the Phémios relay. It contains the former standalone private companion, including account-scoped read tools including `artist_discovery`, together with the full local CLI profile and the Phémios application command model.

The [local runtime](../aede-mcp-runtime/README.md) shares stdio transport, process ownership and job capture with Zénodote. Aède keeps both tool profiles, their configuration and the Phémios relay here.

- **Local operator:** the real configured CLI, owned jobs and the optional Phémios application/player relay.
- **Account reads:** the original loopback HTTP tools, constrained by the selected Aède session and parental policy.

There is no separately maintained private MCP module or dependency on the former sibling project. Private session files and Phémios descriptors remain local runtime data; they are not source packages. Repository visibility is a separate hosting decision.

The Phémios relay includes moods, original artwork and the administrator-only file-tag editor. Approval of a file-tag batch takes place inside Phémios. A secondary administrator enters the primary administrator’s password for each batch.

Build and check from the workspace root:

```sh
cargo build --locked -p aede-mcp -p aede-cli
cargo test --locked -p aede-mcp-runtime -p aede-mcp
python3 crates/aede-mcp/tests/stdio_smoke.py target/debug/aede-mcp target/debug/aede
```

See [the MCP documentation](../../docs/server/mcp.md), [client configuration](../../docs/mcp/install.md) and [usage](../../docs/mcp/usage.md). Release packaging builds this crate beside the CLI; no private companion release or repository token is required.
