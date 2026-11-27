# Install and connect the MCP companion

[Profiles and authority](../server/mcp.md) · [Commands and troubleshooting](usage.md)

Aède provides the `aede-mcp` stdio executable in its own workspace crate. An MCP client starts it locally; there is no public MCP URL to paste into a remote connector.

## Prepare the executables and catalogue

Use matching `aede` and `aede-mcp` executables from the same CLI archive or workspace build:

```sh
cargo build --release --locked -p aede-cli -p aede-mcp
```

Source builds produce `target/release/aede` and `target/release/aede-mcp` (`.exe` on Windows). Retain both in a stable directory. Rebuilding a different copy does not update the executables already configured in an MCP client.

`AEDE_MCP_DATA` names the **catalogue data directory**, containing the catalogue and personal stores. It is not a folder of audio files. To select Phémios's managed engine, use that engine's actual data directory. On macOS, its usual location is `~/Library/Application Support/fr.craftandcode.phemios/local-engine/engine`; replace `~` with the absolute home path when configuring MCP. Do not create another empty catalogue just to connect the assistant.

## Configure Codex

The configuration belongs to **Codex**, not Phémios. Add the following to `~/.codex/config.toml`, retaining its existing entries and replacing each example path:

```toml
[mcp_servers.aede]
command = "/path/to/bin/aede-mcp"

[mcp_servers.aede.env]
AEDE_MCP_CLI = "/path/to/bin/aede"
AEDE_MCP_DATA = "/path/to/catalogue-data"
```

Alternatively, with Codex CLI installed:

```sh
codex mcp add aede --env AEDE_MCP_CLI=/path/to/bin/aede --env AEDE_MCP_DATA=/path/to/catalogue-data -- /path/to/bin/aede-mcp
codex mcp list
```

Quote a complete shell argument when a real path contains spaces. Restart the configured MCP server in Codex after changing its executable or environment, or restart Codex if its current session retains the old connection. No Aède HTTP token or Google/OpenAI API key is required by this local stdio profile; the assistant client's own sign-in and subscription remain separate.

Codex's [official MCP configuration guide](https://learn.chatgpt.com/docs/extend/mcp) describes its configuration file, CLI registration and client settings.

### Control Phémios

To use its player, rebuild Phémios with the `local_player_control_v1` relay, then add this variable to the same `[mcp_servers.aede.env]` table:

```toml
AEDE_MCP_PHEMIOS = "/path/to/catalogue-data/phemios-player.json"
```

The directory must be the managed engine selected by `AEDE_MCP_DATA`. Open Phémios, sign into the local or server account selected in the App and restart MCP in Codex. Then inspect `phemios_control` with `{"action":"status"}`. An older Phémios build does not produce the descriptor; do not create it by hand. In integrated mode, playback uses `phemios_control` and an independent CLI player is refused.

## Verify the connection

Ask the assistant to inspect Aède's help, then read the library statistics:

```json
{"arguments":["help"]}
```

```json
{"arguments":["stats","--json"]}
```

These are `aede_command` inputs. Follow each returned `job` through `aede_job`; tool availability alone does not prove that the selected catalogue can be read. Confirm that the reported library matches the expected one before requesting a write.

## Claude and other local clients

The companion uses standard MCP over stdio, independently of Codex and the selected model. Claude Desktop uses a `mcpServers` entry in its MCP configuration:

```json
{
  "mcpServers": {
    "aede": {
      "command": "/path/to/bin/aede-mcp",
      "env": {
        "AEDE_MCP_CLI": "/path/to/bin/aede",
        "AEDE_MCP_DATA": "/path/to/catalogue-data"
      }
    }
  }
}
```

For Claude Code, use `claude mcp add --scope user --env AEDE_MCP_CLI=/path/to/bin/aede AEDE_MCP_DATA=/path/to/catalogue-data --transport stdio aede -- /path/to/bin/aede-mcp`. Quote complete arguments containing spaces. Add `AEDE_MCP_PHEMIOS` to the environment to control the running App, as described above. Other local clients use the same executable and environment with their own surrounding configuration.

Protocol fixtures exercise tool discovery and invocation across `2024-11-05`, `2025-03-26`, `2025-06-18`, `2025-11-25` and metadata-based `2026-07-28` requests. EOF and Unix SIGINT/SIGTERM stop owned CLI jobs. These tests do not claim acceptance in every branded client; approvals, timeout settings and enterprise policies remain client-specific. A Web-only remote connector cannot directly launch this local program. `AEDE_MCP_URL` names the upstream Aède API, not a public MCP transport endpoint.

See [Claude Code MCP configuration](https://code.claude.com/docs/en/mcp) and the [local MCP guide](https://modelcontextprotocol.io/docs/2026-07-28/develop/connect-local-servers).

## Restricted access

For another local stdio client, enter the executable as its command and the same `AEDE_MCP_CLI`/`AEDE_MCP_DATA` environment variables. The JSON launcher example in [Profiles and authority](../server/mcp.md) describes those values; the client's surrounding configuration structure may differ.

For supervised or read-only access, configure the separate HTTP-account profile with `AEDE_MCP_URL` and `AEDE_MCP_TOKEN_FILE` instead. Its three consultation tools do not expose the CLI, native playback or writes. Do not combine the profiles.
