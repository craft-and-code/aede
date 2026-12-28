# Queries: Querying Your CDthèque with Precision

Options on standard command-line tools compose by `AND` and by nothing else. That ceiling is what a real query grammar lifts: there is no `--genre metal OR --genre jazz`, no "everything except this label", no "between 1990 and 1999" in simple flags — and all three come free with Aède's unified parser.

Whether you are seeking to isolate overlooked masterpieces from the 1990s, retrieve a personal note scribbled about a Japanese pressing, or extract a set of tracks for the road, the syntax remains constant, predictable, and rigorous.

```sh
aede query "genre:metal year:1990..1999 label:earache"
aede query "(artist:ozzy OR artist:dio) album.rating:>=4"
aede query "loved played:0" --m3u          # what I love and have never played
aede query "lossless:false size:>50000000" # big, and not lossless
```

## Available Fields and Graph Relations

The search engine explores the entirety of the catalog's relational structure. Fields can be prefixed to target specific structural levels (`album.`, `artist.`, `track.`) or inferred from the execution context.

Use `*:"AC:DC"` or `*:"OR"` to search across fields without interpreting a colon or a keyword as query syntax. Text matching uses the same normalization as ordinary free text.

A text term consisting only of punctuation or symbols is compared literally. `title:?` finds titles containing a question mark, while `title:=?` selects the exact title `?`. A contains term with only whitespace selects no tracks.

For text fields, an equals sign at the start of a quoted value is part of the search text. `title:"=Live"` matches titles containing the quoted text. To require equality, put the comparison before the quotes as in `title:="=Live"`.

A nonempty term quoted in full searches titles, artists and albums as text. Use `"OR"` to search for the word and `"title:Solo"` to search for that phrase.

An apostrophe inside an unquoted name is part of the name, as in `artist:O'Connor`. An exact comparison needs a value after `:=`.

A standalone empty quoted condition (`""` or `''`) means all tracks. It remains meaningful inside parentheses, `AND`, `OR` and negation: `NOT ("")` selects no tracks, and `("") AND title:Live` keeps the title condition. This is also the visual editor’s `all` node. Empty groups such as `()` and missing field values such as `title:` or `title:""` remain invalid.

| Field                    | Type         | Description                   | Examples                                   |
| :----------------------- | :----------- | :---------------------------- | :----------------------------------------- |
| `title`                  | Text         | Track title                   | `title:Interstellar`                       |
| `artist` / `albumartist` | Text         | Performer or release artist   | `artist:Coltrane`, `albumartist:Metallica` |
| `album`                  | Text         | Album title                   | `album:"Kind of Blue"`                     |
| `recording`              | Text         | Recorded performance title    | `recording:"So What"`                      |
| `work`                   | Text         | Composition title              | `work:"All Along the Watchtower"`           |
| `movement`               | Text         | Movement name or number        | `movement:Allegro`, `movement:=2`           |
| `releasegroup`           | Text         | Title shared by editions       | `releasegroup:"Kind of Blue"`              |
| `genre`                  | Text         | Musical genre                 | `genre:=Jazz`, `genre:metal`               |
| `label`                  | Text         | Record label imprint          | `label:"Blue Note"`                        |
| `year`                   | Range/Number | Release year                  | `year:1994`, `year:1985..1995`             |
| `duration`               | Duration     | Track length                  | `duration:..4:00`, `duration:3:30..5:00`   |
| `size`                   | Bytes        | Size of the selected file or image member | `size:>50000000`              |
| `codec` / `format`       | Text         | Audio codec or container      | `codec:flac`, `format:mp3`                 |
| `bitrate` / `samplerate` | Number       | Audio stream parameters       | `bitrate:>=320`, `samplerate:96000`       |
| `lossless`               | Boolean      | Lossless compression status   | `lossless:true`, `-lossless`               |
| `compilation`            | Boolean      | Multi-artist compilation flag | `compilation:true`                         |
| `played`                 | Counter      | Play count                    | `played:0`, `played:>=10`                  |
| `comment`                | Text         | File-level comment tag        | `comment:"vinyl rip"`                      |
| `lyrics`                 | Text         | Embedded or sidecar lyrics    | `lyrics:train`                             |
| `path`                   | Text         | Absolute file path            | `path:"/FLAC/Ozzy"`                        |
| `instrument`              | Text         | Credit instrument or attribute | `instrument:"electric guitar"`              |
| **Annotations**          |              |                               |                                            |
| `rating`                 | Numeric      | Personal star rating (1–5)    | `rating:>=4`, `album.rating:5`             |
| `loved`                  | Boolean      | Personal favorite status      | `loved`, `-loved`, `track.loved`           |
| `track.album_hidden` | Boolean | Current owner’s omission from implicit album selections, without inheritance | `track.album_hidden:true`, `track.album_hidden:false` |
| `tag`                    | Text         | User tag/label                | `tag:vinyl`, `album.tag:audiophile`        |
| `note`                   | Text         | User Markdown note content    | `note:remaster`, `artist.note:concert`     |

