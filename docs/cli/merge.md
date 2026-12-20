# merge — Record that two local artist spellings name one person

merge records your statement that one artist spelling should be filed under another. It is a personal reading rule stored in user.json, not a rewrite of tags or external metadata. The first spelling gives way to the second; quote each complete name separately.

The next scan rebuilds the graph around that rule. `--list` checks the current destination, including when a previously applied rule has changed. `--forget FIRST` takes one exact source spelling. Scan again to undo its catalogue effect. Names not yet on the shelf may be stated before a later scan, with an explicit warning to reveal possible typos. Names such as `!!!` keep their literal spelling.

If the catalogue is missing or unreadable, `--list` still shows the saved rules but marks their application state as `not checked`. Run `aede scan` to obtain a readable graph before checking their effect.

The CLI reads, lists and removes only the legacy `local` owner's statements, including the decisions passed to a scan. Other accounts' stored statements remain private and unchanged. An exact canonical artist key takes precedence; otherwise a unique normalized alias can identify the artist. An ambiguous alias is refused before saving, and aliases cannot bypass the different-MusicBrainz-identifiers refusal.

A new rule is refused if it would connect different MusicBrainz artist identifiers, including through other local rules still waiting for a scan. Correct conflicting identifiers at the source. `doctor` suggests candidate spelling pairs for explicit review. Filing rules are personal statements. `--source` is refused, and `--list` and `--forget` select separate operations.

Valid UUIDs differing only in letter case identify the same artist, including in an older catalogue that still holds separate artist rows. Legacy non-UUID identifiers retain literal comparison; stored identifiers and tags keep their original spelling.

## Syntax and arguments

```text
aede merge <first> <second>
```

Ordinary action: exactly two separately quoted artist spellings. Removal: the spelling whose filing rule should be forgotten.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--forget` | Remove stored data/decisions in this command’s scope. It does not delete audio or retag files. |
| `--list` | List the individual stored records or decisions instead of the normal summary/operation. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede merge "O. Osbourne" "Ozzy Osbourne"
aede scan
aede merge --list
aede merge --forget "O. Osbourne"
```

## Result and errors

Output describes the selected operation or catalog data. Read any per-item warnings and retained-work summary; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

## Related reading

[scan](scan.md), [doctor](doctor.md), [rules](rules.md).

Detailed existing guide: [library.md](../library.md).
