# roots — List, add, remove, or exclude watched folders

Without an argument, roots lists watched roots and excluded folders. A root is a folder Aède remembers for future scans; it is not the folder holding catalog.json. Existing music remains on disk when a root is removed.

Folder sizes count every retained physical audio file once per row, including files with no track in the catalogue. Track counts and durations describe the recorded placements. Overall sizes count shared files in overlapping folders once.

Use roots --remove FOLDER to stop watching it, roots --exclude FOLDER to keep a subfolder out, and roots --exclude FOLDER --remove to undo that exclusion. Changes normally trigger a scan immediately. Add --no-scan to one of these changes to keep the current catalog results visible until a later scan. Removing the final root handles the now-empty catalog without deleting personal annotations.

If the automatic scan stops before publishing the catalogue, for example because the personal store cannot be read, the previous folder rules remain in effect. The same change can be retried after correcting the cause.

The ordinary no-option listing does not add folders. To add a watched folder, use scan FOLDER. Trying to remove a folder that is not watched or undo an exclusion that does not exist returns an error.

The listing reads watched and excluded paths independently of the conclusions file. A deferred change preserves an existing conclusions document byte for byte. When conclusions still live inside a legacy catalogue, the change moves that evidence into its independent file before publishing the new rules.

Root removal and exclusion changes still identify a temporarily unavailable folder through a surviving symbolic link. They do not recreate the missing target. A link loop, an unknown parent after a missing component or a file used as a directory is refused before saving changes. An exact saved path takes priority when removing a root or exclusion. If that path has become a link to a separately saved folder, only the named rule is removed.

During a scan, an excluded entry stays excluded if it has been replaced by a symbolic link. This also applies with `--follow-symlinks` when a parent directory is reached through an alias.

A folder excluded before it exists may appear with different capitalization. On a volume that resolves both names to the same directory, the exclusion applies to the spelling found on disk. A case-sensitive volume keeps separate directories distinct.

Removing a nested exclusion leaves any enclosing exclusion in effect. The command identifies the enclosing rule when it still covers the path.

## Syntax and arguments

```text
aede roots [--no-scan] [--remove FOLDER | --exclude FOLDER [--remove]]
```

Use no argument to list the folders. With --remove alone, pass exactly one path and quote it if it contains spaces. --exclude takes its own folder value. --no-scan requires one of these changes.

Listing and exclusion changes refuse extra positional arguments. An empty path is refused before a change can be applied.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--remove` | Undo or remove the personal value named by this command; the scope is described below. |
| `--exclude FOLDER_OR_ID` | Exclude the specified folder (roots) or sourced credit ID (credit), without editing audio. |
| `--no-scan` | Update watched/excluded folders without rescanning immediately. Run scan later to apply the change to the catalog. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede roots
aede roots --exclude "$HOME/Music/Temporary"
aede roots --exclude "$HOME/Music/Temporary" --remove
aede roots --remove "/Volumes/Archive musicale" --no-scan
```

## Result and errors

Output describes the selected operation or catalog data. Read any per-item warnings and retained-work summary; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

## Related reading

[scan](scan.md).

Detailed existing guide: [library.md](../library.md).
