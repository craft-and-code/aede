# doctor — Find missing metadata, duplicates, and other catalog issues

doctor reports catalog problems without repairing anything automatically: missing tags, duplicates, incomplete releases, unresolved source identities, incomplete credits, stale or orphaned information and source disagreements. Severity groups are error, warning and info.

An error points at a file that may not play as recorded: damage, an audio MD5 mismatch or an unreadable duration. A missing title, artist or album is a warning. For chapters of an SACD or Blu-ray disc and for video files it is only info, because those sources rarely carry such tags. Mixed formats and tracks repeated on several releases are info too.

Read the reason and the adjacent command suggested by the report. A duplicate or artist-merge suggestion is a diagnostic, not authorization to delete files or merge people. Missing credits can mean unidentified recordings or lookups still waiting; use `aede credits` to distinguish them before refetching. Accepting an external recording proposal does not supply the valid local recording identifier required by `fetch --credits`.

Use --severity to focus on one class and --all to inspect the complete report. --json preserves diagnostic structure. doctor operates on the catalog snapshot and held evidence; it does not contact metadata providers or check every audio byte.

The terminal report counts files without a stored integrity verdict and files without a supported checksum on separate lines. `aede check` can establish a verdict for files in the first group when their format provides a supported checksum.

A suggested artist match based on initials requires the same final word in both names and a single spelling that abbreviates the other's given names, as in `O. Osbourne` and `Ozzy Osbourne`. A match based on a dropped first name is not suggested when a credit bills several people, as in `Bob & Alice Smith`.
The suggested Bash or Zsh command quotes both names literally, including quotation marks and names beginning with a hyphen.

Release comparisons use the type tags of the edition's tracks, including selected members of disc images. A type disagreement identifies the file that supplied the tag. A source label can match any complete label name on the edition. Dates are compared at their shared precision, so `195908` and `1959-08` both agree with `1959-08-17`. A date disagreement identifies a file whose tags supply the edition's date when that evidence is available.

Source comparisons use the literal spelling when a value consists entirely of punctuation or symbols. Missing values provide no evidence for a comparison.

When two trusted providers describe the same artist, an unambiguous MusicBrainz alias is matched to the local artist. Start and end dates are compared at their shared precision. Each name in a track's credits is compared whole, so `AC/DC` and `AC` are distinct credits.

When an imported report finds a FLAC MD5 mismatch, doctor reports it as an error. It also reports any successful FLAC frame checksum check. The mismatch alone leaves the cause undetermined.

When several reports from the same tool remain attached to one file, `doctor` uses the latest report that applies to the current file. Different tools retain their own diagnoses.

Waiting personal relationship annotations are reported only for the CLI's local owner. Another account's annotations do not contribute diagnostic details or counts; reading this report never changes either owner's saved data.

Tag-based duplicate suggestions require a known artist, title and positive readable duration. Every duration in a suggested group is within three seconds of the shortest; different versions cannot be joined merely through intermediate durations. These remain suggestions for review. Missing track/disc reports show the first twelve positions and an ellipsis for longer lists, even when a malformed total tag announces billions of positions.

Duplicate suggestions compare the complete set of credited artists. `ARTISTS` takes precedence over `ARTIST`, and a different order of the same credits does not split a group. Tracks repeated on the same set of releases are reported as one finding that names those releases and counts the tracks.

The missing-artist check uses the same tag parsing as catalogue credits. Tags containing only separators supply no artist, and an unusable `ARTISTS` value can fall back to `ARTIST`.

Within the same tagged title and artist set, different valid MusicBrainz recording UUIDs produce separate duplicate candidates. If those UUIDs conflict, tracks without a valid UUID are considered together separately. The space estimate for a track duplicate group keeps the largest whole-file copy and counts the other distinct whole files. Selections inside shared images contribute no bytes.

Album duplicate and alternate-edition suggestions require the same compilation status. A conflict between valid MusicBrainz release-group UUIDs or between the recording UUIDs of corresponding tracks prevents an album link even when titles and durations match.

The recoverable space shown for duplicate albums uses the smaller estimate for the two editions. Each whole file counts once and only when all of its catalogue placements belong to that edition.

When two corresponding tracks have no shared recording UUID, their main performer credits must be compatible. Two known lists with no artist in common prevent the album link. A missing credit list leaves the other matching criteria in use.

A track duplicate remains visible when any pair of occurrences lacks a direct album duplicate or alternate-edition link. A retained album link to itself supplies no duplicate or alternate-edition evidence.

A track explicitly numbered 0 differs from an unnumbered track when comparing album track lists. Encoding comparison ignores case and surrounding whitespace in codec names. A zero sample rate, bit depth, channel count or bitrate is treated as unknown. Actual encoding differences can still distinguish alternate editions.

