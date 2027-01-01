# MCP companion

`crates/aede-mcp` is part of the Aède workspace, inherits its version and builds the `aede-mcp` executable. It serves MCP over **stdio**, with two deliberately separate authority profiles. The former private companion is retained as the compatible account-read profile; no second repository or private release download is needed. All three original tools and their stdio regression scenarios are maintained here; the former sibling project is a historical copy. “Account-scoped” describes runtime authority, not a second private source component. Session files and application descriptors remain private local data, independently of source-repository visibility.

This section includes [Codex installation](../mcp/install.md) and [commands, playback and troubleshooting](../mcp/usage.md).

The [shared runtime](../../crates/aede-mcp-runtime/README.md) manages stdio transport, bounded CLI jobs and process cleanup for Aède and Zénodote. Aède defines the tool schemas, Phémios relay and account profile. The launcher rejects a data path pointing to a regular file and, on Unix, a CLI without executable permission bits.

## Full local CLI profile

This profile makes every command, alias and option of the configured Aède CLI available through the real executable, rather than maintaining a second command implementation. It supports catalogue queries and scans, metadata acquisition, analysis, playback, exports, copying, backups, accounts and server commands. Command-specific availability, feature flags, validation, file protections and confirmations remain those of that executable. Inspect its `help` before using it.

Configure a fixed catalogue directory and an Aède executable. The executable defaults to `aede` (`aede.exe` on Windows) beside `aede-mcp`; both should come from the same workspace build or release archive.

```json
{
  "command": "/path/to/aede-mcp",
  "env": {
    "AEDE_MCP_DATA": "/path/to/catalogue-data",
    "AEDE_MCP_CLI": "/path/to/aede"
  }
}
```

Paths must be absolute and the executable must already exist. The launcher rejects itself as the CLI. Use a UTF-8 catalogue path and launch outside a delegated CLI worker. If `AEDE_DELEGATED_CHILD` is set, the worker can force a different directory and emulate a terminal, so the local profile refuses to start. The data directory may be created by an explicit CLI operation such as `scan`. It is supplied through `AEDE_HOME`; a tool cannot override it with `--data`. Relative file arguments use the companion's launch working directory; prefer absolute paths. The configured local profile runs as the operating-system user, with the same authority as that user running Aède in a terminal. It is **not** a supervised HTTP account session. Choose the account-read profile below when that boundary is required. Never configure both profiles together; ambiguous configuration is refused.

### Tools and progress

| Tool | Input | Result |
| --- | --- | --- |
| `aede_command` | `arguments`: exact string array without the executable; optional finite text `input` | Starts an owned CLI job and returns its identifier and initial status. |
| `aede_job` | `job`: identifier returned above | Running/finished status, success, exit code, stdout/stderr tails and input/pipe errors. |
| `aede_stop` | `job`: owned identifier | Stops that job and its process group; already completed changes are retained. |

Start with `{"arguments":["help"]}`, then `{"arguments":["help","scan"]}` or any other command's help. For example `{"arguments":["scan","/music","--json"]}` uses the exact CLI scanner; `{"arguments":["query","genre:Jazz","--json"]}` uses the same query grammar and results. Each array element is one argument: no shell, shell expansion or extra quoting is applied. Command errors remain explicit CLI exit codes and stderr, not successful fabricated data.

Poll the returned job until `running` is false, both output streams have `complete: true` and `input_complete` is true. A completed job can have `success: false`; reading its status still succeeds as a tool operation. A long scan, analysis, native playback or `serve` is not killed by a short tool-call timeout. Four jobs may run concurrently; sixteen job records are retained, evicting the oldest finished record only after a new job starts. A stopped process group reports `success: false` even when its leader exited normally before cancellation. Each stream continuously drains into a 256 KiB tail and reports its total byte count, truncation and lossy UTF-8 decoding. Use the CLI's existing file-output options for complete large or binary exports.

Arguments are bounded to 1,024 entries and 128 KiB total; finite stdin is at most 1 MiB and closes after delivery. There is no terminal emulator or graphical TUI in MCP: use the CLI's supported noninteractive controls/options or explicit finite stdin. The companion never supplies confirmation flags automatically. Clients should ask for authorization before consequential CLI actions; tool annotations conservatively declare the command as potentially destructive and network-capable. Only owned job identifiers are accepted for Stop, never arbitrary PIDs. Closing MCP stdin or breaking its response pipe stops its still-running jobs; termination does not undo already committed work. Both profiles retire a connection whose responses can no longer be delivered. When a client closes its input but stops reading an open output pipe, pending writes are cancelled after the SDK response drain. A CLI command may delegate work to an independently running Aède server: stopping its local client does not stop that server or its delegated task. Use the CLI’s existing `cancel` command for that task, as with terminal delegation.

## Phémios application and integrated player

With a Phémios build advertising `local_player_control_v1`, add `AEDE_MCP_PHEMIOS` to the CLI profile. It names the private `phemios-player.json` descriptor in the managed engine's data directory. Phémios publishes it while its selected local or server account is admitted and retires it when that registration or account is replaced or closed.

