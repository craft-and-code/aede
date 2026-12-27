# missing — List credited studio albums that the local shelf does not hold

missing compares trusted MusicBrainz discographies already fetched with the local shelf. First run fetch --discography. Without that evidence, the command explains that no comparison is available rather than pretending the collection is complete.

An empty result applies to the discographies fetched so far, including when the report is filtered by artist or album name.

The release-group ID in the tags or catalog graph establishes that an album is held, including an edition filed under another primary artist. A trusted MusicBrainz group identification attached to a local album can also supply its group. An untagged local album is matched by title only if that title identifies one group in the artist's discography. Titles made entirely of punctuation keep their literal spelling. The artist needs a local album and a trusted cached discography. A cached answer under the artist's current catalog key takes priority over an older alias, including when that answer is empty.

UUID letter case does not change a MusicBrainz identity. The comparison recognizes uppercase/lowercase variants in local group IDs, verified redirects and set-aside decisions without rewriting the retained identifiers or tags. Different UUIDs still describe different groups; legacy non-UUID selectors keep their literal comparison.

Normally it lists absent studio albums and leaves singles, live records, compilations/demos and your set-aside releases out. --all lifts those editorial/personal exclusions and pagination, with a reason column. This is a metadata comparison, not an ownership/purchase or lending system; edition identification and incomplete external discographies can affect the result.

--forget TITLE sets one missing release aside without erasing what MusicBrainz said. --list shows those personal decisions. --forget --remove TITLE puts it back. A group shared by several artists is one set-aside choice, and its listing can be found through each artist named in the retained discographies. Different equally matching groups are refused so no wrong album is hidden. This comparison uses MusicBrainz discographies; --source is refused rather than silently ignored.

The saved list matches the album title and each credited artist name separately. Punctuation used to display the list of artists supplies no search match.

Use a MusicBrainz release-group UUID with `--forget`, `--list` or `--forget --remove` to select one group directly. If several groups match a title during a change, the command prints their identifiers and leaves the decisions in place. Removing a decision only needs the saved personal data, so it also works when the catalog or cached discography is unavailable.

A missing studio album already set aside still counts when checking for matching titles. Setting aside that same album by UUID again leaves its existing decision intact. A rejected MusicBrainz artist identity cannot supply a discography through a former catalogue reference that resolves to the same identity.

`--remove` requires `--forget`; `--list` and `--forget` cannot be combined. `--limit`, `--offset` and `--all` apply to the normal missing-album report and are refused when listing or changing set-aside decisions.

The CLI lists, removes and applies only the `local` owner's set-aside decisions, including the missing-album hint on artist pages. Another account's choices remain private and do not hide albums from this report. A complete operator backup still preserves every owner's personal data.

Saved decisions can be listed before the first scan. Their artist names come from available catalogue and discography evidence. Missing-album reports and decision listings do not need audio-analysis results.

## Syntax and arguments

```text
aede missing [name…]
```

Optional artist/album name terms; the set-aside action needs one unambiguous missing release.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--forget` | Set a missing studio album aside by title or release-group UUID. Use with `--remove` to clear the saved decision. |
| `--list` | List the individual stored records or decisions instead of the normal summary/operation. |
| `--limit N` | Show at most N rows; use a positive whole number. Default limits depend on the page, usually 50. |
| `--offset N` | Skip N rows before showing the result; N starts at 0. Ordering remains deterministic. |
| `--all` | Include non-studio and personally set-aside missing releases as well as all rows; print why each was normally hidden. |
| `--remove` | Undo or remove the personal value named by this command; the scope is described below. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede fetch --discography "Miles Davis"
aede missing "Miles Davis"
aede missing --forget "A missing album"
aede missing --list
aede missing --forget --remove "A missing album"
```

## Result and errors

Output describes the selected operation or catalog data. Read any per-item warnings and retained-work summary; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

## Related reading

[fetch](fetch.md), [artist](artist.md), [rules](rules.md).

Detailed existing guide: [sources.md](../sources.md).
