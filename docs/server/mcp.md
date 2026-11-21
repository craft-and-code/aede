# MCP companion

The optional `aede-mcp` executable lets a Model Context Protocol client ask questions about a local music library. It uses the existing Aède HTTP API and the account supplied when you configure the client.

## What you can ask

- **Search the catalogue** for an artist, album or track, including a specific pressing.
- **Inspect credit coverage** to find editions or recordings with missing identifiers or pending enrichment.
- **Compare two local editions** and see how Aède aligns their tracks.

The companion exposes catalogue reads. It does not start playback, change the library, administer accounts or read Phémios logs.

## Connect on the same machine

1. Start [Aède's local HTTP server](start.md). Take note of its port.
2. Obtain a [session token](accounts.md) for a dedicated non-administrator account. An auditor account is sufficient. Save just the token in a file accessible only to your account. Use mode `0600` on macOS and Linux.
3. Configure your MCP client to start the `aede-mcp` executable (or `aede-mcp.exe` on Windows) as a local **stdio** server. Substitute the real paths and port in this example.

```json
{
  "command": "/path/to/aede-mcp",
  "env": {
    "AEDE_MCP_URL": "http://127.0.0.1:8787",
    "AEDE_MCP_TOKEN_FILE": "/private/path/aede-mcp.token"
  }
}
```

The server address must be an HTTP loopback address. The example uses Aède’s default local HTTP port. If the session expires, sign in again and replace the token in the file. The companion follows Aède's account permissions and restrictions. Your MCP client may send retrieved catalogue data to its configured model, so check the client's data settings before connecting a personal library.

## Release packaging

The optional companion is a separate prebuilt executable. A local build can be staged in the ignored `dist/mcp/` directory of an Aède checkout. The distributed CLI archives can include matching binaries built in a private GitHub repository.

### Configure the private repository

1. Create a private GitHub repository for the companion source and its Actions workflow. The workflow runs on Apple Silicon, Linux x86-64 and ARM64 (musl), and Windows x64. A manual run is useful for checking those builds before tagging.
2. In the public Aède repository under **Settings → Secrets and variables → Actions**, set the variable `AEDE_MCP_REPOSITORY` to the private repository's `owner/name`. In the same area, store a fine-grained token with **Contents: Read-only** access restricted to that repository as the secret `AEDE_MCP_READ_TOKEN`.
3. Push the intended Aède version tag to the private repository first. Wait for its workflow to create a private GitHub Release with the binaries, SHA-256 files and license notices. Then push the same tag in Aède. Its release workflow retrieves the files for each target, checks the executable's SHA-256 and includes it in that target's CLI archive.

Leave `AEDE_MCP_TARGETS` unset to include every target. Set it to a comma-separated list of Rust targets to restrict inclusion, for example `aarch64-apple-darwin` for Apple Silicon only. Each asset is named `aede-mcp-<target>` with `.exe` on Windows, and has matching `.sha256` and `.LICENSES.txt` files. A tagged build requires the complete set for each enabled target. The built companion becomes downloadable when the Aède CLI archive is published. Its source remains in the separate private repository.
