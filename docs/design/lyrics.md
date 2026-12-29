# Lyrics

Lyrics have three separate paths: reading local words, explicitly fetching
missing words and following them during playback. They share the same parser,
but neither reading nor playback starts a network request.

**Reading them was M0 work, and it is done.** Lyrics sit in the files already:
`USLT` in ID3, `LYRICS`/`UNSYNCEDLYRICS` in Vorbis comments, `©lyr` in MP4 — all
three already folded into one `lyrics` field by `tags::canonical_key` — and a
`.lrc` file beside the audio is a text file anyone can read. No network, no
dependency, no milestone.

```sh
aede track "Crazy Train" --lyrics
aede query "lyrics:aboard"           # that song that goes something about a train
aede search "all aboard" --lyrics    # …and where the line actually is
```

`search --lyrics` sits beside `--comments` and `--notes` and follows their rule:
off by default, because a common word in a song would bury the album that
actually bears the name, and in a section of its own, because a hit found in a
song was found by another route than a hit on a name. It shows the **line** that
matched rather than the song — a table cell holding four hundred lines is one
nobody can read.

Both sources go through one parser, because a tag can perfectly well hold LRC:
plenty of taggers write the synced text straight into `LYRICS`, and a reader
that only understood plain text would show a page of `[00:12.34]` to somebody
who asked for the words. Timestamps are kept as read — `mm:ss`, `mm:ss.cc` and
`mm:ss.mmm` are all written in the wild — so playback can follow them without
recovering times from displayed text. A chorus timed twice (`[00:12][01:44]
the chorus`) is two lines, because the file means both and a player that kept
only the first would fall silent at its second turn. The `[ar:]`, `[ti:]` and
`[by:]` headers are dropped, since they repeat what the tags already say and a
`.lrc` is not where an artist's name is settled; `[offset:]` is applied, since
it exists precisely to shift a timing made against another encoding. That offset
applies to the entire track, including lines before the header when it appears
in the middle or at the end of the file, as described in the
[Lyrics Jukebox LRC guide](https://lyricsjukebox.net/know-how.html). Reading,
version comparison and duration admission use the same shifted timeline. If
several offset headers appear, the last valid value applies. An explicit zero
resets the offset, and an invalid value leaves the preceding valid value in place.

The static lyrics reader reads at most 256 KiB from a sidecar. Repeated timestamps share a text budget across the whole song: 1 MiB for sidecars, and the greater of 1 MiB or four times the input's UTF-8 byte length for tag lyrics. If expanding a line would exceed the remaining budget, that line is kept once as literal, unsynchronized text, including every original timestamp and word. Space is reserved for later lines so an oversized chorus cannot hide the rest of the song. Ordinary twice-timed choruses still produce both timed lines. Malformed timestamps remain readable as literal text. This includes signed minutes or seconds, seconds outside 0–59, invalid fractions and values that cannot fit in milliseconds. A signed `[offset:]` still shifts valid cues. Playback and the native lyrics API use a complete, bounded read and refuse excessive expansion instead of degrading its timing.

The shared parser recognizes LF, CRLF and bare CR as line endings, including when a source mixes them. Verse breaks, timestamped clearing lines and offsets after the words retain their meaning in tags and sidecars.

Only recognized metadata headers are removed. A line such as `[Narrator: A spoken line]` remains part of the lyrics, including the brackets.

The static reader checks for an ordinary file before opening it and checks the opened descriptor again. A catalogued sidecar replaced by a FIFO is refused instead of waiting for a writer; symbolic links to ordinary files remain readable. These checks do not guarantee protection against a concurrent replacement between the metadata check and opening the path.

Complete reads also compare the metadata snapshots of the audio file and the sidecar before returning. On Unix this includes the inode status-change time, so restoring the modification time during an edit does not hide that edit from the read.

**Where they live follows the rule the rest of the catalog follows.** Tag lyrics
are already in it, because raw tags are kept per file. A sidecar is not in the
file, so storing its text as though it were a tag would make the catalog lie
about what the file says: the catalog keeps the sidecar's **path**, and the text
is read when somebody asks. It is one small file, sitting next to the music, and
reading it is always current where a copy would go stale.

The `.lrc` is read from the **walk**, not carried over from the previous scan.
A lyrics file dropped beside a track nobody touched has to attach on the next
scan, and the track's own bytes have not changed to announce it — the same
reasoning that makes cover art a property of the folder rather than of the file.
A direct local read can also find a sidecar with an uppercase or mixed-case
extension. With several spellings for the audio basename, the lowercase `.lrc`
comes first, followed by the same path ordering as a scan.
A remembered regular sidecar keeps priority. When it disappears or its entry
ceases to be a regular file, complete whole-file reads, timing summaries and
catalogue hints can use a regular alternate spelling without rescanning.

They are shown behind `--lyrics` rather than on the track page by default: a
song is longer than everything else that page says put together, and the page is
read to learn what a file _is_.

One consequence is still ahead: a lyric the _user_ typed or corrected is
something they wrote, and belongs to the annotation store, not to the catalog.
Same boundary as everywhere else — read versus written — and Aède does not yet
manage user-written corrections.

## Explicit retrieval, with synchronized words preferred

Retrieval runs only after an explicit `fetch --lyrics` request. It uses the documented [LRCLIB API](https://lrclib.net/docs), followed by the [Better Lyrics public cache](https://docs.betterlyrics.org/docs/providers); no account, key, scraping or application token is configured.

For a track whose duration is missing from the catalog, Aède reads the current
audio file with the scanner's native metadata readers. If they cannot supply a
duration, it asks MusicBrainz for the exact edition placement, then the exact
recording when an identifier is available. MusicBrainz provides matching
metadata, never lyrics or line timestamps.

When matching a recording by its edition position, a missing or zero local
disc number means disc one, as in the catalog's disc counts. Positive disc
positions keep their exact meaning.
An edition answer must identify the selected release-track ID or disc/track position once. A recording filter cannot make contradictory rows for that same placement unambiguous. The independent recording-length lookup remains available when the edition supplies no usable timing.

LRCLIB’s [direct endpoint](https://lrclib.net/docs) accepts a duration from 1 to 3600 seconds. Aède sends whole seconds, so the final fractional second below 3601 seconds remains eligible for a direct lookup. Longer recordings still use the compatible search and public-cache paths.

For ordinary batch retrieval with a duration already measured by the scanner:

1. Ask LRCLIB `/get` with the complete available signature. A genuinely timed answer or an explicit instrumental result finishes the lookup.
2. Otherwise search LRCLIB for the same performer/title. Accept timed alternatives only with those names intact, including live/remix qualifiers, and a measured duration within two seconds. Rank by matching album, then by the closest duration in milliseconds. Use the same order for the version chooser.
3. Try Better Lyrics' documented `/kugou/getLyrics` LRC projection with title, performer, album and duration. Anonymous access only covers cached records; a missing record may require authentication and remains an optional miss here. No credentials are invented or requested automatically.
4. If neither fallback supplies actual timings, retain the original plain LRCLIB answer. If nothing was found, create no file and allow a later explicit attempt.

An unreadable LRCLIB search response is a failure unless the batch has usable
words from another retrieval step. This also applies when a response is an array
with an unreadable record among the entries considered for selection. In the
version chooser it fails the request so the client can retry the search.
Negative durations and conflicting records that claim the same LRCLIB ID are
unreadable results. Identical repeated records still collapse to one choice.

The service field name does not establish synchronization: the shared parser must retain actual timestamped cues. Alternate answers with cues beyond the measured duration plus two seconds are refused. Timed empty clearing cues remain meaningful. Provider text is bounded to 256 KiB. Fallback sidecars carry a `[by:Aède via …]` attribution header, ignored by the normal parser.

Direct LRCLIB answers also check their supplied performer/title/duration against the selected track, including plain and instrumental answers. A partial or contradictory supplied signature fails the request; legacy bodies with none of those fields retain the identity of the exact request. Direct synchronized cues must fit the measured track duration plus two seconds. The batch and exact-track chooser keep looking for timed words when the direct answer has no in-range timed text, including when it contains only clearing cues. If no alternative supplies timed words, Aède retains any usable plain lyrics or in-range clearing cues from the direct answer. A lookup that ends without usable text or valid cues creates no sidecar and can be retried.

An LRCLIB answer marked instrumental must contain no lyric words in either field. Metadata and empty clearing cues are allowed. Both fields can supply timed words that fit the recording. A timeline outside the allowed duration or containing only clearing cues leaves the other field eligible. Plain fallback text can come from either field when its content has no timings.

The exact-track administrative job first searches LRCLIB for compatible timed
versions. Versions with identical chronological cues are deduplicated even when
their LRC formatting differs or repeated timestamps are grouped on one line.
The order of simultaneous lines and blank clearing cues remain significant.
Distinct versions retain their
edition, duration and earliest nonempty timed cue for the chooser. When no duration can
be established, even a lone timed result requires a choice. An explicit
selection loads its stable LRCLIB identifier directly and checks its metadata,
timestamps and current audio source before Aède creates its LRC. If timed search yields no candidate and the
duration is known, Aède tries the direct LRCLIB lookup and the public cache.
A valid synchronized direct answer can be saved without an LRCLIB version ID. An explicit selection by ID still requires the corresponding compatible record.

Exact track selection supports both legacy JSON and SQLite catalogues; only the latter uses the indexed reader, without an implicit migration. An explicit chooser request with no eligible local target fails before provider access. Existing embedded words or an occupied sidecar destination cause a local refusal rather than a `missing` provider result. Ordinary batches retain their skip behavior. The version search checks the audio source again before returning choices or a provider result, including after a MusicBrainz duration lookup.

A lyrics-only request reads the structural catalogue independently of retained
enrichment claims and audio analyses. If regular audio files with different
extensions share a basename in one folder, they share the same LRC destination.
A difference in basename casing also counts when the directory resolves the spellings to the same name.
A batch skips these files, and an exact selection refuses the request before
provider access. This check also sees neighbouring files outside the selected
catalogue slice. A fresh directory check before publication catches an audio
file with the same basename that appeared during the provider request.

The same HTTP client, identifying User-Agent and sequential throttle serve every stage. HTTP 429 or exhausted 503 backoff stops the pass rather than switching providers to evade it. An unavailable optional cache or a cache response that exceeds the sidecar budget after attribution preserves a valid plain answer. For very large libraries, LRCLIB's published database remains preferable to repeated public requests.

This improves new downloads. Existing tags and sidecars are never overwritten, including already downloaded plain words. No reading/playback action starts provider enrichment. Lyrics are a separate copyrighted work; public API availability does not change the rights in the text.

```sh
aede fetch --lyrics                 # every track that has none
aede fetch "Crazy Train" --lyrics   # narrowed, by title or by artist
aede fetch --lyrics ~/Music/Alastis # narrowed by shelf, whatever it is called
aede fetch --lyrics --dry-run       # what would be asked, asking nothing
```

The folder is read the way every option of `fetch` reads one — anything typed
that exists on the disk is a folder, anything else is a name — and
[the manual](../sources.md#restricting-an-execution-by-folder) has the rule. It matters
most here: a shelf is the natural unit for a decision about somebody else's
rights, and _the words for this record_ should not have to be spelled as a
search for a word that happens to match nothing else.

**The typed option is the consent.** The caveat above is printed on every run,
before anything is asked — not once, not in a file nobody opens. It is
deliberately _not_ doubled by a prompt each time: a confirmation asked every
time is a confirmation nobody reads, which would leave the caveat less read
than printing it plainly does. A long run is still agreed to, on the same
threshold as the ordinary fetch, and that is about the ten minutes rather than
about the rights.

**A track that already has words is never asked about.** Embedded words are
read from the catalog's tags. Sidecar presence is checked on disk at both the
remembered path and the usual `.lrc` destination, so deleting a sidecar permits
a new fetch before a rescan. The same adjacent spelling rules as local playback find uppercase and mixed-case `.lrc` files even before a rescan. Aède rechecks those names before looking up each queued track, before offering exact-track choices and before writing the lowercase destination. An occupied spelling still blocks download when its entry is unreadable or is a directory. The header says how many were left out for each reason, because
a filter the reader cannot see is a trap. There is deliberately no `--replace`:
overwriting a lyrics file somebody wrote or corrected is not something this
should be able to do by accident, which is the refusal `--covers` already makes
about artwork.

Presence uses the same parser as display. Metadata-only LRC tags do not hide a missing lyric from acquisition. A genuinely timestamped answer is preferred, including the validated fallbacks above. Readable plain lyrics are used when no timed words are available. Metadata-only answers with neither form create no sidecar and no negative cache. Acquisition and the low-level readers retain valid timed clearing cues, including files that consist entirely of those cues. Playback and complete lyrics views require words before selecting a source, so a clearing-only embedded tag allows an adjacent LRC with words to take over. An existing sidecar remains protected from replacement.

All retrieval modes, including ordinary batches with known duration, require the current regular audio file to match the captured catalogue size and modification time, with subsecond precision when available. The lookup also compares the file snapshot from before the request with the current one before using the result and publishing a sidecar. This comparison includes file identity and status-change time on Unix. A changed, removed or non-regular file receives no sidecar for its earlier recording and remains a reported failure until rescanned. This is metadata identity evidence, not a content hash or protection against a concurrent replacement after the final check.

**Each answer is written as a `.lrc` beside its track**, which is the file every
player already looks for and the one the walk already picks up. It is
registered nowhere: the next scan discovers it exactly as it would one put there
by hand. Nothing is written into an audio file, here or anywhere in this
program. The check that the file does not already exist is made **again** at the
moment of writing, not only in the survey: the two are separated by a network,
and a `.lrc` that appeared meanwhile — by hand, or from a second copy of the
program — must not be overwritten by an answer asked for before it existed.

**The timed form wins where there is one.** The service holds both, and they are
two different things: one is a page to read, the other a file a player can
follow. Taking the plain form when a timed one exists would throw away something
that cannot be recovered.

**An instrumental is an answer, not an absence.** The service says so, and it is
a finished question — telling a reader "no lyrics found" about one would send
them looking for a fault that is not there. Nothing is written for it: an empty
`.lrc` would put a claim on somebody's disk that nobody made, and would then
hide the track from every later run.

**A track the service has nothing for is asked about again on the next run.**
Said plainly rather than hidden, because it is the one cost here a reader might
not expect. A successful answer records itself — the `.lrc` is on the disk and
the track is skipped from then on — so only the misses come back. Recording
those would mean a store of negative claims about a service that gains entries
every day, which is a worse trade than one wasted request on a run somebody
typed on purpose. Above five hundred requests the run says so and names the
published database dump, which is the polite way to fill a whole library.

Its throttle is MusicBrainz's, shared with the rest of the program: one client,
one rate limiter, and being slower than a free service requires is never the
wrong mistake.

### Three things the live answers said that the documentation did not

The parser was written from the documented shape and then checked against real
responses — a hit, a hit with fewer criteria, and a miss. The field names held.
These did not.

**The length is not the service's requirement, it is this program's.** A request
carrying only `artist_name` and `track_name` came back `200`. So the album and
the duration are Aède's insistence rather than LRCLIB's, and the reason has to
be stated as ours: a song has a studio take, a live one and three covers, they
share a title, and the length is what tells them apart. The catalog measures it
on the stream rather than reading it from a tag, so asking the narrow question
costs nothing. A track whose length could not be read is skipped, and the line
that skips it now says why _this program_ declined rather than blaming the
service.

**An empty album is left out of the address, not sent empty.** They are two
different questions — an omitted parameter asks with one criterion fewer, where
`album_name=` states that the album is called nothing — and only the first has
been seen to work.

**A miss is a `404` with a well-formed body**, `{"name":"TrackNotFound",…}`.
Read on its own that document is indistinguishable from a service having a bad
day: it is the _status_ that says "not found". Which is what made
`Refusal::Missing` necessary rather than merely tidy.

Two smaller ones, both kept in the fixture because a parser written from the
documentation would have guessed at them: the timestamps carry a space after the
bracket (`[00:00.15] All aboard!`), and the blank lines between verses are timed
too — kept, because a player following the timings needs to know when the
singing stops. There is also a newer `lyricsfile` field, a richer per-line
format with start and end times; `syncedLyrics` is what a `.lrc` is, so that is
what is written.

One thing the service's answer taught the rest of the program. A `404` used to
arrive as `Refusal::Failed("the service answered 404")`, and the cover pass read
it back out with `detail.contains("404")` — a comparison that stops working the
day the wording changes and says nothing when it does. Here it would have been
worse than a wart: a library of four hundred tracks holds plenty LRCLIB has
never seen, and a run reporting four hundred failures would describe a working
service as broken. `Refusal::Missing` is now its own thing, and both passes read
it.

## Following the playback clock

**Line-synchronized display is implemented in M3.** `aede play <selection>
--lyrics` reads existing tag lyrics or a local `.lrc`, without fetching or
writing anything. It requires terminal output; use `aede track <selection>
--lyrics` for a static listing or redirected output. Missing or unavailable
lyrics do not stop audio. Plain lyrics have no invented clock and appear as a
four-line preview; the static track view remains available for the full text.

For a catalogued whole file with neither usable tag lyrics nor a recorded sidecar path, terminal playback checks adjacent LRC files with the same basename. A newly added sidecar becomes usable without rescanning, including alternate extension casing. Selected image members keep their own catalogue tags.

The shared [`lyrics::Timeline`](../../crates/aede-core/src/lyrics_timeline.rs)
indexes every timed line chronologically without rewriting its source. Lines
with the same timestamp form one cue in original line order; a repeated chorus
appears at each supplied time. Timed blank lines, including the final blank,
end the previous words. Untimed lines remain available in the original lyrics
but receive no guessed position. Before the first cue there are no active
words; a final nonblank cue remains active until the track ends. Parser offsets
are already applied and must not be applied again by a player.

The lookup uses milliseconds from the decoded track's beginning, including
the current seek offset. Native terminal playback follows frames consumed by
the CPAL callback, preserving track-occurrence boundaries across compatible
joins. The ffplay fallback has no consumption counter and displays an explicit
estimate based on active playback time. Pause, seeking, repeat and track changes
recalculate the position. These are player clocks, not a measurement of DAC
latency or proof of the instant sound reaches a listener. The terminal bounds
each cue to four displayed lines and the current width; lyrics rendering and
file reads stay outside the audio callback. Lookahead is bounded to 64 occurrences; if very short sources fill it before rate conversion emits their delayed frames, the player flushes the processing group and waits for consumption. The output stream stays open, while converter rounding and filter tails restart at that exceptional boundary.

## Sharing lyrics with a graphical player

The native `GET /api/v1/lyrics?track=<stable-track-reference>` route lets a
client retrieve the words once for its current track. Its payload preserves
original line order, line text and nullable `at_ms`, together with the source
and `synced` flag. It reads local data using the track's current file identity
and refuses an over-budget complete result instead of silently truncating it.
The [API reference](../api.md) describes access and response details.

Album track pages, track details and the optional lyrics summary share a bounded
in-memory cache of the timing decision. On subsequent requests Aède checks the
audio identity and the current LRC metadata before reusing it. Editing,
replacing or removing the LRC invalidates the timing decision without a
catalogue scan. The cache contains no lyric text and is rebuilt on demand after
an Aède restart.

For whole files, the complete route and the timing summary apply the same validation to a newly discovered sidecar as to a catalogued one. A directory at the preferred lowercase `.lrc` path yields `lyrics_changed` when no usable embedded words are available.

Phémios can use this route independently of the audio stream, then follow its
own playback clock to highlight and scroll the active cue. Audio transmission
time is unsuitable: received samples can still be waiting in the client's
output buffer. The native PCM WebSocket remains unchanged and carries no lyric
packets. A client using another audio transport can use the same lyrics route
and track-relative times; Subsonic lyrics methods are a separate adapter surface.

The delivered timings are per line. Reading binary ID3 `SYLT`, enhanced LRC
word-level timing, editing lyrics and storing user corrections remain separate
extensions; none is implied by the current line-synchronized display.
