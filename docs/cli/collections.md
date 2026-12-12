# collections — List saved collections

collections lists saved intelligent rules and manual collections, with the track count each definition selects now. Intelligent rules are reevaluated; manual membership is explicit and unavailable tracks remain stored. The Query column summarizes manual membership rather than printing its encoded definition. An empty list means no definitions were saved, and the command shows how to create one.

A `?` in the Tracks column marks an unreadable rule or one that refers to a genre, label or credited name the current catalogue cannot resolve. Additional expressions in saved browsing rules use the same validation as direct queries, including negated conditions. A valid rule with no matches shows `0`.

Open a definition with collection NAME, edit it by supplying --query, or remove it with --remove on that singular command. The plural collections takes no name, pagination or export format options. It never changes a definition or copies audio.

## Syntax and arguments

```text
aede collections
```

No positional arguments.

## Options for this command

This command has no command-specific options.

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede collections
aede collection Road
```

## Result and errors

Output describes the selected operation or catalog data. Read any per-item warnings and retained-work summary; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

## Related reading

[collection](collection.md).

Detailed existing guide: [querying.md](../querying.md).
