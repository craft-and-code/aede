# import — Import acoustic analyses from FlacCompagnon

import reads [FlacCompagnon](https://craft-and-code.github.io/FlacCompagnon/) JSON reports, including reports saved at artist level covering several albums. It can precede the first scan: measurements attach by file path and wait until matching music is catalogued. The command does not perform a new acoustic analysis or contact the network.

--list shows attached, waiting and stale results. --pending narrows to results whose file is not yet catalogued. --forget removes the selected stored analyses; with --pending it removes only waiting results. Folder arguments narrow --list, --pending and --forget --pending; bare --forget refuses a folder argument. Ordinary import accepts report files or recursively walked report directories. --source narrows by tool name.

--limit, --offset and --all apply only to read-only --list/--pending output; importing or forgetting refuses them. --forget cannot be combined with --list. --source filters stored listings/removal and is refused when importing report files. These mode checks precede reading or publishing stores.

The newer available report date wins for overlapping file results, including waiting reports attached after a scan. Changing source audio makes old measurements stale. Deleting a report later does not remove imported data. A malformed JSON file, invalid report envelope, unsupported version or unreadable path is reported rather than treated as audio. A report requires a report object and a files array; an empty array remains valid. Legacy reports without a version retain version 0 compatibility, while a present version must be an unsigned 32-bit integer. Use analyze when you want fresh in-process measurements.

A supplied file path, byte size, modification time or whole-file MD5 must have a valid value. Uppercase and lowercase hexadecimal MD5 strings identify the same bytes. Automatic recognition during scan uses the top-level `format` field near the start of the report. Both scanning and explicit import accept an initial UTF-8 byte order mark (BOM).

Large byte counts and timestamps at or above `2^53` must use unsigned JSON integer notation. Smaller legacy integral decimals such as `42.0` remain readable.

Clipping counts follow the same unsigned integer rules. A supplied `clipping` value must be an object or null, and its `clipped` flag must be a boolean or null. Missing and null measurements remain unknown.

Each row in `report.files` must be a JSON object. Legacy objects without a path are still skipped. A non-object row rejects the report.

Repeated JSON keys are refused in the report envelope and its nested objects, including equivalent keys written with Unicode escapes.

A report is limited to 64 MiB per file, matching FlacCompagnon's reader. A moved-file match by MD5 attaches only after the current file size and modification time agree with the catalog, including timestamp precision when available. Run a scan to update the file's catalogue record if it has changed.

Import and removal publish analysis records in `conclusions.json`. An empty report or a batch containing only older or stale results leaves the stored files intact.

If Aède cannot inspect an explicitly named path, it reports that path and the system error. Recursive discovery also reports the path and error of an unreadable folder, directory entry or file type. Discovery completes before publication, so a failure preserves the existing stores even when another readable report has already been found.

A directory import skips and counts valid JSON files whose format is unrelated to FlacCompagnon. An explicitly named file must be a FlacCompagnon report. A malformed report still stops the batch before publication.

A report supplied directly and found during directory discovery is read once. An explicit argument still requires that file to be a valid report, even when discovery found it first.

Folder and source/tool names in the import summary, --list and --pending are displayed literally: embedded colour codes appear as visible escapes. Filters compare the original stored names. Display escaping does not rewrite report files or retained analyses.

## Syntax and arguments

```text
aede import <report…>
```

Ordinary mode: JSON reports or report directories walked recursively. List/pending/removal-of-pending: optional folders; bare --forget takes no folder.

## Options for this command

Deleting selected analyses requires confirmation, including with `--pending` or `--source`. Before asking, the command shows the effective data directory, filters and counts of attached/waiting analyses. A scan cannot recreate these measurements; retain the original reports or a backup. Cancellation preserves the stores. If nothing matches, no confirmation or store rewrite occurs. See [script migration](options.md#forgetting-data-and-migrating-scripts).

| Option | Meaning |
| --- | --- |
| `--forget` | Remove stored data/decisions in this command’s scope. It does not delete audio or retag files. |
| `--yes` | Confirm deletion with `--forget` without a prompt. Required for unattended deletion; refused without `--forget`. |
| `--pending` | Restrict imported analyses to results waiting for a matching scanned file. With --forget, remove only those waiting results. |
| `--list` | List the individual stored records or decisions instead of the normal summary/operation. |
| `--source NAME` | Filter by the stored source/tool name. Use the names printed by the corresponding listing. |
| `--limit N` | Show at most N rows; use a positive whole number. Default limits depend on the page, usually 50. |
| `--offset N` | Skip N rows before showing the result; N starts at 0. Ordering remains deterministic. |
| `--all` | Show every row. Refused with --limit. Some commands also use it to include normally hidden categories, explained below. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede import "/path/to/artist-report.json"
aede import --list --all
aede import --pending
aede import --forget --pending
```

## Result and errors

Output describes the selected operation or catalog data. Read any per-item warnings and retained-work summary; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

## Related reading

[analyze](analyze.md), [scan](scan.md), [track](track.md).

Detailed existing guide: [imported-analyses.md](../imported-analyses.md).