Matching Chromaprint fingerprints are evidence of acoustic similarity. The comparison uses nonblank fingerprints with a positive recorded duration. Confirm file or decoded PCM equality before removing a copy. The JSON `type` for this finding retains its historical value, `the same audio`.

For SACD images, missing-title and duplicate diagnostics use the selected track’s title from the cached track table. A track with no title is reported even when the disc has a title.

For APE tracks indexed from a CUE sheet, `doctor` reports missing track titles. Only titles supplied by the sheet contribute to title-based track duplicate suggestions.

Diagnostics for individual tracks inside a shared file name the ISO member, the CUE sheet and track, or the SACD track and area. The associated file remains the path to the physical source.

The missing-album diagnostic applies to tracks outside a catalogue edition. An untitled SACD that was catalogued under its filename belongs to an edition. The missing-track-number diagnostic applies to tracks in an edition, where their numbers help establish playback order.

The unreadable-duration diagnostic requires an unknown duration. A known duration stored as 0 ms may represent audio shorter than one millisecond.

Missing or zero disc positions participate in disc one when checking track gaps and missing discs, including matches across sibling folders. Mixing absent, zero and explicit disc-one tags cannot invent a separate disc or split one track sequence. Positive disc positions and declared totals retain their usual checks; raw tags are not rewritten.

A track without a known number can fill a gap on its disc, and any track can supply the declared total. If tracks are still missing, `doctor` reports the minimum count it can establish. A missing-track warning lists the physical sources on the affected disc.

When a file contains repeated track or disc totals, `doctor` uses the largest readable total, including the total in a number written as `1/12`. A declared disc total below a known disc position is omitted from the warning. Gaps between known discs are still reported.

A value such as `/12` can supply a total without a position. A malformed position such as `unknown/12` supplies no total. A total must be a whole integer, so `12.5` and `2024-01-01` are ignored.

Missing-disc diagnosis can combine folders with the same valid MusicBrainz edition UUID even when their titles, artist credits or years differ. UUIDs are compared case-insensitively. Where an identifier is missing or malformed, the fallback requires the same title and a known matching album artist. If both editions have a known year, their years must also agree. Different valid release-group UUIDs disqualify that fallback and prevent inferred duplicate or alternate edition links, including when those UUIDs are only retained in the catalogue's release groups. Symbol-only titles are compared literally. The diagnostic reads the catalogue without modifying the editions or source audio.

For image members, album completeness uses each member's declared track/disc totals and embedded-art presence. A container's numbering or artwork cannot leak into another internal album. CUE selections retain their shared APE source's declared totals. These checks describe retained metadata; artwork extraction and delivery have their own supported profiles.

Cover presence requires embedded artwork or a nonblank stored cover path without NUL characters.

Mixed-quality warnings compare identified codec names without regard to case or surrounding whitespace and compare positive sample rates independently. They use the selected programmes, including audio members inside an image. An ISO container can hold members with different formats. Reports of incomplete albums, mixed quality and duplicate tracks list each source file once per issue, even when several tracks refer to it. This is recomputed from retained catalogue metadata each time `doctor` runs.

The incomplete source credits diagnostic counts each recording once and lists every distinct physical file with a retained trusted answer whose relationship lookup is incomplete. A trusted completed lookup for the same recording clears that finding.

## Syntax and arguments

```text
aede doctor
```

No positional arguments.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--limit N` | Show at most N diagnostic details; use a positive whole number. Default: 25, for human and JSON output. Human summaries still count every filtered issue. |
| `--offset N` | Skip N rows before showing the result; N starts at 0. Ordering remains deterministic. |
| `--all` | Show every row. Refused with --limit. Some commands also use it to include normally hidden categories, explained below. |
| `--json / -j` | Write the severity-filtered, paged diagnostic array. Use `--all` for the complete result; a page beyond the end is `[]`. |
| `--severity error\|warning\|info` | Keep only error, warning or info diagnostics. This filters the report; it does not fix anything. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede doctor
aede doctor --severity warning --all
aede doctor --json
```

## Result and errors

Human output counts all severity-filtered issues, groups them by kind, then shows the requested page of details. Control characters in metadata and paths are displayed literally; JSON retains their original values. Pagination and severity are validated before the catalogue is read. Read the diagnostic reasons; a completed process is not an independent integrity or audio-quality guarantee. Invalid command syntax/options normally exit with code 2; handler failures normally exit with code 1. Local interruption differs from a delegated server task, as explained in [cancel](cancel.md).

## Related reading

[credits](credits.md), [review](review.md), [check](check.md), [merge](merge.md).

Detailed existing guide: [library.md](../library.md).