Text comparisons search the named field’s titles or names, including artist aliases. `album:13` matches any album title containing `13`, while `album:=13` requires the full title to be `13`. To compare a MusicBrainz identifier, use an explicit exact comparison such as `album.mbid:=<ID>` or `performer.mbid:=<ID>`. Existing rules that used identifiers as text can be updated to this syntax.

MusicBrainz identifier and `member` reference comparisons require the `=` operator outside quotes. For instance, write `member:="track:/Music/Album/01.flac"`.

`albumartist:` matches the edition's primary album artist. On ordinary local editions with a primary album artist, it also matches co-credited album artists. Compilations with no primary artist are searchable as `Various Artists`. `albumartist.mbid:` matches known MusicBrainz identifiers of the applicable artists. `work:` includes every local `WORK` or grouping value alongside known composition titles. `movement:` includes all stored movement names and numbers. For a track inside a disc image, these tags come from the selected member.

Exact comparisons also use full names when checking the known genres, labels and people. If the catalogue contains `Acid Jazz`, `genre:jazz` finds it and `genre:="Acid Jazz"` selects it exactly. `genre:=jazz` requires a separate genre named `Jazz`.

The known-name check also applies to names made only of symbols and to negated conditions. If the catalogue has a genre `??`, `genre:?` finds it, `genre:=??` matches it exactly, and `-genre:!` is refused if no genre contains `!`. The same check applies when freezing a collection.

`ref:="track:…"` compares the complete stable track reference literally, preserving case, punctuation and image-member coordinates. `ref:TEXT` remains a text search; ordinary title/name comparisons retain their text normalization. Use the exact reference to select one known track.

### Credits and Who Did What

A retained local credit can name a person differently on that relationship (`credited_as`). Role queries recognize that printed name as known text, just as their evaluator does, without creating a global artist alias. A known person absent from the requested role gives an empty selection; a genuinely unknown name remains an error. MusicBrainz identifier comparisons keep their separate rules.

A music catalog is a graph, not a flat table. Aède indexes distinct creative roles so you can query liner notes with surgical accuracy:

- **Role Fields:** `composer`, `lyricist`, `producer`, `engineer`, `performer`, `conductor`, `orchestra`, `choir`, `ensemble`, `soloist`, `remixer`, `featured`, `mainartist`.
- **Performance Class (`performing`):** Matches participants in the performance, including background vocals and a conductor, without matching a composer only credited for writing the work.
- `orchestra` also matches MusicBrainz `performing orchestra`; `soloist` matches a local soloist tag or a sourced performer/instrument/vocal relationship explicitly marked `solo`.
- **Global Credit (`artist:`):** Matches any credit in any role across the track or album. `artist:ozzy artist:"zakk wylde"` requires both individuals to appear anywhere on the record, while role fields isolate their specific contributions.

