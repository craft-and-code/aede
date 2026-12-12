# Commands, playback and troubleshooting

[Overview and profiles](../server/mcp.md) · [Installation](install.md)

## Ask for an operation, then inspect its result

The assistant resolves the requested entity before acting. An ordinal such as “the third album” requires a stated ordering, normally release date; Aède does not silently interpret it as a title. Several matching editions require an exact identity before changing a favourite or starting one edition.

| Request | Existing CLI operation through `aede_command` |
| --- | --- |
| Library statistics | `{"arguments":["stats","--json"]}` |
| Local artist discography | `{"arguments":["artist","Example Artist","--all","--no-color"]}` |
| Complete local album inventory | `{"arguments":["albums","--all","--json"]}` |
| Favourite one identified album | `{"arguments":["love","album","Example Album"]}` |
| Read favourites back | `{"arguments":["favourites","--all","--json"]}` |
| Remove that favourite explicitly | `{"arguments":["love","album","Example Album","--remove"]}` |

These examples are operations, not instructions to run every row. Personal CLI annotations belong to the legacy `local` owner, regardless of a different account currently open in Phémios. They do not impersonate an HTTP account.

Ordinary lists are paged. Use `--all` when a complete answer is needed and the command supports it. `artist --json` exports the selected tracks; the human artist card separates discography, guest appearances and sourced credits. A local collection is not a complete worldwide discography. Missing-album reports read previously retained source evidence, whose classification can contain errors. No provider is contacted by an ordinary read.

## Follow a job

After `aede_command` returns a number, poll `aede_job` with `{"job":1}`, replacing `1` with the actual identifier. A successful tool call can report a failed command: check `success`, `exit_code`, `stderr.text`, stream completion and input errors. A running native player is expected to remain running while it plays.

Use `aede_stop` only with a job created by this connection. Stopping a job does not undo saved annotations or files. Restarting the MCP connection retires its local processes and loses its old job handles. Independently delegated server tasks have their own lifecycle, described in [the profile reference](../server/mcp.md).

## Playback belongs to a player

`{"arguments":["play","Example Album"]}` starts the **standalone Aède CLI player** on the computer's audio output. Sharing Phémios's catalogue directory does not make that process Phémios's player. Its footer, waveform, queue, pause and next buttons do not control this separate process. Starting another player can mix both outputs. The CLI records its own confirmed listening evidence for its local owner; a forced process termination can prevent its final evidence from being saved.

To control Phémios, a playback request must enter Phémios's existing player and authenticated account, rather than start an independent CLI output. The mere presence of the MCP crate or the use of the managed catalogue does not establish that relay. Do not report Phémios playback, UI state or account history as verified from CLI output alone.

### Inside Phémios

After [configuring the relay](install.md#control-phémios), use `phemios_control`:

```json
{"action":"play","query":"Example Album"}
```

```json
{"action":"pause"}
```

```json
{"action":"resume"}
```

```json
{"action":"next"}
```

```json
{"action":"status"}
```

The response identifies player `phemios`, the selected account and observed state. Album lookup uses Aède under that account and refuses ambiguity. Phémios's buttons and MCP use the same player; no additional audio output is created. History follows actual listening evidence, not merely command submission. `stop` stops this player; `aede_stop` remains a CLI-job operation and does not control this playback. Disconnecting MCP does not close Phémios's player. A command can be accepted while the actor is still transitioning; read `status` to confirm Pause or the change from `connecting` to `playing`.

### Find exact references in one search

Use `phemios_application` with `{"command":{"type":"search","kind":"albums","query":"Example","offset":0,"limit":20}}`. Kinds are `artists`, `albums`, `tracks`, `collections`, `works`, `recordings` and `release_groups`, subject to the engine's capabilities. The result returns the selected source/account, exact unqualified references, titles, details, `total` and `next_offset`. Reuse a returned reference for playback or annotation while that account/source remains selected; never derive an identity from an album title or filesystem path.

This is one MCP search call followed by the requested action, avoiding repeated CLI help, catalogue inspection and manual reference construction. Pages contain at most 50 items and may be shorter to respect the acknowledgement byte limit. Follow `next_offset` rather than assuming that every page has the requested length. These reads do not start playback or fetch external metadata.

Radio status uses the radio's own clock, volume and error, with no finite duration; podcast/video clocks are returned in milliseconds. A Pause command also interrupts a connecting radio or podcast. MTV has its dedicated application commands; generic transport refuses it instead of operating on a retained album.

A collection search also returns a `collection:…` reference and a Phémios `route`. Play that reference with `phemios_control`, append it through `queue`, or use `annotation` with `loved` to update the collection’s favourite state.

### Prepare a file-tag review

With an administrator signed in to Phémios, use `phemios_application` with `file_tags` to add exact catalogue references, stage values, inspect original embedded pictures and request `review`. Every batch requires confirmation in Phémios. Secondary administrators enter the primary administrator’s password in that dialog for each batch. The primary administrator confirms without a password. The complete [Phémios commands](https://craft-and-code.github.io/phemios/mcp/en/commands.html) also document moods and the original artwork viewers.

## Troubleshooting

| Symptom | Check |
| --- | --- |
| No Aède tools | Executable path, startup error and the selected profile; restart MCP in the assistant client. |
| Zero or unexpected albums | `AEDE_MCP_DATA` must point to the intended catalogue data directory, with its selected JSON/SQLite backend. |
| Old commands after a rebuild | The configured binaries may be a different copy; rebuild/update them and reconnect the assistant client. Some clients retain the discovered tool schemas until a fresh connection, even after a server restart. |
| `success: false` | Read the command's stderr and its own help. Not every command accepts JSON or every shared option. |
| Missing rows | Check pagination, truncation, source coverage and account visibility before claiming absence. |
| An ambiguous album | Use the exact reference offered by Aède; do not choose an edition from its title alone. |
| Read-only account refused | Check the current HTTP session, role, parental policy and private token-file permissions. |
| Sound without Phémios controls | A standalone CLI player was launched; stop that owned job rather than start a second output. |

## Verification scope

The companion tests cover exact arguments, finite stdin, bounded/truncated output, invalid configuration, concurrent-job limits and owned termination. The stdio smoke check additionally compares the real CLI's reads/errors, scans and backs up a temporary catalogue, verifies HTTP-session refusal and checks Stop/disconnect cleanup. Native speaker output, another OS and an installed Phémios player require their own acceptance checks.
