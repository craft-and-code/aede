# review — Resolve uncertain or conflicting source identities without changing tags

review lists uncertain name matches and conflicts between sourced identities and local tags. Each proposal has a stable ID. Read the local and sourced facts before accepting: acceptance lets that exact evidence participate in navigation and queries; rejection retains it as evidence only.

By default the list contains pending proposals. --all includes resolved ones as well. --interactive walks contextual cards in the terminal. --accept ID, --reject ID and --undo ID are separate direct actions and refuse positional name filters, paging/source filters and interactive mode. --undo removes the explicit decision. Approximate or conflicting claims return to pending. A claim shown solely because it had a decision leaves the review list.

No tags are rewritten. Trust and source confidence remain separate: accepting a proposed match records your decision, not a new identifier read from the audio. Decisions persist in sources.json and travel through rules export/import. Invalid, ambiguous or unavailable IDs are refused. doctor helps locate cases needing attention.

A valid MusicBrainz UUID identifies the same claim in uppercase or lowercase. Its decision survives a case-only refresh and remains effective for review and undo. This also covers the MBID-keyed AcoustID/Fanart receipts and the UUID suffix of a constructed Cover Art Archive index URL, keeping its edition/group namespace. Import refuses duplicate decisions for equivalent identifiers; other provider selectors, arbitrary URLs and legacy non-UUID IDs retain literal equality. Retained rejections remain effective even before their matching cached answer exists.

Replacing one candidate removes only that candidate's obsolete decision. Reviews retained for other identities survive, so a previously rejected incoming candidate stays rejected. A verified MusicBrainz redirect carries its alias's decision only if the canonical identity has no explicit decision of its own. An explicitly imported decision may still replace the exact matching choice.

Cards and decision messages display imported names, facts, paths and URLs literally, without executing terminal controls. List pagination is validated even when no claim needs review.

MusicBrainz album links use the retained release-group identity. If a lookup has no group and explicitly retains its edition ID instead, the link opens that edition. The local ID on a review card comes from the same namespace as the proposed ID. A filter made entirely of punctuation matches that literal spelling.

AcoustID proposals link to the MusicBrainz recording ID retained from the lookup. An AcoustID track-page identifier is not retained by this source record and is not inferred.

Review reads the structural catalogue and retained sources independently of the audio conclusions store. Reading the list takes no writer lock. Interactive review and direct decisions keep the lock while saving choices.

During `--interactive`, use `a` to accept, `r` to reject, Enter or `s` to skip, `p` to go back, `u` to undo the displayed decision, `?` for help and `q` to quit. The summary counts saved actions, including repeated edits. End of input keeps earlier saves. Each reply is limited to 4,096 bytes including the line ending. An oversized or invalid UTF-8 reply stops the session without applying that line or processing later ones. Card fields escape line and direction controls for display. Undoing the only reason for a card to appear removes that card without skipping its successor.

## Syntax and arguments

```text
aede review [name] [--interactive] | aede review --accept=<ID> | --reject=<ID> | --undo=<ID>
```

Optional name filter for the list only; direct decisions use IDs from its output. Replace CLAIM_ID.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--source NAME` | Filter by the stored source/tool name. Use the names printed by the corresponding listing. |
| `--accept ID` | Trust the exact claim ID for navigation and queries, keeping its source evidence. |
| `--reject ID` | Keep the exact claim as evidence but prevent it from becoming a trusted navigation/query relationship. |
| `--undo ID` | Undo the exact review decision (review) or restore an excluded sourced credit (credit). |
| `--interactive` | Review one contextual claim at a time in the terminal. Do not combine with --accept, --reject or --undo. |
| `--limit N` | Show at most N rows; use a positive whole number. Default limits depend on the page, usually 50. |
| `--offset N` | Skip N rows before showing the result; N starts at 0. Ordering remains deterministic. |
| `--all` | Include resolved decisions along with pending proposals, and lift the row limit. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede review
aede review --interactive
aede review --accept CLAIM_ID
aede review --undo CLAIM_ID
aede review --all
```

Uppercase ID tokens are placeholders. Copy the real identifier from Aède’s output; do not type the placeholder or angle brackets.

## Result and errors

Output describes the selected operation or catalog data. Read any per-item warnings and retained-work summary; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

## Related reading

[sources](sources.md), [doctor](doctor.md), [rules](rules.md).

Detailed existing guide: [sources.md](../sources.md).
