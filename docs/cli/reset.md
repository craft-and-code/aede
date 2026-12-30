# reset — Remove the catalog snapshot, including watched roots, while keeping separate stores

After presenting the catalog and asking for confirmation, `reset` removes the active JSON catalog or empties the active SQLite catalog while keeping SQLite selected. Audio, personal data, sources and separately stored conclusions are preserved.

For an older catalog still containing inline conclusions, reset saves those verdicts, fingerprints and imported analyses to conclusions.json after confirmation and before deleting the catalog. If that preservation fails, the catalog remains intact and reset reports an error.

If the separate conclusions file cannot be read, reset reports it and leaves it untouched. A catalogue with conclusions still embedded must be preserved until they can be handled safely.

Watched folders must be named again when rebuilding. The printed scan command includes the absolute data directory and the previous roots. Copy it before closing the terminal.

Reset always applies to the whole catalog. A folder argument is rejected even with `--yes`. To stop watching one folder, use `aede roots --remove <folder>`.

If the catalog, the selected storage format or a SQLite recovery log changes during confirmation, reset stops. Review the current catalog before trying again. Reset also refuses symbolic links and, on Unix, hard links to the catalog or SQLite sidecars.

In POSIX shells, the printed command retains spaces, quotes and dollar signs in the data directory and root names literally.

Make a backup before using reset if you need to recover the exact catalog snapshot. --yes accepts the deletion without a prompt; it does not make it reversible. If no catalog exists, reset reports that nothing needs removing.

## Syntax and arguments

```text
aede reset
```

No positional arguments.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--yes` | Skip the confirmation when this command asks for one. Inspect the intended operation first; use deliberately for unattended execution. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede backup before-reset.aede
aede reset
aede scan "$HOME/Music"
```

## Result and errors

Before confirmation, the table names tracks, albums, artists, watched folders and the catalog file being removed. After deletion, “catalog removed” is followed by a rebuild scan command containing the previous roots. Answering no reports “nothing was removed” and succeeds without deletion; a missing catalog also succeeds with an explanatory message. Failure to read a present catalog or remove its file returns an error. Rebuilding requires explicit roots and may also require reinstating exclusions; restore a backup to recover the exact previous catalog configuration.

## Related reading

[backup](backup.md), [scan](scan.md).

Detailed existing guide: [library.md](../library.md).
