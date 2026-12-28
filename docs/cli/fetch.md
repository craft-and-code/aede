# fetch — Enrich artists, albums, tracks, and artwork from chosen sources

fetch is explicit network access. Without a pass option it asks MusicBrainz about artists and albums. Choosing one or more passes runs those requested families; lyrics are never enabled implicitly. Existing paths are folder restrictions, other positional words are artist/album-name restrictions. Both kinds can be combined and apply independently to every pass.

A folder's artist scope includes the artists credited on its local tracks as well as their album artists. A guest without an album of their own remains eligible for artist passes when one of those tracks is in the selected folder; artists confined to other folders are excluded.

Exact MusicBrainz lookups require complete UUIDs. Malformed identifier tags are retained but cannot form a lookup URL or establish certainty. Identification uses another usable ID when available, otherwise a name-search proposal requiring review; a valid album group can therefore remain usable with a malformed edition tag. A malformed retained artist ID cannot start a discography browse or create a completed answer.

Artist, album and label name searches treat valid UUID case variants as one candidate. Different equally ranked identities still need disambiguation, and a search result keeps its original match confidence.

A punctuation-only name such as `!!!` remains a literal filter for a fetch. MusicBrainz name matching also uses the literal spelling when punctuation is the whole title, and ambiguous results list each identity once.

The ordinary album pass follows a newly added or corrected exact edition or release-group ID without requiring `--full`. A previously verified redirect still covers both the queried ID and the canonical ID. An earlier name proposal or an answer for a different scope cannot satisfy the new lookup.

An ordinary refresh and an edition-credit refresh preserve a retained cover address when the MusicBrainz group or exact edition still matches its original scope.

A recognized Wikipedia summary with a null extract lets `--summaries` try the next linked language. An item marked missing by Wikidata cannot confirm a completed absence. A legacy biography with blank text or attribution remains eligible for refresh.

A usable Discogs link retained in a trusted MusicBrainz label claim can supply a profile without a MusicBrainz ID, both on a label visit and in `fetch --discogs`. Completing a missing link requires a valid MusicBrainz UUID; a malformed local or retained selector is refused before any request and preserves earlier evidence and reviews.

Fanart album-cover requests reuse the scanner’s existing folder-cover lookup before downloading image bytes, including differently named local covers. They do not create a second front cover under `artwork/`; missing covers and separate disc artwork retain their existing behavior.

Ordinary runs reuse stored answers and existing local artwork; --full asks again about stored answers but does not overwrite local images. --dry-run lists requests without sending them. Large runs can ask for confirmation; --yes accepts them. Completed answers are saved progressively, so retry after a failure reuses completed work. With the local Unix server, work survives the CLI’s disconnection and can be stopped with cancel.

A completed Discogs label batch with unavailable profiles reports a final partial failure but lets subsequent selected artwork passes run. Provider throttling and unusable passes still stop the run. Discogs label profiles do not supply artist biographies or banners. For a newly added band, run ordinary `fetch` first, then `fetch --summaries --covers --images --fanart`; Fanart.tv needs `AEDE_FANARTTV_KEY`, and uncertain MusicBrainz proposals need explicit review before secondary services may use them. Desktop administration can request this ordering within one task using `musicbrainz:true`.

Known MusicBrainz identifiers support precise recording/work/edition credits; fuzzy name proposals and conflicting identities remain separate evidence for review. Secondary discography, summary and artwork passes follow only exact or explicitly accepted identities; rejected proposals are skipped. Accepting a match preserves its original confidence score. --credits and --recordings are aliases, and recording requests match artist names, album titles and track titles. --identify uses stored acoustic fingerprints and the AcoustID keys; --fanart/--logos require AEDE_FANARTTV_KEY. Put service keys in the process environment, never a public page or URL.

`aede fetch --credits --credit-ref REF --yes` limits the pass to an exact track or edition reference. A track selects its recording and work; an edition selects its own release and identified recordings in that edition. Do not combine this option with a name, path, or other pass. Reused completed answers need no requests.

Both ordinary and targeted credit passes require valid MusicBrainz UUIDs. Malformed tag values are retained as local data but cannot become recording/edition lookup URLs, including with `--full`; the offline `credits` audit reports them as `unidentified`.

Track passes `--identify`, `--lyrics` and recording credits match the local track title, its main artist or its album title. Recording-credit selection checks each local placement, including when the same recording has different titles on different releases; its completed lookup remains shared by recording identity. Identification also retains its file-path name matching.