```sh
aede query "composer:rhoads mainartist:ozzy"   # Ozzy singing what Randy wrote
aede query "producer:\"rick rubin\" year:1990.."
aede query "guest:\"zakk wylde\""               # guest on a non-compilation release
aede query "compilationartist:\"miles davis\""  # performer on a compilation
aede query "contributor:\"rick rubin\""         # non-performing contribution
aede query "with:\"zakk wylde\""                # co-performer on the same track
aede query 'work.mbid:=MUSICBRAINZ_PARENT_WORK_ID soloist:"A Soloist"' # identified movements
aede query 'work:"Symphony No. 5" movement:Allegro'       # local WORK/movement tags
```

`instrument` searches the
attributes attached to a credit, while `guest`, `compilationartist`,
`contributor` and `with` project the corresponding participation links back to
the tracks they explain. The aliases `collaborator` and `compilation-artist`
are accepted as well.

These fields read both explicit local tags and relationships obtained with
`aede fetch --credits`. Source records attached by an exact, non-conflicting
identifier are eligible automatically; an approximate or conflicting claim is
eligible only after `aede review --accept=<ID>`. Pending and rejected claims
remain visible evidence and do not silently turn into query relationships. The
source index is built once per query, so a large library is not rescanned for
every track and every term.

Background-vocal credits participate in guest/compilation appearances and collaborations, alongside other performing roles. Full catalogue loads rebuild older inferred relations under rule 7 without rereading audio or changing credits. Run a normal `aede scan` to republish these relations into existing indexed SQL views; `--full` is unnecessary.

### Strict Semantics and Boolean Symmetry

1. **Errors over Silent Emptiness:** A query naming an entity that does not exist in the vault (e.g., a non-existent genre or unknown artist) returns an explicit **error** rather than an empty result set. An empty list says "no tracks match these constraints," while an error tells you "this term does not exist in your catalog."
2. **Boolean Symmetry:** Flags evaluate identically regardless of notation: `lossless:false` and `-lossless` produce identical execution plans.

## Lyrics, Sidecars, and Text Precision

The `lyrics:` field inspects text embedded directly inside audio containers (such as Vorbis `LYRICS`, ID3 `USLT` or `©lyr` atoms) as well as external `.lrc` sidecar files residing alongside the audio track.

```sh
aede query "lyrics:train"
```

Catalog scanning indexes embedded tags instantly at zero runtime I/O cost. Sidecar `.lrc` files are opened and parsed strictly when queried. To read full, time-synced lyrics on screen, run:

```sh
aede track "Crazy Train" --lyrics
```

## Searching What You Wrote: Annotations & Scopes

Every annotation added via `aede note`, `aede rate`, or `aede tag` is immediately searchable.

An empty or whitespace-only note is treated as absent at track, album and artist scope, including in older personal stores.

```sh
aede query "tag:vinyl"              # tracks carrying that label
aede query "album.tag:vinyl"        # tracks whose album carries it
aede query "note:remaster"          # notes containing "remaster"
aede query "artist.note:live"       # notes attached to the artist
aede query "album.rating:>=4 played:0"
```

### Scope Isolation and Diagnostic Guidance

The structural scope (`track`, `album`, `artist`) is part of the question. A bare `rating`, `tag`, or `note` queries the **track**. If you rated an _album_ rather than individual tracks, `aede query "rating"` returns no matches because track-level ratings were requested.

Rather than failing silently, Aède detects when annotations exist at adjacent structural levels and offers diagnostic guidance:

```
$ aede query "rating"
nothing matches "rating"
  1 track if you ask it of the album — that is where you wrote it
  aede query -- 'album.rating'
```

The suggested query keeps explicit album and artist conditions. It changes the scope of track annotations and retains the original grouping.

### The `loved` Inheritance Exception

Unlike ratings or notes, a favorite flag (`loved`) represents a broad qualitative signal ("this matters to me"). Requiring a curator to flag every individual track on a beloved 12-track album is redundant.

Therefore, a bare `loved` query evaluates hierarchically: it matches if the favorite flag is set on the **track**, or inherited from its **album**, or inherited from its **artist**:

```sh
aede query "loved played:0"   # unplayed tracks loved directly or via album/artist
```

To restrict the query to an exact structural level, specify the prefix explicitly: `track.loved`, `album.loved`, or `artist.loved`.

### Querying Field Existence

To search for the presence or absence of an annotation rather than matching text inside it, pass the field name alone or prefixed with a negation sign `-`:

```sh
aede query "note"        # any item holding a user note
aede query "-rating"     # items that have never been rated
aede query "tag"         # items carrying at least one custom tag
```

To perform a text search for literal words like "note" or "rating", scope them to a text field: `title:note`.

## Disambiguating Comments, Notes, and Lyrics

Aède distinguishes between three types of textual metadata based on data provenance:

1. **File Comments (`comment`):** Metadata embedded inside the audio file container by tagging software (e.g., rip source, pressing details).
2. **User Notes (`note`):** External Markdown text authored by you and stored safely in `user.json`.
3. **Lyrics (`lyrics`):** The performance text itself, stored in embedded tags or `.lrc` files.

When running `aede search`, comment, note, and lyrics searching are opt-in flags to prevent free prose from obscuring exact title or artist matches:

```sh
aede search --comments "vinyl rip"
aede search --notes "remaster"
aede search --lyrics "all aboard"
```

### Output Formatting and Provenance Tracking

- **Line-Level Matches for Lyrics:** Searching lyrics prints the exact matching line rather than dumping multi-line poem blocks into terminal result tables.
- **JSON Provenance:** Search results in JSON output explicitly identify match origin via the `found_in` key (`found_in: comment`, `found_in: note`, or `found_in: lyrics`).

## Saved Collections & Smart Playlists

A query worth typing twice can be converted into a **saved collection**:

```sh
aede collection wishlist --query "loved played:0"
aede collection wishlist                 # view current contents
aede collection wishlist --m3u           # export as an M3U playlist
aede collections                         # list all saved collections and track counts
aede collection wishlist --remove
```

### Smart Collections vs. Static Playlists

A saved collection stores the **formula**, not a static list of files. Every time a collection is queried or exported (`--m3u`, `--csv`, `--json`), Aède re-evaluates the query against the current catalog state. As new albums are scanned or tags are updated, collections refresh automatically.

Syntax validation occurs at definition time: passing an invalid query expression to `aede collection --query` is rejected immediately, preventing silent failures during future exports.

## Validation and empty selections

Numeric comparisons use finite, nonnegative numbers. `bitrate` is in kbps (`bitrate:>=320`); `samplerate` is in Hz. Durations accept seconds or `minutes:seconds`, with whole minutes and possibly fractional seconds below 60 (`1:59.5`). A range needs at least one bound and its lower bound cannot exceed its upper bound. Incomplete/repeated boolean operators and more than 128 nested brackets or negations are refused.

Numeric equality uses the same boundary as an inclusive one-point range, without treating a small positive bound as zero. A zero play count matches `played:0` and `played:0..0`, but not `played:1e-16`. Unknown properties do not satisfy numeric comparisons, including equality to zero.

A stored zero for sample rate, bit depth or channel count is unknown. It never satisfies a numeric filter on `samplerate`, `bitdepth` or `channels`.

Decimal duration boundaries are converted directly to milliseconds: `duration:1.001` selects a stored duration of 1001 ms, and inclusive comparisons/ranges retain that endpoint. Sub-millisecond bounds stay fractional rather than being rounded to whole milliseconds. The query editor preserves these boundaries when inspecting and recompiling a rule.

`size` compares the exact byte count. Decimal bounds may fall between two successive byte counts. The query editor preserves those bounds, and sorting by size or duration uses the stored integer values.

`lossless:true` requires an identified lossless codec. `lossless:false` and `-lossless` include both lossy files and files whose codec is unknown.

Use `played:0` for tracks never played; a bare word such as `played` is a text search. An empty selection succeeds with `[]` in JSON or a header-only CSV.
