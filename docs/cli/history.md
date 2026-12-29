# history — Show listening history, newest first

history shows recorded listens newest first, alongside summary/count information. play records local playback automatically; played adds a listen made elsewhere. Pagination controls the displayed history, not the stored records.

Native and manually recorded track listens appear alongside client scrobbles in timestamp order. A scrobble is shown as a client declaration, with no played duration or completion status.

The most-played summary uses retained counters even when the corresponding individual listens are no longer in the history log.

--remove asks to clear the whole personal listening history, not merely the page shown. --yes skips that confirmation. This differs from played TITLE --remove, which takes back the latest listen for one track. History clearing does not delete music or notes.

`--limit`, `--offset` and `--all` apply only when listing history. A command that combines any of them with `--remove` is refused before confirmation or deletion.

Clearing includes retained radio, podcast and video visits, including imported visits, and client scrobbles for the current owner. Confirmation and the final report count the same events. External cumulative totals and records that prevent duplicate retries retain their separate lifetime.

Personal-store reads and complete personal imports refuse supplied non-null listening dates, durations and counts of the wrong type or outside their unsigned integer width, and completion flags that are not booleans. Malformed evidence cannot silently become an epoch date, a zero duration/count or an incomplete visit during a later save. Missing/null legacy zero/false defaults and completed-count recovery remain compatible.

Each native listen or play counter requires a readable, nonempty track reference. A track missing from the current catalogue remains a valid waiting reference.

The personal store and its imports accept one play counter per owner and track. Repeated counters are refused before the store changes.

There is no CSV/JSON/--output history export in the current CLI. Use backup if the history matters to you. It is private personal data, stored with annotations in user.json; the rules bundle deliberately excludes it.

## Syntax and arguments

```text
aede history
```

No positional arguments.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--limit N` | Show at most N rows; use a positive whole number. Default limits depend on the page, usually 50. |
| `--offset N` | Skip N rows before showing the result; N starts at 0. Ordering remains deterministic. |
| `--all` | Show every row. Refused with --limit. Some commands also use it to include normally hidden categories, explained below. |
| `--yes` | Skip the confirmation when this command asks for one. Inspect the intended operation first; use deliberately for unattended execution. |
| `--remove` | Clear the whole listening history after confirmation; not only this result page. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede history --limit 20
aede history --offset 20 --limit 20
aede history --remove
```

## Result and errors

Output describes the selected operation or catalog data. Read any per-item warnings and retained-work summary; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

## Related reading

[played](played.md), [play](play.md), [backup](backup.md).

Detailed existing guide: [annotating.md](../annotating.md).