`--identify` skips SACD selections, CUE intervals and data-image members: a stored fingerprint measures the physical file, not each selected track inside it. The skipped virtual tracks are reported separately, including with `--full`; ordinary files remain eligible. Lyrics batches check the current regular source against the captured catalogue metadata before contacting providers and again before writing a sidecar. A changed or missing file requires a rescan rather than receiving words for its previous recording.

An AcoustID completion belongs to the exact stored fingerprint and whole-second duration sent to the service. Changing either makes the next explicit identification eligible again; a legacy answer without this context is checked once. The CLI checks the current file against the catalogue before sending its stored fingerprint and checks the file again before retaining the answer. A file that changed or became unavailable is reported and the earlier answer and its review are preserved. The retained versioned query key is a cache comparison, not an audio identity or an integrity guarantee.

Use `fetch --identify --dry-run` to preview the files without an AcoustID key. An unreadable AcoustID response leaves the affected file eligible for another lookup, while the batch continues and saves its other usable answers. The command reports the failed response when the batch ends. An explicit AcoustID refusal stops the batch. For repeated candidates with the same recording UUID and score, Aède keeps the row with more usable title, artist and album metadata. If they are equally complete, the choice is stable across changes in response order.

The batch reports a failing exit status for an invalid response, including a body that cannot be parsed as JSON or exceeds the download limit. An HTTP 401 or 403 from AcoustID stops the batch immediately and asks the operator to check the configured key.

Cover Art Archive indexes with malformed supplied `front`/`approved` flags or `types` arrays are failures. They preserve any stored cover address and remain retryable instead of being cached as an absent front.

Fanart cdART keeps the service's disc numbers in numbered filenames, including gaps: discs 2 and 4 use `media-02` and `media-04`. Unreadable supplied disc numbers fail before image transfer or cache completion. Existing numbered images keep their identity when another disc becomes available.

