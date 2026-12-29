# note — Read or write a personal note

note KIND NAME reads the current note when no write/remove option is supplied. There is one note per entity. --text supplies short text, --file reads a UTF-8 file, and --file - reads piped standard input. Choose one text source; --from KIND:NAME copies the source annotations, including its note.

`--file PATH` requires an ordinary file. If Aède detects that the file changed during reading, it leaves the existing note intact and asks you to retry. File and standard input text are capped at 64 MiB, and the complete personal store must still fit its own 64 MiB budget.

New text replaces the note unless --append adds it separated by a blank line. --remove clears the note and refuses conflicting write actions. Markdown, blank lines, trailing line endings and wording are preserved, including LF/CRLF from a file or pipe; terminal output shows the source text, while a graphical client can render it safely. The --from copy refuses --text, --file and --append rather than ignoring another write action.

Copying annotations between different entity kinds preserves the destination's playback settings. Track visibility can transfer between tracks, and an album correction can transfer between albums.

Export personal annotations with notes --export and back up user.json through backup. Searching --notes or query album.note:TEXT finds your prose. A personal note is distinct from the comment metadata embedded in audio.

Personal annotations are stored separately in user.json. They never retag or rename music. The kind can be artist, album, track, genre or label. Use the displayed catalog spelling and quote a multiword name; if the selection is ambiguous, refine it rather than guessing.

## Syntax and arguments

```text
aede note <kind> <name>
```

Entity kind then name; --from references another entity as KIND:NAME. Unique catalog names are resolved for every supported kind; exact personal references, including waiting entries, remain usable. An ambiguous name is refused.

Use the exact reference from `aede notes --waiting` to read, edit or remove your note while its target is absent from the catalogue. The reference must already have an annotation belonging to the current owner.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--remove` | Undo or remove the personal value named by this command; the scope is described below. |
| `--text TEXT` | Write the personal note text. Names with spaces are consumed until the next option. |
| `--file FILE_OR_-` | Read a UTF-8 note from FILE. A lone - reads standard input from a pipe. |
| `--append` | Append text supplied by --text or --file to the existing note, separated by a blank line. A text source is required; --remove is incompatible. Without --append, supplied text replaces the note. |
| `--from KIND:NAME` | Copy personal annotations (note, tags, rating and favourite) from another reference, such as album:"Kind of Blue". Refused with another source of note text. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede note album "Kind of Blue" --file kind-of-blue.md
aede note album "Kind of Blue"
aede note album "Kind of Blue" --text "A new observation" --append
aede note album "Kind of Blue" --remove
```

## Result and errors

Output describes the selected operation or catalog data. Read any per-item warnings and retained-work summary; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

## Related reading

[notes](notes.md), [search](search.md), [backup](backup.md).

Detailed existing guide: [annotating.md](../annotating.md).