The fourth tool, `phemios_control`, accepts `status`, `play`, `pause`, `resume`, `next`, `previous` and `stop`. For play, provide either an exact unqualified Aède album, artist, track or collection identity in `reference`, or a literal album lookup in `query`. A lookup must have exactly one visible result. Other actions accept neither field. Playback uses Phémios's existing player and selected local or server account: queue, waveform, controls and confirmed listening evidence follow the ordinary path.

A Phémios build advertising `local_application_control_v1` additionally exposes `phemios_application`. Its finite typed commands cover navigation, catalogue filters, non-secret preferences, queue occurrences, volume/seek, radio, podcasts, MTV, account annotations, television sharing, moods, original artwork viewers and the file-tag editor. These commands use the App's selected local or server account and its existing controllers. CLI jobs retain their configured local catalogue/operator authority. The command model is shared with the native host without stdio/network features; the frontend union is generated from its schema.

A signed-in administrator can use `file_tags` to inspect files, manage tag drafts, read embedded pictures and prepare a review. Each reviewed batch is confirmed inside Phémios. A secondary administrator must enter the primary administrator’s password for each batch, and Aède verifies it at write time. The primary administrator confirms without a password. No MCP write or password parameter is available. See the [file-tag review in Phémios](../mcp/usage.md#prepare-a-file-tag-review).

The application relay forwards no HTTP account token and exposes no shell, arbitrary IPC, HTTP route or credential entry. Its private descriptor identifies the owning managed installation, TCP stays on loopback and every request captures one main-window registration and native source/session. Replacing the descriptor invalidates older listeners; reads and cleanup remain bounded regular-file operations. Requests are at most 16 KiB, responses at most 32 KiB, with four connections and a twenty-second UI acknowledgement deadline. Inspect status before retrying a timeout.

See [Phémios setup](../mcp/install.md#control-phémios) and the [player examples](../mcp/usage.md#inside-phémios). Chromecast recognition and playback replacement remain explicit. AirPlay discovers receivers in Phémios and requires selection/pairing in the App before Start; MCP never opens the macOS picker or enters pairing codes. Hardware acceptance is separate from source/protocol tests.

In this mode, `aede_command` requires the CLI command name first and refuses standalone CLI playback; help and output-device listing remain available. An old App, locked session or missing relay is an error, never a fallback to a second player. Without `AEDE_MCP_PHEMIOS`, standalone CLI playback retains its existing behavior. The separate HTTP-read profile cannot enable this relay.

## Account-scoped read profile

The compatible HTTP profile exposes four read tools:

- `search_catalogue`: literal artist, album or track search visible to the account.
- `credit_coverage`: retained edition/recording credit coverage.
- `compare_editions`: exact local-edition track alignment.
- `artist_discovery` takes the exact artist `reference` from `search_catalogue` and returns [linked and similar artists](presentation.md#artist-discovery), album references and reasons.

The local operator can use `aede_command` with `["artist","A band","--discover","--json"]` and poll `aede_job`.

Start the [local HTTP server](start.md), obtain a dedicated [account session](accounts.md) and put only its token in a private file (Unix mode `0600`). An auditor suffices. Configure:

```json
{
  "command": "/path/to/aede-mcp",
  "env": {
    "AEDE_MCP_URL": "http://127.0.0.1:8787",
    "AEDE_MCP_TOKEN_FILE": "/private/path/aede-mcp.token"
  }
}
```

[aede-mcp-http](../../crates/aede-mcp-http/README.md) accepts a numeric HTTP loopback origin without credentials, paths, query parameters, redirects or proxies. Use a full numeric address and a dedicated regular token file. On Unix it must have a single link, be owned by the current user and deny access to group and others. Symbolic links and special files are refused. Each call requires HTTP 200 with an active account from the session endpoint before requesting catalogue data with the same bearer. Empty or partial HTTP responses fail the read. Replace expired or revoked sessions explicitly. All four tools advertise read-only, non-destructive, closed-world MCP annotations. Aède applies account and parental restrictions. This profile never exposes the CLI execution tools, playback, writes or account administration. The MCP client may send returned catalogue data to its configured model according to its own data settings.

## Build, verification and packaging

`cargo build -p aede-mcp -p aede-cli --locked` builds both binaries. `cargo test -p aede-mcp-http -p aede-mcp-runtime -p aede-mcp --locked` checks profile configuration, process ownership, bounded pipes, cancellation and malformed inputs. The authoritative verification scripts also run `python3 crates/aede-mcp/tests/stdio_smoke.py target/debug/aede-mcp target/debug/aede` against a fictional HTTP account and a temporary real CLI catalogue. It preserves the previous read-tool protocol checks and exercises CLI query/error parity, scan/backup writes, Stop and disconnect cleanup without a real library or provider.

Release jobs build both workspace executables for each CLI target and include `aede-mcp` beside `aede`, plus notices generated from the locked MCP dependency graph. The retained MCP SDK and HTTP client come from the existing companion; domain logic remains in Aède. No private repository variables or GitHub token are required. Native platform execution and published artifacts must be checked in their own release environments; macOS source verification does not qualify Windows/Linux execution or physical playback.