Lyrics retrieval first asks LRCLIB for the available track signature. When that yields plain words, clearing cues without timed words, or no result, it searches compatible timed LRCLIB versions, then tries the anonymous Better Lyrics / Kugou cache. Alternatives must retain the performer/title qualifiers and fit the known duration within two seconds. If these alternatives yield nothing usable, the valid plain words or clearing cues remain available. Existing lyrics are never replaced. Missing duration is resolved from the current file, then known MusicBrainz placements/recordings when possible. See [lyrics retrieval](../design/lyrics.md#explicit-retrieval-with-synchronized-words-preferred).

A valid synchronized timeline can come from either LRCLIB text field. A Better Lyrics response that exceeds the LRC size limit after adding attribution leaves the available LRCLIB result usable. Before each queued track request, Aède checks whether an adjacent LRC appeared since the batch began.

For one exact existing audio file, `--lyrics-choice 0` searches compatible versions. A sole version with known duration may be saved immediately; multiple versions, or any match without known duration, require a choice. The `AEDE_LYRICS_RESULT` JSON line reports `choose`, `written`, `instrumental` or `missing`, with candidate IDs when applicable. Repeat the command with `--lyrics-choice ID` to select a listed LRCLIB version; its signature, timing and current source are checked again before publication. An explicit choice with no eligible local track is refused before provider access. Existing embedded lyrics or an occupied sidecar destination cause a local error rather than a `missing` result; ordinary batches still skip those tracks. `--lyrics-track REF` additionally binds this operation to an exact catalogued track and requires both `--lyrics-choice` and that track's file path. These selectors require `--lyrics` alone and cannot be combined with another pass or a name/folder selection.

Automatic search and the chooser favor the matching album, then the closest duration in milliseconds. The chooser compares versions by their chronological cues, including the order of simultaneous lines and any clearing cues. An unreadable search record fails the chooser. A batch can still keep usable words from another lookup step. If the direct answer's synchronized field contains only clearing cues, readable plain lyrics remain available as a fallback.

A lyrics-only fetch reads the catalogue independently of retained source claims and audio analyses. Audio files in the same folder with the same basename and different extensions share one LRC destination. This includes case variants when the volume treats those spellings as equivalent. Batches skip those destinations and an exact request refuses them before contacting the provider. Negative LRCLIB durations and conflicting rows with the same version ID count as unreadable results.

An adjacent `.LRC` or mixed-case spelling is detected even before a rescan. Version results require the audio file to stay unchanged during lookup. With known duration, a valid synchronized answer from the exact LRCLIB lookup can be saved even if the answer omits a selectable version ID.

A label ID learned from releases can drive an exact `--labels` lookup only when their trusted matching label credits agree. Conflicting IDs for the same name require a reviewable name search; repeated IDs and UUID case variants remain unambiguous. An explicit local label ID keeps priority. The Discogs fallback requires a trusted MusicBrainz label claim, including on the online label page; only a trusted Wikipedia biography suppresses that fallback. A cached front-cover URL also requires a trusted artwork claim before reuse. A malformed Wikidata or Wikipedia response counts as a failed request, preserving any biography and its credit rather than caching an empty answer; a valid empty sitelinks table or summary remains a completed absence.

After an accepted MusicBrainz match, the independent Discogs lookup is identified by its confirmed numeric ID/name while the original MusicBrainz score and review stay unchanged. Existing Discogs rejections remain effective. Refresh older approximate Discogs copies with `--full` or the online label page; no migration runs during browsing.

For `fetch --labels`, names made entirely of symbols use their literal spelling when matching label credits. If the current pressing has a valid edition UUID, a retained credit must identify that pressing or a verified edition alias. A different exact label UUID from a tag or a trusted pressing credit reopens a cached lookup without `--full`. With no valid tag or usable edition credit, `--labels --full` refreshes an already trusted label by its retained UUID and carries forward its original match score and decision.

An edition credit can supply a label ID only when the edition resolves in the current catalogue. The current edition snapshot supersedes older disc-folder snapshots. With no current snapshot, a sole unambiguous former reference remains useful.

An ordinary `--discogs` batch skips a rejected profile even if its cache is expired or absent. `--full` can retry the transfer while keeping the rejection.

Discogs linked names are reused only while fresh for the same profile and unchanged markup. A profile-only check keeps the linked names' original date; repeated visits cannot renew them indefinitely. Expired names are fetched again, with the old profile and reviews preserved if that refresh fails.

Unreadable recording/edition relationship tables or consumed credit/work targets, AcoustID recording metadata and Wikidata/Fanart image tables are failures, not completed empty answers. They leave prior source evidence and decisions intact and remain retryable. Optional absent metadata and valid empty tables retain their existing meaning. A portrait already present as JPEG or PNG is left alone in both ordinary and `--full` portrait runs, before any provider request. An existing JPEG/PNG label logo also avoids another image transfer; its Fanart.tv metadata lookup can still run, including with `--full`.

The same relationship-table admission applies to MusicBrainz artist and label lookups, and artist search entries. A present unreadable `relations` value cannot replace previously retained links or memberships during a refresh. An absent table, a valid empty table and unknown relationship objects keep their existing meaning.

`--portraits` tries the original Commons file when the requested thumbnail is missing or unreadable. The same image limits apply to both. A local portrait added during the transfer is kept without a provider receipt.

Unreadable active Wikidata portrait/logo statements remain failures, with no cached absence or image transfer. Exact MusicBrainz image and lyrics-timing lookups accept valid merged canonical UUIDs; edition timing still requires the selected placement/recording.

Images and .lrc lyrics are sidecars, not rewritten tags. New sidecars are published without replacing existing files; their filesystem must support hard links, otherwise the download refuses the unsafe publication (for example FAT/exFAT). Artist assets use a shared artist folder when one exists, otherwise the data assets directory. Album artwork lives beside the album/in artwork/. On fetch, --images and --size require --covers. --banners requires --logos or --fanart; every --no-* exclusion requires --fanart. Positive --logos/--banners cannot be combined with their corresponding negative exclusions. Summaries retain source, licence and preferred language. A server-submitted fetch uses the server’s environment and paths, not the connecting machine’s.

Fallback artist/label cache identifiers must be single ordinary path components. Path-shaped identifiers and existing symbolic links or non-directory entries in the cache hierarchy have no destination. This checks the observed hierarchy; it does not protect against another local process replacing directories concurrently.

`--covers` uses an edition ID first, then a release-group ID already in local tags or trusted source evidence. A cover removed since an earlier fetch can reuse its saved address. A remembered cover path is checked on disk, so deletion does not require a rescan before recovery; an existing entry or an unreadable presence check keeps the non-replacement behavior. For an eligible target, an explicit `--size` or `--full` asks the index again, so a previously saved thumbnail width does not override the new request. A newly confirmed front replaces an earlier negative answer even if its transfer fails, allowing an ordinary run to retry it. JPEG and static PNG pixels are fully decoded before publication, and their containers must end correctly. Incomplete containers and undecodable pixel streams are refused. Animated PNG is refused explicitly. Images are limited to 32 MiB, 8192 pixels per axis and 16 million pixels; choose a smaller archive `--size` if an original exceeds those limits. Validation requires no external helper. JPEG has no integrity checksum, so this checks decodability rather than certifying an unchanged original.

An existing front cover is reused under any filename the scanner recognizes, even before a rescan or when it appears during the transfer. Reusing the local image counts as zero downloads and zero failures. An index lookup can still run under the existing ordinary or `--full` rules. Extra images are handled independently.

A saved image address that returns HTTP 404, HTTP 410, an oversized response or unreadable image data triggers a fresh lookup when the current edition or release-group index is known. Aède tries the available sizes of a front before moving to another listed front, with approved entries preferred and no repeated addresses in the same attempt. An extra image can also fall back to another size at the same artwork position in these cases. A newly confirmed address remains available to retry if its transfer fails. An invalid index leaves the previous address intact. A network failure during a new front download gets one retry at the end of the batch.

The `--covers --images` pass records completion under `coverartarchive-artwork` only after every extra image succeeds, including a valid answer with no images. An existing `artwork/` directory alone does not mean the pass finished. Retries skip individual image files already saved. Use `--full` after deleting extras you want downloaded again; existing images remain untouched. Lyrics already on disk are skipped even before a rescan, and matching requires at least one whole second of known duration.

When a valid index shows artwork missing from a previously completed pass, Aède clears that completion before retrying transfers and keeps any review decision. A failed image leaves the other positions eligible in the same run. A later run resumes the missing positions. Archive type selection uses the first recognized non-front type if an image has several labels.

Cover lookups prefer a valid local edition ID, then a group ID from the tags or the catalog graph. An unambiguous trusted MusicBrainz answer attached to a former disc folder can also supply the identity.

Each artwork position reuses either supported file extension, including when a JPEG or PNG appears during transfer. An archive type such as `" Front "` still identifies the front cover.

Front covers, archive extras and each Fanart image family retain separate decisions. An allowed family can use a shared index without publishing or completing a rejected sibling. Legacy aggregate Fanart rejections still protect artist portrait/background/banner or album cover/cdart; artist and label logos remain independent. Portrait fallback honors the corresponding Fanart decisions while leaving Wikidata independent. These checks also apply when a rejection precedes its matching cached answer. `--size` refreshes the index only if a requested family remains eligible, without overriding a rejection. `--full` permits an explicit retry without removing or accepting the retained rejection.

Archive selection tries the requested size, then the original, then the largest supported available thumbnail. An index containing only another thumbnail size is not a missing image; blank addresses are ignored. The same selection supplies front covers, extras and server cover recovery. Fanart album artwork requires a usable release-group UUID: an unusable local tag can fall back to a trusted group claim, while an edition identity cannot stand in for a group.

Deleting a lyrics sidecar allows it to be fetched again before a rescan. The pass checks both the remembered path and the usual `.lrc` destination on disk; existing entries are still never replaced.

Deleting a downloaded portrait also makes its positive Wikidata/Fanart answer eligible again without `--full`. Existing regular images in the artist folder or a trusted canonical/merged-alias cache avoid a new request. Other providers' completed absences stay cached; an explicit rejection prevents ordinary recovery of the same claim. Failed recovery preserves the previous evidence and review.

LRC metadata headers alone do not count as lyrics in a tag or provider answer. A readable plain answer remains usable when the synced field contains only headers; a response with no readable lyrics creates no sidecar and remains retryable. Timed empty cues retain their meaning, and an existing sidecar is still never replaced.

Direct LRCLIB answers also validate supplied performer/title/duration, including plain and instrumental results. A different or partially unreadable signature is a failure. Synchronized cues after the measured duration plus two seconds are discarded; compatible alternatives or readable plain words can still be saved. If nothing usable remains, no sidecar is created and a later explicit run can retry.

A response that marks a track instrumental and supplies lyric words is refused. When the response fields are swapped, readable plain words remain available as a fallback.

Discography pages are stored only as a complete answer. An invalid release-group UUID, a missing or blank album title, a malformed page, repeated entries, inconsistent totals or the ten-page limit leaves the previous answer intact. A successful complete answer, including an empty discography, is cached across restarts. `--full` asks again. Older non-empty lists remain usable. An older empty list without completion evidence is fetched once to distinguish an answer from an artist never browsed. Unreadable stored entries invalidate the whole discography so it can be requested again. Other artist facts remain available. A rejection on the current artist reference also prevents a lookup through an older reference to that same MusicBrainz identity.

With a folder selected, the discography pass starts from principal albums in that folder. A name filter can reach an artist through a trusted retained reference. The pass still browses the preferred claim for that artist, with priority given to the trusted claim on the current catalogue key. An ordinary pass reuses a complete discography kept under a former reference for the same identity or a verified redirect. `--full` refreshes the preferred claim.

A retained artist alias can also reach the explicit biography pass by name or folder. The pass uses the current MusicBrainz artist claim when it exists and uses a compatible legacy claim when the current one is absent. A Wikipedia rejection for the same Wikidata ID under the current artist reference also applies when fetching via an old reference. When a retained Wikipedia biography is pending, rejected or no longer matches the trusted artist identity, the artist card shows its status and attribution. The original text remains available in source inspection.

A MusicBrainz rejection under the current artist reference blocks link completion and biography fetching through a former reference to the same identity. A verified former MusicBrainz claim can supply the Wikidata link and still refresh the Wikipedia row already stored under the current reference. Artist cards check that trusted link before displaying an unreviewed biography.

Release type fields are checked in name searches, exact group/edition lookups and discography browsing: unreadable primary/secondary types cannot become a studio album by default. A failed refresh preserves the earlier answer and its review. The same check reopens an unreadable cached discography; unknown future type names remain readable. AcoustID recording metadata likewise requires valid MusicBrainz UUIDs, preserving existing evidence and reviews on failure rather than storing an unusable match or a miss.

Set `AEDE_ACOUSTID_KEY` to the application key and `AEDE_ACOUSTID_USER_KEY` to the personal key shown on [your AcoustID account page](https://acoustid.org/api-key). Distributors can build Aède with an application default using the compile-time `AEDE_ACOUSTID_DEFAULT_APP_KEY`. A valid runtime `AEDE_ACOUSTID_KEY` overrides that default. `aede --version --json` reports its presence as `acoustid_default_app_key` without returning the value. The personal key can be reused across applications. AcoustID requires both keys for lookups from January 1, 2027. Aède sends them in HTTPS headers and the fingerprint and duration in the request body. [AcoustID web service documentation](https://acoustid.org/webservice#api-keys).

## Syntax and arguments

```text
aede fetch [name… | folder…] [options]
```

Zero or more existing folders or name terms. Quote a multiword name. A path must exist to be treated as a folder.

An optional `--artist-ref REF` narrows `--summaries` alone to one exact local artist reference. It cannot be mixed with positional names/folders or other passes; absent or ambiguous references fail. This is the same selection used by the [administrative review interface](../server/source-review.md), without fuzzy name expansion.

## Options for this command

| Option | Meaning |
| --- | --- |
| `--yes` | Skip the confirmation when this command asks for one. Inspect the intended operation first; use deliberately for unattended execution. |
| `--full` | Query stored source answers again; never overwrite local artwork or audio. |
| `--artist-ref REF` | Select one exact artist reference for `--summaries` alone; no positional targets or other passes. |
| `--summaries` | Fetch Wikipedia introductory prose via Wikidata, with language, attribution and licence. |
| `--discography` | Fetch MusicBrainz releases credited to artists; missing compares these with the local catalog. |
| `--covers` | Fetch missing front covers from Cover Art Archive; local images are never replaced. |
| `--identify` | Ask AcoustID about stored fingerprints; first compute them with fingerprint. Uses `AEDE_ACOUSTID_KEY` and `AEDE_ACOUSTID_USER_KEY`. |
| `--credits` | Fetch recording, composition and exact-edition MusicBrainz credits and explicit work/part relationships using known IDs. |
| `--credit-ref REF` | Restrict `--credits` to one exact track or edition; no positional targets or other passes. |
| `--lyrics-choice ID` | For one exact audio file with `--lyrics` alone: 0 searches versions; a positive LRCLIB ID selects and revalidates that version. A unique compatible version with known duration can be saved during search. |
| `--lyrics-track REF` | Bind an exact-file lyrics operation to this stable track reference; requires `--lyrics-choice` and the matching file path. |
| `--recordings` | Compatibility spelling of --credits; identical behavior. |
| `--portraits` | Fetch artist portraits through Wikidata first, with the existing Fanart.tv fallback. Also fetch attributed Commons images declared on Wikidata for identified contributors and group members. The name filter accepts the spelling used in the credit. |
| `--logos` | Fetch artist and identified-label logos from Fanart.tv; requires AEDE_FANARTTV_KEY. |
| `--fanart` | Fetch supported Fanart.tv families in one metadata pass: logos, portrait, banner, background, album cover and cdART. Requires its API key. |
| `--no-logo` | Exclude artist logos from --fanart. Requires --fanart. |
| `--no-label-logo` | Exclude label logos from --fanart. Requires --fanart. |
| `--no-portrait` | Exclude portraits from --fanart. Requires --fanart. |
| `--no-background` | Exclude backgrounds from --fanart. Requires --fanart. |
| `--no-banner` | Exclude banners from --fanart. Requires --fanart. |
| `--no-album-cover` | Exclude album covers from --fanart. Requires --fanart. |
| `--no-cdart` | Exclude disc images from --fanart. Requires --fanart. |
| `--banners` | Also fetch a wide artist banner with --logos or the complete --fanart pass. |
| `--labels` | Identify record labels through MusicBrainz. Name-only proposals remain reviewable claims. |
| `--discogs` | Retrieve identifier-linked Discogs profiles for labels without Wikipedia prose. Combine with `--labels` to identify labels first; fresh profiles are reused unless `--full`. |
| `--size VALUE` | With fetch --covers: 250, 500, 1200 (default) or original. With spectrum: standard (default) or full; half remains an alias. |
| `--lang CODE` | Preferred language for --summaries prose, for example fr. Without this option, nonempty LC_ALL takes priority over LANG; an empty LC_ALL lets LANG apply. English remains the fallback; without a prose pass this setting does not create a summary request. |
| `--images` | With --covers only, also download missing non-front Cover Art Archive images into artwork/. Refused without --covers. |
| `--dry-run` | Preview the work without making downloads or creating outputs. It can still validate tools and inputs. |
| `--lyrics` | On track, display lyrics; on search, search their text; on fetch, download missing .lrc sidecars through LRCLIB and the Better Lyrics public cache. |

The shared [options reference](options.md) explains `--data`, `--no-color`, `--help`/`-h`, `--version`/`-v`/`-V`, option values and output/pagination rules. These shared presentation/data options do not make every command support CSV/JSON or pagination.

## Examples

```sh
aede fetch --dry-run "$HOME/Music/Jazz"
aede fetch --credits "$HOME/Music/Jazz"
aede fetch --summaries --lang fr "Miles Davis"
aede fetch --lyrics "$HOME/Music/Jazz"
aede fetch --covers --images "$HOME/Music/Jazz"
aede fetch --fanart --no-background --no-cdart
```

## Result and errors

Artwork totals include every newly published image even if a later image or logo fails. Earlier Fanart family failures remain reported when the logo also fails. A resumed pass counts only its new files; an incomplete family remains eligible for retry.

Each requested pass names its scope and reports stored/downloaded answers, refusals and failures. “Left alone” means no unambiguous answer was chosen, not that tags were changed. Individual HTTP failures can be counted while later requests and passes continue, so exit code 0 does not guarantee every request succeeded; read the per-pass report. An unusable option or storage failure stops the run. HTTP 503 receives bounded increasing waits; a persistent refusal stops the run. HTTP 429 stops immediately without that retry sequence. Already completed work remains saved. --dry-run prints requests and “nothing was asked” without creating sidecars, source records or the writer lock; refusing a large-run confirmation also asks nothing. Rescan after downloaded artwork/lyrics to attach their sidecars to catalog navigation. Review ambiguous identity proposals before relying on them.

## Related reading

[fingerprint](fingerprint.md), [credits](credits.md), [review](review.md), [missing](missing.md).

Detailed existing guide: [sources.md](../sources.md).

A current positive Fanart logo answer does not suppress recovery when its downloaded file has disappeared. A later explicit logo/Fanart pass reopens that artist and reuses the existing disk guards for other images. Negative answers keep their normal no-repeat behavior. Album fronts already detected by the scanner are still reused without a duplicate binary download.
