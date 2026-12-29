# playlist — Write portable playlists in album and artist folders

The local owner's unchecked tracks are omitted, as in selection exports using `--m3u`. If a requested folder contains only unchecked tracks, the batch refuses before writing instead of leaving an old playlist while claiming it was regenerated. Existing source audio and other owners' choices remain unchanged.

For retained exact duplicate annotations, the first Track annotation belonging to that owner determines the omission, matching ordinary private reads and queries. A later hidden duplicate cannot override a first visible annotation. Other owners and aliases remain separate; no notes or duplicate evidence are merged or deleted. Bulk copies use the same rule.

playlist writes one portable .m3u in each selected album folder. Paths resolve relative to the playlist’s directory, so moving the album with its playlist preserves those links. A multi-disc release gets one playlist at the common album folder, with discs in order.

On macOS and Linux, a Windows absolute entry is refused. The generated playlist uses `./` for a literal relative name that begins with `file:`, a backslash or a drive prefix such as `C:`. The prefix preserves names such as `C:track.flac` as relative entries.

On Windows, an entry such as `C:track.flac` is refused because it depends on that drive's working directory. Use a path relative to the playlist or a full path such as `C:\Music\track.flac`.

Windows catalogue lookups can also match an ordinary absolute entry to a verbatim drive or network-share path. The path components must keep their spelling and identify a unique track.

A URL scheme must start the entry. A local absolute path may contain `://` after a directory name, and Windows drive paths such as `C://Music/track.flac` retain their drive. Catalogue resolution refuses explicit verbatim Windows entries with forward slashes or `.` and `..` components.

By default #EXTINF lines carry titles and duration. --simple leaves paths only. --artists also writes a chronological discography playlist when albums share a real artist folder. A watched root or any catalogued album folder is reserved from discography publication, including albums by a different artist. --dry-run lists the available targets without writing and reports any missing folders or non-regular destinations as failures.

A folder selection refreshes a discography playlist only when it covers every edition that contributes to that playlist, including editions by other artists sharing the destination. Undated editions, including older entries with year `0`, appear after the dated editions.

This command creates/updates playlist sidecars, not audio copies. Folder permissions matter. To export a temporary selection somewhere else, use query --m3u --output or collection --m3u instead. To play the result, pass its M3U/M3U8 path to play.

## Syntax and arguments

```text
aede playlist [folder…]
```

Optional catalogued music folders. A file argument is refused, including with `--dry-run`.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--dry-run` | Preview the work without making downloads or creating outputs. It can still validate tools and inputs. |
| `--simple` | Write plain playlist paths without #EXTINF duration/title lines. |
| `--playlist-scope album\|artist\|both` | Choose album folders, shared artist folders, or both. The default remains album; `--artists` is the legacy spelling for both. Other existing sidecars are preserved. |
| `--artists` | Also create one playlist per shared artist folder when that folder can be identified safely. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede playlist "$HOME/Music/Jazz" --dry-run
aede playlist "$HOME/Music/Jazz" --artists
```

## Result and errors

A selected path containing a control character other than a literal tab is refused before any playlist is written. Selection exports with `--m3u` apply the same rule. In extended playlists, unsupported control characters in titles and artist names are replaced by spaces.

When resolving an existing M3U against the catalogue, each entry must identify a unique whole-file track. A path to an APE programme with a CUE, a data image or a SACD image cannot select a track inside it, even if the catalogue lists only one track for that file.

The summary distinguishes playlists to write, written, already up to date and failed. --dry-run lists at most the first 20 planned paths and counts the rest without writing; unchanged playlists retain their timestamps. Releases sharing a physical folder contribute to one combined playlist. A changed playlist is staged and synced before it replaces the previous file. A writeback error leaves the previous playlist intact. No selected catalog album returns an explanatory message and succeeds. Per-playlist filesystem errors are listed and counted, and any failure gives a nonzero exit status. Playlist output is UTF-8 text with a .m3u filename; the command copies no audio.

The unchanged-file check accepts only regular destination files and compares bytes with a fixed-size buffer, without reading an arbitrary existing file into memory. A destination link or special file is refused rather than accepted as current output or opened waiting for data. An unavailable album/artist folder is reported as a failure and is not recreated from retained catalog metadata; other available folders still receive their playlists. Explicit selection exports may still create their chosen output directories.

Generated filenames keep the folder name and `.m3u` extension within the portable 255-byte filename limit. Long names are shortened at a UTF-8 character boundary. Regeneration preserves the permissions of an existing playlist.

## Related reading

[play](play.md), [query](query.md), [collection](collection.md).

Detailed existing guide: [playlists.md](../playlists.md).
