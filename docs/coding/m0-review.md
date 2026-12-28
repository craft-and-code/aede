# M0 catalogue, storage and copy safeguards

M0 includes local metadata/graph construction, persistence/conclusions, queries/personal interchange, diagnostics and copy/conversion. This consolidates the former chronological reviews; regression mechanics remain in declared sibling suites and Git. [Current state](current-state.md) records qualified verification, not a claim that every input/interleaving is covered.

## Native readers and file admission

The fallback metadata reader uses the descriptor already admitted by the scanner. I/O errors surfaced during format probing or by the APE, WavPack and generic fallback parsers retain their I/O category, so temporary source failures preserve the catalogue entry. Structural and truncated input retain their existing format failure.

Readers preserve container boundaries, checked arithmetic and unknown properties rather than guessing unsupported codecs. ID3v2.4 unsynchronisation applies after consuming each encoded frame; v2.3 retains whole-tag handling. Group headers, original-date priority, leading ID3 on FLAC and recording-versus-placement identifier fields remain distinct. Ogg duration scanning uses complete page boundaries rather than matching header-shaped packet bytes; synthetic structure fixtures do not replace real codec tests or whole-file CRC verification.

Opus metadata uses the shared container inspector's programme length minus pre-skip, selecting the logical serial already used for identification/tags. Absolute granule origins cannot inflate duration, and a multiplexed file's default probe track cannot replace the selected stream. Existing metadata caches need `scan --full`; native decoder profile admission stays separate. Four synthetic Ogg guards retain their page constructions, read-window limits and arithmetic assertions directly against page/granule helpers; real mono/stereo and multiplexed encoded fixtures qualify public Opus timing.

FLAC container integrity sums only CRC-verified frame block sizes and compares them with a nonzero declared sample count. Complete-frame truncation and inconsistent known totals are damaged even when surviving checksums match. Unknown totals retain CRC-only scope; existing verdicts need an explicit full recheck.

Native FLAC picture blocks establish a cover hint only when they declare a nonempty payload that fits within the block after its MIME type, description and fixed fields. The scanner reads length fields without loading the image and retains a valid hint when other blocks are empty or incomplete. Use `scan --full` to refresh old hints.

Native FLAC metadata requires one initial STREAMINFO of the prescribed length and a last metadata block. AIFF and AIFC metadata require one complete common chunk. An AIFC compression code is read only in an AIFC form. Fresh metadata reads and explicit full scans apply these admission rules.

Ogg FLAC applies the same picture-length check during metadata scanning and extraction. A packet must contain the full declared metadata block, and a picture must have a nonempty payload inside that block. Empty or incomplete blocks leave later valid pictures available. Use `scan --full` to refresh existing catalogue hints.

Ogg metadata reassembly discards an unfinished packet at the end of the file or when its continuation is missing. A continuation without its beginning cannot become a packet. Scans can still read complete long-comment fields when only the bounded head window ends. Tail timing ignores negative granule positions. Vorbis and Ogg FLAC ignore Opus pre-skip metadata when deriving durations. Use `scan --full` to refresh cached entries.

FLAC and ID3 picture entries that contain a URI do not count as embedded artwork. ID3 requires picture bytes after the correctly aligned description terminator. Vorbis picture comments must decode to a picture entry with embedded bytes. Extraction skips link-only and empty entries before choosing a preferred image, so a linked front cover cannot hide an embedded alternative. These checks cover container framing and leave image decoding to extraction. A full scan refreshes catalogue artwork hints already cached.

Embedded artwork extraction probes the checked audio descriptor for its container, with the filename extension as a fallback. A FLAC file carrying an `.mp3` suffix can yield the same cover that the scanner detected. This applies to CLI extraction. The connected artwork API serves catalogued sidecar files.

Ogg integrity retains per-serial ordered page state from BOS/sequence zero through EOS. Whole-page loss/repetition and any unclosed observed stream are damaged even when all remaining page CRCs match; complete chained and multiplexed streams retain their results. Existing Ogg verdicts require `check --full`. This does not decode audio or establish original-file identity.

The shared EOF compatibility rule admits one exact 128-byte ID3v1 trailer after complete Ogg audio, without counting it as a page. Other/truncated/overlong trailers and unclosed streams remain damaged; the trailer never replaces EOS.

The native ID3v1 reader preserves Latin-1 names while retaining valid UTF-8 compatibility and primary-tag precedence. ID3 comments/unsynchronised lyrics recognize the descriptor/body boundary before discarding empty values; descriptors and missing terminators never invent body text. ID3v2.3 genre refinements unescape a doubled opening parenthesis. These text-reader corrections apply to fresh reads; `scan --full` refreshes existing metadata caches without modifying source tags.

ID3 UFID/UFI recording identity is confined to the MusicBrainz root owner URI. Existing HTTP/HTTPS, scheme/host-case and one trailing-slash compatibility remain; unrelated host/path/query namespaces cannot supply or supersede an MBID. Real MP3 path/descriptor reads cover ID3v2.2–2.4 and separate recordings while preserving all audio. Old cached metadata requires `scan --full`.

Label names and their MusicBrainz identifiers retain empty/repeated positions after key normalization. The builder skips a blank name only after locating its corresponding slot and never interns a blank identifier. Repeated names keep the first known identifier; later slots cannot spill into a different name. Independent Vorbis, ID3, fallback, RIFF INFO and MP4 item lists cannot borrow each other's unpaired values. ID3 preserves these positional fields before general text cleanup, and MP4 admits empty freeform strings. Real FLAC/MP3 fixtures exercise native path/descriptor reads, graph construction, five ID3 encodings and persistence while retaining encoded frames; the existing MP4/RIFF cases gain boundary assertions without losing their former controls. Other text keeps trimming, blank suppression and deduplication; old caches need `scan --full`.

MP4 audio selection must not be overwritten by video tracks, and each selected audio description starts with independent codec, losslessness, channel, rate, precision and bitrate fields. A later AAC or unknown description cannot inherit ALAC precision or bitrate. Header fields and child configuration boxes are confined to their sample entry; a short entry cannot obtain properties from subsequent bytes. ALAC configuration applies only to an ALAC description, never to AAC, Opus or an unknown codec. Extensible WAV uses valid precision rather than padded slot width; compressed or unknown WAV formats do not claim PCM precision from their encoded word width. Unsupported compressed AIFC does not claim PCM depth/duration; MPEG layer and WavPack hybrid/float properties remain explicit. Native metadata takes priority over stale legacy fallback tags. Invalid/truncated/high-rate descriptors fail or retain unknown facts without overflow.

AIFF/AIFC extended clocks must round into the positive catalogue-rate range before any integer cast or derived duration/bitrate. Oversized, nonfinite and sub-unit clocks that would round to zero retain unknown timing rather than saturated or zero-valued facts. Real integer and floating PCM fixtures retain their other metadata through native, path and descriptor reads; the largest representable clock remains admitted. Existing metadata caches require `scan --full`.

Path-based metadata, artwork, integrity, lyrics and imported-report readers admit regular files before opening; static FIFOs/special files must not block. Case-insensitive accepted sidecar extensions remain attachable. These checks are not a sandbox against hostile concurrent ancestor replacement.

MP4 nested item/data/free-form readers use exact bounded cursor reads rather than clipping declared lengths. Partial bodies cannot supply text, numeric facts or artwork hints; complete preceding values and later outer siblings retain their ranges. Short unknown children are skipped without losing later data. Pending positional label names retain one empty slot, while a preceding complete value never gains a phantom extra slot. Cover presence requires nonempty complete data and preserves earlier valid pictures. Real ALAC/JPEG/PNG controls and JSON/SQLite graph round trips retain original media bytes; all 22 earlier MP4 tests remain. Existing metadata caches need `scan --full`; image decoding and storage versions are unchanged.

MP4 ordinary and free-form scalar metadata share the declared numeric decoder: signed type 21 retains its sign, unsigned type 22 retains its positive range, and both require 1–4 bytes. Empty/oversized payloads cannot invent zero or a truncated value; positional label slots remain present. Real ALAC metadata replacements retain the complete original media prefix/offsets and preserve a numeric free-form date through graph construction and JSON/SQLite persistence. The existing UTF-8/UTF-16, artwork and structural numbering cases retain their assertions and count. Existing metadata caches need `scan --full`; no decoder profile or storage version changes.

MP4 compilation flags use that same integer decoder for signed and unsigned data atoms. A nonzero value with leading zero bytes still identifies a compilation, and an empty or oversized integer cannot set the flag. Existing cached MP4 metadata can be refreshed with `scan --full`.

MP4 ordinary and free-form text data type 2 uses one native UTF-16BE decoder, including surrogate pairs; UTF-8 and artwork admission remain separate. Lossy malformed-surrogate handling and an ignored odd tail match the existing ID3 policy. Real ALAC metadata replacements preserve the entire original media prefix and offsets, and graph/lyrics round trips retain Unicode through JSON and SQLite. Existing metadata caches require `scan --full`.

WAV/AIFF chunk admission requires the full declared payload inside the file. The optional final word-alignment pad is separate from payload bytes; a complete odd-sized payload remains readable without that final pad. A truncated chunk cannot supply duration or format properties merely because it is short by only one byte. These metadata boundaries are separate from complete audio-integrity verification.

A WAV without a complete format chunk is reported as malformed. Metadata revision 4 rechecks cached WAVs classified as PCM without any channel, clock or precision fields, including when such metadata belongs to an image member. Existing known PCM and unsupported-format labels keep their previous behavior.

Repeated WAV format or audio data chunks are reported as malformed. A unique data extent and the format byte rate determine duration even when the data precedes the format. A full scan applies these rules to cached metadata.

AIFC `twos` is catalogued as big-endian integer PCM, with its source precision and duration. Metadata revision 10 refreshes older `twos` entries, including image members. Readable format labels treat retained zero sample rates, bit depths and bitrates as unknown.

MPEG Xing/VBRI/LAME readers confine duration and gapless evidence to the first declared frame, even when the probe contains later frames. Complete own-frame headers remain readable in otherwise truncated audio. Metadata revision 2 refreshes existing MPEG entries once, retaining unchanged-byte integrity. Fingerprints survive only when programme duration agrees. Vorbis revision 1 remains reusable; unavailable sources keep their prior facts until actually read.

A truncated MPEG frame without usable Xing/VBRI/LAME data leaves stream properties unknown. The native reader stops the audio probe before an ID3v1 trailer, which can still supply text tags. Use `scan --full` to refresh old cached MPEG metadata.

MP4 sound-description versions above 1 leave technical fields unknown after resetting the selected description. Their compatibility constants cannot become channel/rate/precision facts. Reader revision 3 refreshes MP4 metadata once; the required revision also includes every image member, retaining current MPEG 2 and Vorbis 1 scopes. Fingerprint reuse compares each member's path, encoded size and programme duration as well as the physical source duration; physical `None == None` cannot conceal a changed programme.

MP4 metadata keeps a missing audio codec unknown. An unsupported sample-description code remains visible without establishing lossiness in statistics or exports. Reader revision 7 refreshes cached MP4 entries previously marked AAC, including selected members of disc images.

## Scan and graph identity

Direct track and album lookups compare symbol-only titles exactly when normalization would erase the title. A blank argument still selects nothing, and distinct punctuation titles remain separate lookup results.

Scanning also keeps different symbol-only albums by the same artist in one folder separate. Older catalogues reserve the original empty-title reference for the title they displayed. The reservation survives a temporarily missing album and is available to indexed SQLite and restricted catalogue views, keeping annotations on the intended edition.

Edition inference retains literal symbol-only album and track titles, requires a nonempty track list, and compares absent or zero disc positions as disc one. Exact stream rates distinguish encodings that share a rounded display label. Relation rule 8 repairs older graphs during full JSON and SQLite loads without rewriting their bytes. An ordinary scan republishes the corrected edges for indexed SQLite reads.

Relation rule 9 rejects inferred duplicate and other-edition links when two albums carry different valid MusicBrainz release-group UUIDs. Matching group UUIDs, including case variants, and editions with missing group tags still use track-list and encoding evidence.

Relation rule 10 requires matching compilation status for inferred duplicate and other-edition links. An ordinary album without an identified album artist and a compilation no longer qualify for a link on matching tags alone. Older relation tables rebuild when the catalogue loads.

Relation rule 11 refuses inferred duplicate and other-edition links when corresponding tracks carry different valid MusicBrainz recording UUIDs. Full JSON and SQLite loads rebuild older inferred relations. A normal scan republishes the indexed relation projection.

Relation rule 13 keeps an explicit track number zero separate from a missing number. It also trims codec names and treats zero-valued encoding properties as unknown. For lossless audio, a retained bitrate only becomes redundant when both the sample rate and bit depth are known. Full catalogue loads rederive stale links from stored metadata, and the next scan republishes the indexed relation rows.

Relation rule 14 derives a single structural link in each direction for a repeated recording–work or release–label membership. Full JSON and SQLite loads also rebuild the relation table when tracks are present and there are no relation rows. Validated memberships stay in their stored order, with the next scan publishing the repaired relation projection.

Relation rule 15 rejects inferred duplicate and other-edition links when two corresponding tracks have disjoint known main performer credits and no common valid recording UUID. Full catalogue loads rederive older links, and a normal scan republishes the indexed relation projection.

Relation rule 16 compares encodings on the same paired tracks used to establish the edition match. Tracks sharing a title and position can still differ by duration or recording identity. Swapped encodings on those tracks identify another edition. Full catalogue loads rederive older links, and a normal scan republishes the indexed relation projection.

Blank recording identifiers fall back to the local placement for graph navigation and indexed user references. For owned-edition matching and cached release types, a valid catalogue group UUID takes precedence over an opaque edition tag. A valid UUID from the edition still takes precedence, and opaque legacy keys remain usable when neither candidate is a UUID.

Symbol-only genres and labels use their trimmed literal spelling for interning and direct lookup. This keeps distinct track and edition memberships and references through JSON and SQLite. A normal scan rebuilds existing facets from retained raw tags.

Artist names that normalize to an empty key retain their literal spelling too. A normal rescan separates unrelated symbolic names from the retained tags. Matching unambiguous MusicBrainz identifiers can still establish an alias.

Plural artist/original-date diagnostics follow the builder's actual fallback rules. Feature splitting operates on original string byte offsets, preserving Unicode names and the earliest matching marker. Indexed label identifiers do not spill into another name. Late release-group evidence keeps internal/public identities consistent; conflicting identifiers are not silently merged.

A preferred date without a usable year no longer hides a usable alternate date. Catalogue construction and `doctor` share the same ordinary-file, image-member and CUE fallback rules. A normal rescan can update retained release years without rereading unchanged audio.

Within each eligible date field, the first usable value takes priority over later alternatives, including on selected audio members. Filename fallback admits a track number when its digits stand alone or are separated from the title, preserving titles such as `100gecs`. The catalogue name search includes genres, with the existing genre detail commands and HTTP references.

Cache reuse requires usable source identity. Unknown/pre-epoch modification precision cannot collapse into a reusable zero stamp. Retained unavailable roots are not evidence of deletion or permission to recreate their folders. Inverse graph memberships must agree with forward references. Duplicate/edition inference requires positive known duration and compatible channels/properties, not matching display labels alone; unknown evidence never advertises recoverable bytes.

CLI root and exclusion edits use the same bounded identity resolution as scan selection. Surviving links keep their unavailable target identity for exclude/include and root removal. Loops, missing-parent ambiguity and file/.. cannot be flattened into another rule or saved as an effective exclusion. Only an explicitly removed exact stored spelling may bypass an unresolved identity, preserving repair of older rules without deleting a neighboring canonical rule. --no-scan retains the current view until scanning; audio, personal data and retained conclusions stay intact.

CLI scopes include catalogue paths reached through followed aliases, including mixed physical and aliased subfolders. Explicit child roots remain selectable below an ancestor that cannot be listed. A complete listing of the child can establish local removals while unreadable siblings retain their entries. Scan previews and publication both refuse unreadable personal documents before building the graph.

Named scan folders use the bounded resolver for root edits. A regular file or missing component before `..` causes both preview and publication to refuse the selection. When a discovered file cannot be reopened, the scan keeps its previous entry and reports the read error. A later complete listing can confirm that the file has gone. The human report describes catalogue removals, which also include files that are still present outside the selected scope.

Adding a parent no longer drops an explicitly watched child that is unavailable or has moved behind a directory link skipped by an ordinary traversal. Automatic root and exclusion edits publish the new policy with the rebuilt catalogue, so a failed scan before publication leaves the same edit retryable. The human scan summary distinguishes reports read in this run from all analyses retained in the catalogue. The scan JSON shape stays the same.

A child explicitly declared unavailable stays watched even when its mountpoint exists under an available parent. Directory enumeration skips already reported offline paths before requesting their entry type. An ordinary file occupying the offline mountpoint does not become an audio entry, and the previous catalogue entries stay available.

Removing an exact saved root or exclusion applies only to that rule, even if its path has since become a link to a separately saved folder. During a scan, an explicitly unavailable alias and its target both retain cached audio when encountered under the selected roots.

A scan checks exclusions against both the walked path and the physical directory entry, before following a final link. The rebuilt catalogue records the exclusions actually applied and refuses paths that cannot be stored losslessly. `roots --remove` takes one path, and `--no-scan` requires an edit. Deferred edits preserve existing conclusions bytes and migrate legacy inline evidence before publication. Listing the rules uses the structural catalogue independently of the conclusions store.

A declared unavailable volume can also be reached only through a followed link outside the watched tree. The scan blocks the physical volume, preserves its indexed alias paths, and retains a missing mountpoint nested beneath a followed directory link. Independent folders still refresh, and unvisited external paths are outside the retention scope.

CLI conclusion attachment shares Core's programme-duration/member-identity guard. A retained prefix fingerprint rejected by a metadata refresh cannot reappear through `conclusions.json`, in normal or full scans. Same-programme recovery, reintroduced paths and unchanged-byte integrity retain their prior rules; publication removes the obsolete fingerprint before the next cached scan. Real chained Vorbis exercises JSON and SQLite orchestration.

Acoustic fingerprinting checks the scanned identity before launching the helper and rejects observable source changes during measurement. Successful observations update only the affected rows in the independent conclusions store, carrying forward legacy inline evidence if necessary. JSON and SQLite keep the same catalogue bytes and publication revision during fingerprint collection.

Release barcodes and media descriptions follow the other optional edition facts: later track metadata fills an absent field while the first known value remains authoritative. Ordinary files and image-member metadata share this behavior. Graph rebuilding applies it from retained tags, with JSON/SQLite persistence and input-order controls.

The retained `background_vocals` credit is a performance, with guest/compilation participation, collaborations and performing selections. Composing/producing remain non-performing. Relation rule 7 rebuilds older complete JSON/SQLite graphs in memory without rereading audio or changing credits; a normal scan republishes those relations into existing indexed SQL views.

Filename-derived track and recording titles only drop prefixes that the existing track-number inference admits. A rejected numeric prefix or ordinary initial punctuation remains title text; explicit title tags and admitted numbering retain their priority. Normal catalogue rebuilding applies the correction even when raw metadata is reused.

Supplied optional graph identifiers must be valid unsigned 32-bit references. Album-artist, release-group, track-release and recording references cannot silently become absence or a legacy default when their supplied value is malformed, including when no inverse membership exists. Missing/null fields retain their legacy behavior. JSON and SQLite loads refuse malformed references without rewriting the store.

Known catalogue/entity scalar properties share the file-field type guards. Invalid text, booleans and unsigned integer fields cannot silently become empty strings, false or absent values; credit attributes must be arrays of named rows with valid optional text. Missing/null optional fields keep historical defaults, and valid older relation-rule versions still trigger derived-link reconstruction. Both stores refuse malformed input without rewriting it or introducing a format migration.

Artist identity evidence follows the metadata records actually consumed by graph construction: ordinary files and non-CUE container records retain their own evidence, and every image member contributes its own unambiguous artist/identifier pairs. Physical CUE artist tags that do not create entities cannot merge unrelated artists. The existing homonym and contradictory-identifier guards remain unchanged; rebuilding the catalogue applies the corrected alias evidence without rewriting original tags.

Artist MBID enrichment requires one original credited name and one identifier before compilation-placeholder filtering. Various Artists/VA plus a real album artist remain ambiguous rather than assigning the sole ID to the surviving name. Native path/descriptor reads and JSON/SQLite graph controls retain unique names, compilations and original FLAC frames; a normal scan rebuilds existing identities from retained metadata.

Edition classification and diagnosis use each selected member’s codec, precision and channels rather than its shared container properties. Relation rule 6 rebuilds older inferred edition links on load without rescanning or changing the storage format. Track duplicate diagnostics use member artist/title metadata without container fallback. Recoverable-byte estimates exclude shared image/native selections, including album-level estimates; identifying a repeated member never makes its entire physical image disposable.

An album-level duplicate or edition diagnostic suppresses a track group only when each occurrence belongs to a different linked release. Repeated tracks within one release still receive their own tag-based suggestion.

Label rankings count distinct editions per label, matching label detail and the SQLite association index when an older catalogue retains repeated links. Known labels without linked editions remain in the CLI inventory with zero totals.

Tag-based duplicate-track diagnosis reuses the builder's preferred plural artist evidence and compares the complete credited set independently of order. Recognized analysis reports with parse, format-version or read failures appear in the scan report without preventing audio from being indexed.

For a tagged title and artist set with conflicting recording UUIDs, track diagnosis checks each identified recording and the unidentified tracks separately. The duration limit still applies within each group. Recoverable-byte estimates for track duplicates count each ordinary physical file once and reserve the largest copy. `doctor` validates the severity filter and pagination before reading the catalogue.

Matching acoustic fingerprints are reported as perceptual evidence, without asserting recording equality or estimating recoverable space. The CLI keeps the historical JSON type and the HTTP API keeps its existing issue kind.

The scan change list detects updated raw tags, stream properties and image selections, including an added, edited or removed APE CUE sheet when the audio file stamp remains unchanged. MP4 movie-header versions outside 0 and 1 and the undefined-duration markers leave the duration unknown. Reader revision 5 refreshes old MP4 metadata, including image members, on the next accessible scan.

Matroska and WebM scans admit textual tags and skip binary values, which previously appeared as hexadecimal text in catalogue fields such as artist. Reader revision 8 refreshes cached Matroska metadata, including audio members of disc images, on the next accessible scan.

The ADTS metadata probe preserves I/O errors while reading leading ID3 and access-unit headers. The scan reports a temporary read failure and retains the previous entry when available. Invalid or truncated framing remains a malformed-source error.

Temporarily unreadable CUE sheets report the read failure while retaining previous track references for the same precisely stamped APE source when no replacement sheet is available. Walked removal and confirmed invalid content still drop the old selection. Unix snapshot checks include inode status-change time, catching an in-place rewrite during reading even when its size and modification time are restored. Byte-based bitrate estimates use checked conversion and leave out-of-range values unknown.

APE CUE indexing checks the complete scan timestamp when available and verifies the opened source against the pathname after boundary extraction. A same-second APE rewrite cannot combine old tags with a new programme layout.

APE CUE indexing retains the source's plural-first artist credits when the sheet omits an album performer. Explicit album and track performers keep their priority. The next normal scan rebuilds accessible sheet metadata from retained source tags.

Exact conventional cover names take priority over prefixed variants during scans and direct folder lookup. Cached scans report a change when an exact name replaces the previous cover selection. The ordering among exact names and the deterministic tie-break within a rank remain in use.

A partial scan keeps cached folder covers only where the walk cannot check their presence. Retaining audio from one disc cannot restore a deleted cover from a readable sibling disc, and the change report reflects the updated release attachment. A file that disappears after the tag read has started follows the existing temporary-unavailability path. A later successful listing can still establish its removal.

Lyrics attachment follows independent walk evidence. A reachable replacement sidecar updates the attachment even when the audio is retained from cache. Confirmed removal clears it. An unreadable sidecar may retain its previous attachment until its presence can be checked, subject to the same exclusions as the scan.

Complete whole-file lyric lookup and timing hints can select a regular alternate LRC spelling when the preferred name is occupied by a non-regular entry. The catalogue-only reader reports an invalid retained entry. A live folder-cover check uses the default scan's regular-file rule. Album booklet discovery ignores hidden companions and resolves file exclusions written through a directory alias.

The album mixed-quality diagnostic also consumes selected-programme codecs/sample rates. A real ISO's FLAC and PCM members must produce the warning in both human and JSON CLI output; retained rate differences remain visible. Ordinary albums and homogeneous ISO/CUE/SACD programmes retain their existing results and physical report paths. This diagnostic needs no rescan because it reuses retained member facts.

Mixed-quality diagnosis compares trimmed codec names case-insensitively and ignores zero sample rates. Incomplete-album, mixed-quality and track-duplicate issues keep one path per physical source in track order. CLI paths and the HTTP file count reflect shared disc images even when several selected programmes are involved.

SACD missing-title and duplicate diagnostics read the selected entry from the cached track table. Two titled tracks on the same disc no longer match just because they share the disc title. Absence of track text is reported even when the disc is titled. The change applies to existing catalogues with a retained SACD track table.

Missing-album diagnostics follow actual catalogue membership, including SACDs grouped under a filename-derived edition title.

The unreadable-duration diagnostic uses absent timing evidence. A value rounded to zero milliseconds remains a known catalogue duration.

Cover completeness and missing-cover diagnostics share retained per-edition presence: member artwork belongs to its own internal album, while ordinary, sidecar and CUE evidence keep their established scopes. Missing-track/disc diagnostics read an ordinary image member's own declared totals. CUE retains physical APE totals, which are not copied into every programme tag record.

Cross-folder missing-disc diagnosis groups valid MusicBrainz edition UUIDs independently of title and artist spellings. A missing or malformed identifier uses the shared-title and known-album-artist fallback. Symbol-only titles retain literal identity. Conflicting valid identifiers remain separate even inside one release group. A missing-track warning lists the distinct physical sources on that disc. Discs are indexed once and diagnosis preserves catalogue and store bytes.

Release type comparisons and browsing categories share the edition's retained track evidence. Ordinary disc-image members supply their own tags, and CUE selections retain their shared source type. `doctor` and the CLI album source panel recognise all retained labels by complete name and compare a year-month with a full date at month precision. Positive and negative cases cover a sparse release, a disc image, a co-label with punctuation and a different month or day.

Source-to-source diagnostics group a uniquely resolved artist MBID alias with the local artist. They compare independent providers, use the common precision of artist start and end dates, and keep each track credit's complete name when checking for overlap. Track CSV and JSON tables report zero bitrate as unknown, as with zero sample rate, channel count or bit depth.

`check` verifies that the opened file still has the catalogue's size and modification timestamp before computing a persistent verdict. It uses stored subsecond precision when available. The final descriptor and pathname snapshot checks also catch changes observed during verification. A failed recheck clears the previous verdict while preserving independent conclusions.

Checksum batches publish only attempted verdicts to the conclusions store. The catalogue file and SQLite publication revision retain their current values. Older detached fingerprint evidence for unselected files stays available at its retained byte identity.

## Queries, private interchange and presentation

The CLI track history lists native and client-declared listens in one timestamp-ordered window for the local owner. Scrobbles retain their millisecond order and display a declaration label in place of duration or completion evidence.

CLI search CSV and M3U include personal note matches that resolve to tracks. The track window deduplicates all selected match sources before pagination. Notes on other entities or missing tracks remain searchable in the normal and JSON results.

The waiting-reference inventory resolves each distinct selected identity once and counts matching records in one pass per record type. CLI and authenticated clients retain the same owner scope, order and counts. Tag filtering selects the displayed identities while the totals include all records for those identities. A relationship, playlist or client queue counts once per affected identity, including repeated entries.

Personal entity and relation annotation edits retain their latest known timestamp when the system clock moves backwards. The shared collection import resolves stable-ID rename chains and swaps before falling back to owner-scoped names, independently of the order of collection rows. A name that remains held locally still blocks the corresponding rename.

Private ordered playlist edits also retain their latest update timestamp after a clock correction. An older imported copy cannot regain priority because of that correction.

Closed-vocabulary queries check literal symbol names as well as folded spellings. Negation does not bypass that check. Freezing an intelligent collection admits its referenced values with the same check as an ordinary query before taking the snapshot, including conditions nested in saved browsing filters.

Personal file loads check the existing byte limit and the pathname and descriptor snapshots around the read. A detected replacement or truncation cannot become input for note imports or personal-store mutations. CLI and API rules imports stage and flush both merged stores before either final rename. The final renames remain independent.

Album sorting keeps tracks from same-title releases together before comparing disc and track positions. Releases tied on the normalized title retain their order of first appearance in the selection.

The terminal track page follows the JSON rule for imported analysis: whole-file measurements belong to whole-file tracks. The album movement table reads the selected member's tags and includes grouping-only rows. Both detail commands validate pagination before resolving the requested title, including when a filter leaves no matching rows.

The CLI resolves accepted alternate references to the catalogue’s canonical target before editing personal data, as the connected personal API already does. An artist’s MusicBrainz reference updates the same annotation as the artist name. For both entry points, clearing the last field is refused if the same owner has conflicting retained content under an alternate reference that would otherwise reappear on reconciliation.

CLI recording, work and release-group detail lookups prefer an exact MusicBrainz identifier before title matches. The work page applies the same priority across local, source-only and parent-work candidates. Symbol-only titles are matched literally when there is no exact identifier. The HTTP `name` selector continues to report ambiguity if another entity has the identifier as its exact title.

Ambiguous recording titles list commands for their exact local or MusicBrainz references. Untagged performances with the same title remain individually reachable.

Album cards resolve release groups by catalogue ID in indexed pages, where a retained row's position can differ from its ID. Image-backed album cards use the selected audio member's format and tag fields for presentation and search. JSON and SQLite read the same retained member metadata.

Album completeness counts every declared track total, including totals on unnumbered tracks. Unnumbered tracks can occupy otherwise missing positions, so the diagnostic reports a lower bound when it cannot identify exact gaps.

An explicitly empty label list fails `tag --remove` before saving personal data. Omitting the list clears the labels attached to the target.

Text query values can start with a literal equals sign inside quotes. `title:"=Live"` remains a contains comparison through saved rules and the visual editor. `title:="=Live"` still requests equality, and textual CLI filters quote a leading equals sign.

Saved collection names made entirely of punctuation or symbols use their trimmed literal spelling for owner-scoped lookup, validation, replacement, import and removal. Names that have a normalized key retain their case- and accent-insensitive matching.

The CLI validates collection names against the same 256-byte limit as the personal API when saving a rule. Existing CLI selectors can still run or remove collections with longer legacy names. Collection edits retain the latest known update time if the system clock moves backwards, so importing an older snapshot cannot displace the edited rule.

Sample-rate buckets display the full stored hertz precision in kHz. Distinct rates such as 22,049 and 22,050 Hz retain distinct labels in human and JSON statistics. Zero rates are omitted. Blank codecs and zero lossy bitrates are reported as unknown, and decades sort numerically with undated releases last.

Query text comparisons use literal punctuation and symbols when normalization produces an empty key. A nonempty symbol predicate cannot turn into a match-all substring or equate different symbol-only titles. Whitespace-only contains terms select no tracks. The explicit empty quoted `All` condition retains its grammar.

CLI search uses the same literal substring matching for symbol-only queries in comments, lyric lines and local-owner notes. Regular words retain case- and accent-insensitive matching, and note search preserves the saved personal data.

CLI and HTTP comment searches consider every comment value on the selected audio. Each track contributes its first matching value, with the same comment scope as the `comment:` field.

The writing and production rankings count edition-level credits across that edition's tracks. A matching track-level credit for the same person never increases the count twice.

CLI name search uses retained artist aliases when ranking hits. Multiple matching aliases still produce one result under the canonical catalogue name.

An exact MusicBrainz identifier also finds local catalogue entries. Canonical recording search compares local path references literally, retaining case-distinct file names. Track-only search exports run without loading the external source store. Continuations for source-only results keep full shell-quoted identifiers.

The relationship inventory uses literal substring matching when a name filter consists only of punctuation or symbols. A blank filter still lists the inventory, and edge ID prefixes keep their existing matching rules.

Waiting references match a requested private label with the same exact comparison as the notes and relationship listings. Symbol-only labels stay distinct, and lettered labels retain their case- and accent-insensitive lookup.

Sourced parent works also accept literal punctuation-only searches. Source comparisons keep symbol-only scalar values and set entries distinct, report competing symbolic edition labels, and treat empty values as missing evidence. The human `doctor` report lists files without a supported checksum separately from files awaiting an integrity verdict.

`track --lyrics --json` returns the same local lyric selection as the terminal view with line timings when available. CSV and M3U refuse the option before creating or replacing an output file.

CLI windows/options are validated before empty-result returns or cached fast paths. JSON/CSV/M3U selections apply the requested window exactly once, and empty machine output stays machine-readable. Valueless flags reject inline values (`--yes=false` is not confirmation); incompatible actions/formats and extra positional arguments are refused. `--output` without a usable format cannot silently succeed.

An explicit catalogue sort orders selected track IDs by construction ordinal before applying its direction and pagination. Reversed saved browse selections do not reverse the meaning of catalog/catalog-. Omitting the sort retains the saved order; other keys preserve equal-value input order and repeated Core occurrences remain present.

An explicit album sort places both absent and zero disc numbers on disc one before comparing track positions. Ascending and descending views use the same positions and leave stored disc tags intact.

Catalogue construction applies the same first-disc rule when establishing edition track order. A normal scan repairs existing edition order in detail pages, playlists and playback. Album inventory year sorts place undated editions last in each direction before pagination.

CLI album, artist, facet and release-group pages treat a retained legacy year of zero as unknown. Track detail JSON emits null for that year, chronological artist and facet pages sort it with other undated editions before paging, and album detail derives a dated line-up only for a known year. Stored catalogue values remain available to structural exports.

Export and positional-backup guards reserve unresolved ASCII case aliases of private stores/locks before any mutation or parent creation. At the first differing component, only two NotFound prefixes qualify as an ambiguous future name; observed existing names keep their platform comparison. A new USER.JSON must not become an absent user.json on a case-insensitive volume.

Explicit file exports, positional backups and copy plans share the same reserved paths. The guard checks parent components as well as final paths, so an output cannot occupy a future store as a directory. It also reserves numbered schema-1 SQLite snapshots in the data directory. A copy with a colliding companion refuses before any final output, even during preview or with replacement selected.

A dangling store link keeps its missing target reserved. Structural catalogue exports can still write elsewhere when the independent conclusions target is unavailable.

CLI and HTTP graph exports share one read of each independent layer and refuse dangling store links. Genuinely absent layers still use their documented empty or legacy defaults.

Explicit exports, positional backups and copy admission reserve the EAC observation directory and its descendants. Report imports read a shared path only once when explicitly named and discovered through overlapping folders. Explicit format validation still applies to that path.

Explicit exports reuse protected atomic writes. Unix reports start with owner-only permissions and retain their existing permissions on replacement. Exports and positional backups reserve the managed photograph directory and its descendants. During restoration, a selected SQLite file with an unreadable header and pending recovery files refuses the archive before changing the current integrity references or any other store.

Restore publishes a held catalogue before its integrity references, preserving the previous references if a WAL reader blocks replacement. A JSON migration rejects orphaned SQLite recovery files before materializing legacy inline conclusions. Backup reads use the shared file snapshot comparison, including Unix status-change time, to detect in-place archive rewrites even when length and modification time match.

Backup marks the catalogue unreadable when the SQLite database is missing or has an unreadable header and recovery files remain. Restore preflight refuses an included catalogue under the same conditions. The legacy JSON and journal are preserved, and other stores can still be restored independently.

The CLI runs the shared restore preflight before asking for confirmation. Known conflicts with SQLite recovery, photo destinations and retained parental data surface during the preview. The data is validated again before publication.

The CLI restore summary lists watched paths unavailable as directories, including a former mount point now occupied by a regular file.

Installation and account backups validate the pixels of managed physical-collection photos at capture. Damaged originals cause an error before a replacement archive can be published.

Catalogue saves prepare the new JSON or SQLite file before changing independent conclusions, so a failed staging write or a blocked SQLite WAL replacement retains the conclusions already on disk. Conclusions still publish before the final catalogue rename. Sidecars use a short independent temporary name and are flushed before no-replace publication. Backup photo reads verify the pathname and descriptor snapshots around the read. Export and backup destinations validate existing ancestors before accepting a raw `..` component.

Portable integrity parts pass the same 64 MiB serialization check as the persistent store. A refused part is reported before restoration and preserves current references independently of the catalogue. Backup staging requires an existing parent directory and never recreates a missing one.

Orphaned SQLite recovery files keep ordinary catalogue operations from using the legacy JSON snapshot. JSON-to-SQLite migration stages the database before extracting independent conclusions, and a failed preparation leaves the inline evidence in the original JSON. Sources and rules imports check their file snapshots around a length-bounded read and refuse detected changes before merging.

Legacy JSON and SQLite catalogue readers refuse repeated object keys, including in SQLite headers and row metadata read through indexed pages. A later field cannot silently replace an earlier value.

Schema-1 upgrades skip occupied snapshot names, including dangling links. SQLite preparation checks all artist and composer facet objects alongside the base and reference indexes. It rebuilds incomplete facet tables and dependent artist genres together, keeping the catalogue revision. Restore preflight and automatic rollback recovery preserve pending recovery pages when the main file lacks the Aède application identifier.

The shared CLI CSV separator parser refuses quote, CR and LF before report publication or notes relinking. Cell text, quoting and valid comma/semicolon/tab/custom separators remain unchanged. Genre album pages use the catalogue's direct-edition/track union, retaining valid empty editions while track exports keep their actual track-only selection.

The unfiltered albums inventory retains valid empty editions before sorting and pagination, in human and machine output. Selection filters retain their established fold over matching tracks; presentation/window options alone cannot turn the inventory into a track-only projection.

Unquoted apostrophes inside names are literal in CLI and shared queries. A single quote at the start of a value still delimits it, and adjacent quoted segments continue to round-trip through the rule editor. Exact text comparisons require a value.

Catalogue table exports leave `lossless` empty in CSV and null in JSON when audio properties cannot establish it. An empty edition never advertises lossless audio.

Raw album and track tables group genre links and primary credits once per export. They list each related identity once in recorded order and keep the requested row order and repeated track occurrences. Technical columns borrow selected CUE and disc-image member properties. Physical file sizes and integrity continue to describe the backing files.

Album exports and CLI detail summaries share Core’s present-disc count: missing/zero positions count as disc one, distinct positive positions count once and gaps do not invent media. Raw disc tags, ordering and other export columns remain unchanged. Missing-track/disc diagnoses use the same zero/absent-to-one interpretation for local track grouping, present discs and sibling-folder evidence. Positive gaps remain visible without inventing a disc zero or rewriting retained numbering.

Literal filters preserve punctuation and quote semantics. Runnable continuation commands remain complete, shell-quoted and untruncated; terminal display width/control escaping stays separate from machine exports. Aggregate totals saturate rather than wrapping. Album integrity summaries distinguish partial/no-check evidence from verified intact results.

Copyable CLI commands preserve tabs, line breaks and terminal control characters in catalogued paths through shell quoting. Recording lookup gives priority to exact external identifiers and recognised local references, then falls back to title matching even when the title starts with `local:`. Human and JSON note searches paginate the same rows, including notes awaiting a matching catalog entry. JSON carries the saved reference and a null catalog ID for those notes.

Singular HTTP selectors use the same literal title and facet matching as catalogue navigation when a nonblank input folds to punctuation or symbols. Ambiguous titles still require a stable reference. Indexed artist searches keep catalogue filing names and aliases alongside administrator-entered names and aliases, with one comparison per alias and pagination after filtering.

Raw JSON tables admit integer cells before fractional numeric conversion, retaining exact unsigned 64-bit quantities even when exact source measures add up beyond `2^53` or saturate at `u64::MAX`. JSON and CSV keep the same raw quantities; empty cells, booleans, fractional values and literal text retain their existing types. Actual JSON/SQLite CLI album listings preserve exact totals through windows and stdout/file publication without rewriting independent stores. Structural catalogue persistence and query evaluation retain their existing contracts.

Quoted-empty query conditions retain explicit All semantics inside boolean groups and negation. The visual rule codec preserves all nodes within ordinary and browse conditions; direct queries, JSON/CSV exports and saved collections share the same selection. Empty groups, missing boolean operands and fields lacking a value, such as `title:""`, retain their refusals. Existing rule, depth and field-validation budgets are unchanged; evaluation preserves retained catalogue and personal bytes.

The closed vocabulary for role text includes retained local relationship names (`credited_as`) already consumed by query evaluation. These names do not become global artist aliases. Known people absent from a requested role remain empty selections; unknown names and explicit identifier comparisons retain their existing admission.

General artist conditions and literal track search also match the printed wording of a local edition credit, with the same scope as the credit itself. Added criteria in saved browsing rules share direct query vocabulary validation, so an unknown field value under a negation cannot be reported as a successful CLI collection selection.

New and replaced CLI collection rules use the shared smart-rule admission, including the 8192-byte budget and nonblank input. Previously retained definitions remain readable, and the explicit quoted-empty All condition remains available.

The CLI artist inventory includes credits from both the matching tracks and their editions, with or without a role selector. A recognised role absent from the catalogue returns an empty inventory, including an empty JSON array or a CSV header with no rows.

Human inspection, detail/list pages, statistics and extraction previews literalize external text before applying trusted application styles, including metadata that contains otherwise supported SGR sequences. The style-aware table/color renderer keeps its internal contract; source text cannot become application colour or disappear under `NO_COLOR`. Human shared formatters retain the unplayed marker's colour, while JSON/CSV and stored values keep their original bytes.

Cached integrity, decode and shared failure tables use the same literal boundary for external paths/reasons. The human decode report prints its heading, while structured paths/messages and legitimate verdict publication remain unchanged.

The container report checks present file metadata before displaying a retained verdict. A missing or changed source is unverified in that report, with historical results preserved when no checksum read was attempted. Full decoding checks the catalogued size and modification time before decoding, so a replacement before the job begins cannot receive the old selection's verdict. Artist initial suggestions require identical final words and consistent abbreviation in one direction.

Scan change/unreadable-path tables, playlist previews and copy-renaming previews also literalize external paths/reasons before styling or shortening. Real CLI regressions exercise added, changed, removed and unreadable scan paths, portable copy names and playlist destinations under NO_COLOR and delegated colour modes. Preview reads retain source/store bytes and structured scan reports keep their original path text. Native control-character filename witnesses run on Unix, where those names are representable.

Playlist previews report missing folders and non-regular destinations as failures while still listing writable candidates. Publication leaves independent destinations usable and rechecks the parent before staging. The shared CLI and API discography planner excludes any catalogued album folder even when that album belongs to another artist or falls outside the current scope.

Scan change reports include a newly attached, removed or newly selected album cover path even when every affected audio file reuses cached metadata. Each physical file is reported once, including sources shared by multiple tracks.

The live folder-cover check ignores dot-prefixed image names, as the default scan does. Hidden companions such as AppleDouble files remain untouched and do not block extraction of a visible cover. Direct local lyrics reads accept different case spellings of the `.lrc` extension, preferring the lowercase name and then scan path order. The shared LRC parser keeps the last valid offset when a later header is malformed.

Exact `ref:=` selection compares the full stable track token literally, including case, punctuation and image-member coordinates, as `EntityRef::resolve` does. Textual `ref:` searches and normalized title/name comparisons retain their existing semantics. Boolean composition, sorting and pagination cannot widen an exact reference into a neighboring source.

Fractional duration boundaries shift decimal units before float conversion, so 1.001 seconds retains its 1001-ms endpoint across equality, ordering and inclusive ranges. Fractional millisecond bounds and scientific notation keep their existing admission. Minute/second input converts its fractional seconds separately; query-editor output moves the decimal point without another floating division, preserving rule round trips and readable seconds. Core and real CLI JSON/SQLite cases retain sorting, windows and source/store bytes.

Numeric equality compares the admitted boundary directly, like an inclusive point range and the paired ordering comparisons. A tiny positive finite bound cannot select a known zero through an absolute epsilon. Unknown properties remain absent from comparisons; boolean composition, exports and pagination retain the same selection through built, JSON and SQLite catalogues.

Track year comparisons and sorts use the same known-year rule as the album inventory. A retained year of zero is undated and sorts after dated tracks in either direction.

Saved artist alphabet filters use the normalized SQLite filing key, including administrator names with leading articles or punctuation. Composer browsing collections search composers attached to works and recordings. The indexed composer view also searches aliases of its selected composers, including literal punctuation-only aliases.

The catalogue JSON codec retains exact unsigned integer values beyond the contiguous range of a double, both in legacy JSON files and in SQLite row payloads. SQLite's `INTEGER` projections and source discography timestamps retain signed 64-bit bounds. File-size rules compare exact byte counts against decimal bounds, including fractional and scientific notation, and preserve the original bound through the visual editor. Size and duration sorts use stored integers. The `lossless` flag and raw technical properties agree when the selected codec is unknown, and `lossless:false` still means the negation of the flag.

Explicit country sorting shares the other listings' ascending/descending rules and alphabetical tie breaking before pagination. The default largest-artist-count-first order remains unchanged.

Explicit CLI catalogue sorts compute each row's measures once for comparison. Equal measures use the same name tie-break in both directions before pagination.

Genre, label and country bar charts use the largest count in the complete listing as their scale. Reordering and pagination leave the scale unchanged.

Raw track and album tables use the selected programme's codec, sample rate, precision and channels, including image members. Physical paths, byte counts and integrity remain attached to their source files; album byte totals count each shared container once. JSON and CSV consume the same rows.

Track queries read codec, container, losslessness and numeric audio fields directly from the selected programme. `size` compares the selected image member's length when available. `albumartist` includes local co-credits on ordinary editions with a primary album artist. An absent primary identity keeps the usual compilation or unknown-artist behavior. `work` and `movement` read every retained value of the selected programme's matching tags.

Human album, artist and release-group tables follow the same selected-programme quality contract. Shared album-format summaries retain mixed member codecs rather than displaying the physical image format; artist track rows keep physical byte counts alongside the selected audio quality.

Genre rankings, completeness and CLI tables use the same direct-track/edition-membership union as queries. A borrowed per-link expansion visits each assertion once and expands edition membership directly, without rescanning all assertions per genre. Duplicate track memberships count once; empty editions and other entity kinds add no implied tracks.

CLI statistics report physical audio files and track placements separately. Album-artist totals include local co-credits and the primary album-artist fallback. The rankings project local recording credits onto their placements and local work credits onto the placements of their recordings. Writers and producers count once per track across the applicable credit levels. The performer ranking admits track and recording credits. Engineering and mixing appear in the role breakdown. `artists --role` measures only the selected credits, expanding edition, recording and work placements before calculating counts, durations and physical bytes.

`artists --query` uses that same credit-to-track projection when selecting artists. A role filter requires the projected credit itself to carry the requested role. The artist tables on genre and label pages include performing credits on tracks and recordings. Each artist counts once per selected track.

Root summaries count every retained physical source in byte totals, including files without track placements. Individual rows deduplicate image-backed sources per folder; whole-catalogue totals count them once even for overlapping roots. The unwatched row also covers retained files with no tracks.

The CLI catalogue weight includes recovery and shared-memory files when SQLite is selected. Pending recovery files retain the SQLite selection when the main database is missing, so normal statistics require recovery before reading the catalogue.

Personal listing/removal/relink/merge/exclusion operations retain their owner namespace, including through accepted aliases. Notes preserve trailing newlines and explicit append/source semantics; rules imports reject unrelated media/preference tables. Raw personal imports use the same bounded loader as ordinary stores. Backup parts remain independently recoverable when conclusions or optional stores are unreadable. See [account isolation](account-isolation.md).

`note --file` admits ordinary files before opening them and follows links to ordinary files. Both explicit file input and piped standard input are capped at the existing 64 MiB personal-store budget before writing a note. Excess input leaves the previous note intact.

M0.5 saved collections validate supplied non-null creation/update dates before legacy defaults or identity migration. Invalid dates cannot become zero through protected load/save or personal/rules imports. Missing/null legacy dates, explicit zeros, valid dated merges and other owners retain their existing behavior across supported personal versions and both catalogue stores.

CLI sources/rules imports use the shared ordinary-source admission before reading their JSON inputs. Static FIFOs/devices/directories cannot block while the data writer is held; ordinary links and valid documents retain their format/merge behavior. Owned child/deadline regressions reap blocked baseline imports before checking writer release and original store/audio bytes. This is static admission, not confinement against concurrent path replacement.

Entity and relationship annotation admission reuses the stored-field guard before reading notes, string-only tags and dates, plus entity favourites/ratings and optional relationship source IDs. Supplied non-null malformed fields cannot become defaults that overwrite existing private data on the next save/import. Legacy missing/null defaults, valid zero dates, existing rating clamping and unknown additions remain compatible; the storage version is unchanged. Read/modify/save and real CLI notes/rules imports cover all supported personal versions and JSON/SQLite catalogue selection, including independent refusals, valid merges and other-owner preservation.

Set-aside release identifiers and artist filing spellings use the same supplied-field validation. A malformed non-null value refuses personal-store and rules admission before the row can disappear on a later write. Older incomplete fields retain their legacy behavior.

Complete personal imports reconcile incoming references before merging, using the existing evidence/unicity rules and the union of incoming/local owner-scoped undone track references as inference vetoes. They do not replay audit events or alter ordinary reconciliation's conflict guards. Repeated imports after a demonstrated move keep one note/event/counter; canonical timestamp precedence, other owners and ambiguous waiting references remain intact. Real scan/export/import/waiting commands qualify JSON and SQLite with source/store preservation.

Personal admission checks both incoming JSON and its normalized persistent representation against the existing 64 MiB byte budget. Legacy ownership/timestamp/table defaults count toward the latter without changing their values or the format version. An unpersistable nested personal document is an independently unreadable backup part before restoration starts; other supported parts can restore while current personal and absent stores stay untouched. Under-budget legacy versions remain load/save compatible.

Album/bulk omissions index the first exact Track annotation for the requested owner before checking album_hidden, matching private reads and queries. Later retained duplicates cannot override that decision. Other owners/aliases, explicit-row playback, selection order and repetitions retain their rules; no saved evidence is merged or deleted.

Native plays and cumulative counters reuse scalar admission before legacy defaults or completed-count recovery. Supplied non-null dates/durations/counts and completion markers cannot become silent zero/false evidence through protected rewriting or complete imports. Flat relink snapshots and event rows are admitted as a complete fallible sequence; malformed records cannot disappear with their undo/veto evidence. Optional origin/undo integer guards retain legacy origin fallback and zero dates. Protected read/save cases cover all supported personal versions; actual JSON/SQLite CLI imports qualify refusals, valid idempotent history merges, retained inputs, other owners and an actual valid undo.

Personal history imports reserve exact visit occurrences, including their optional consumed position. Remaining visits with the same owner, track, time, duration and completion can pair when one side lacks a position. Two visits with different known positions remain separate. Reimporting a known positioned visit cannot assign its position to a different legacy occurrence. A compatible legacy visit can still acquire supplemental position evidence without increasing play counts.

Undoing a retained native visit preserves any strictly newer last-listened timestamp in that owner's track counter. An imported aggregate can supply this newer timestamp without its corresponding visit being present in the retained log.

Native plays and cumulative counts require a readable, nonempty track reference. Missing or wrong-kind references refuse personal-store reads and imports instead of losing rows or attaching native listens to another entity kind. Valid references remain readable while their tracks are absent from the catalogue.

Malformed track relocation evidence fails personal-store and import admission. A supplied fingerprint, stream property or identifying tag cannot be discarded before an automatic match. Missing or null optional values remain compatible with older documents. Identical rows for the same path are read once. Conflicting rows refuse the document before reconciliation can choose one by row order.

History-removal preflight and domain deletion share one read-only owner-scoped count of native plays, client scrobbles, radio/podcast/video visits and per-track counters. External-only imports require confirmation and can be cleared; the announced scope agrees with the result. Other owners, annotations, durable external totals and retry evidence retain their separate lifetime.

Restore previews align all seven store files with their actual destinations and describe the managed photograph collection separately. The integrity part is admitted and shown even when it is the only supported held part. File-target preflight remains separate from managed-photo validation; the archive and absent stores stay intact.

## Retained analyses

Required file paths in the catalogue, relocation evidence, retained analyses and current conclusions must be nonempty and contain no NUL character. The original spelling of valid paths is preserved, including Windows and network paths.

Independent integrity conclusions and known legacy inline verdicts validate supplied non-null `method` and `detail` text and unsigned `checked_at` dates. A malformed inline verdict prevents SQLite migration before either destination is published. Missing or null provenance, explicit zero dates and unknown extra fields remain compatible. Unknown inline verdict states still load as absent evidence.

The CLI album integrity summary counts each physical file once for native verdicts and imported analyses. Imported MD5 success requires an explicit `Match` on current bytes. Incomplete comparison coverage shows the total file count, even when every file has an analysis.

The album summary and `doctor` select the latest applicable report per physical path and source from retained analyses. Obsolete results and reports for older file revisions cannot overrule the applicable result. The album summary can still report stale evidence when no current result exists. Both reads preserve every stored report.

Attachment and convergence preserve exact source/date identity, prefer applicable current-byte evidence over stale exact paths and keep the newest valid dated result. Incremental/full scanning must not duplicate waiting and attached rows. Unknown source fields and original timestamps survive reuse/export. Imported numeric fields are range-checked rather than narrowed with wrapping casts; malformed supplied fields are refused rather than replaced by defaults. See [M2 analysis/publication](m2-server-review.md#analysis-and-derived-file-publication).

FlacCompagnon report admission validates supplied file identity fields. Size and modification-time integer tokens retain their exact 64-bit values. A malformed digest cannot become absence and enable name-based reattachment. Hexadecimal case is ignored during whole-file matching while original evidence remains stored. A candidate that changes during hashing is left unresolved. Bounded automatic recognition looks for the report format at the top level, even when the recognized report is truncated later.

A waiting report with a newly unique file match can supersede applicable exact-path evidence only with a strictly newer known date. The current-date index retains the maximum date and an unknown-date veto across exact legacy duplicates. Stale rows and independent sources stay separate; the existing relocation, dated deduplication and conclusions publication preserve source data and measurement times through normal/full JSON/SQLite scans.

Reconciliation consolidates only the path and source groups that receive a relocated result. Unrelated legacy rows retain their measurements. The source-entry projection preserves unsigned integers above `2^53` through report import, conclusion storage and download. Scoped analysis exports refuse data-image and CUE selections when the only evidence describes the whole physical file, matching the existing SACD and track-presentation policy.

Import and analysis-cache reuse read raw report text and its fallback date from the same open regular-file descriptor. Atomic pathname replacement cannot attach a newer file's date to an older payload; in-place size/date changes during the bounded read are refused. Upstream parsing retains exact numbers and unknown fields.

Report reads compare the open file's full snapshot before and after the bounded read. Unix status-change time detects in-place edits that preserve both length and modification time. A non-text, non-null analysis error is refused during import so a malformed failing entry cannot become a successful result.

Direct report imports and catalogue reconciliation retry whole-file MD5 matching when the recorded path now points to a different file with a different stamp. An unchanged exact match keeps priority, and duplicate matches stay ambiguous. Legacy name-and-size fallback still requires the recorded path to be absent.

On-disk analysis reports use FlacCompagnon's 64 MiB read limit. Moved-file MD5 matches verify the size and catalogue timestamp on the same descriptor used for hashing. A byte-identical copy with a stale timestamp still keeps a match ambiguous. CLI and administrator imports, forgetting and acoustic analysis use analysis-only publication. The scoped administrator upload stages the conclusions before copying a report into the library and publishes them after a successful copy. An empty import leaves retained evidence and the JSON or SQLite graph untouched.

A directory import counts unrelated valid JSON separately from FlacCompagnon reports. Explicit files and recognizable reports still require successful parsing before any conclusions are published.

Import summaries and stored/pending analysis tables literalize external folder and source/tool names before application styling. Embedded colour escapes remain visible with colour enabled or disabled, while exact source filtering still uses the original stored text. Report files, measurements and independent catalogue/conclusions/private/source stores retain their original data.

## Copy and conversion

A generated folder playlist uses the shared snapshot-aware byte check for an unchanged destination. Its private replacement is synced before publication, and staging requires the existing album or artist folder. Original SACD DFF extraction rechecks the source descriptor and pathname after syncing the output, before the caller can publish it.

The available-space preflight reads POSIX `df` capacity columns without assuming the filesystem name is a single word. Shares with spaces retain their reported space, negative availability counts as zero, and unrepresentable capacity returns no estimate.

Artist playlist destinations are inferred from the complete catalogue. A scoped publication updates a shared destination only when all of its contributing releases are selected. Its chronological track order places undated releases after known years, including legacy zero-year rows.

The copy command refuses a selection with no transferable audio before reporting a preview or creating a selection playlist. Catalogue tracks outside watched folders are reported once per source alongside an otherwise transferable selection. Their old folders are excluded before companion discovery.

Companion discovery skips names beginning with a dot before following the one-level folder walk. Ordinary files and visible companion folders remain available to both `--extras images` and `--extras all`.

Companion discovery also skips catalogue exclusions before enumerating each folder. Physical exclusions apply when a selected album was catalogued through a directory alias; neighboring folders with a similar name remain eligible.

A requested companion with a non-UTF-8 path fails copy planning before the path can alias another file containing a literal replacement character. The CLI reports the native spelling with escapes.

PCM-to-WAV planning checks the source precision against the encoder before admitting the conversion. It uses the selected encoder's sample width, the known clock, channels and duration before the free-space check. A small compressed source can expand to the full PCM size. The existing estimate remains available when the catalogue lacks the clock, channels or duration.

Lossy conversion planning uses the encoded input size as a fallback estimate when the catalogue has no duration or the duration rounds down to zero. A known positive duration continues to use the target bitrate estimate.

Local embedded-art extraction retains every per-picture outcome. Successful extras on either side of a refused image are counted and announced, each refusal is reported, and existing images are neither replaced nor recounted on retry. Original audio and catalogue/conclusions/private/source stores remain unchanged; a completed batch keeps its existing per-item error exit policy.

Copy-worker failure tables literalize external source paths and reasons at their presentation boundary, retaining application styles and the established nonzero failure exit. Real copy refusals under NO_COLOR and delegated colour modes preserve original audio, mismatching destinations and all independent stores.

Planning protects originals, detects source/destination aliases and portable collisions, and preserves intentional selected M3U order. Playlist parsing retains legitimate native whitespace/colon filenames without reinterpreting external URI entries as selected local files. Shared-library entry counts, catalogue resolution and CLI playback use the same line separation: initial filename whitespace is preserved, and only a first-column `#` starts a comment. Reading or remapping strips at most one initial encoding BOM; subsequent BOM characters belong to the first filename. Generated and remapped relative paths beginning with a literal BOM character use an explicit `./` prefix, so a simple playlist's first filename cannot lose that character as an encoding mark. Reserved Windows names and trailing dot/space rules are rechecked after Unicode shortening.

Catalogue-only M3U resolution retains literal tab characters, matching the generated playlist and shared document reader. Both dialects preserve repeated occurrences, initial tabs and tabs within names, without opening entry paths. Other controls are refused in selected output paths and replaced with spaces in generated metadata and copied companion comments. Portable copy names replace all control characters with underscores. URI entries remain refused by catalogue resolution.

M0.6 known-relative playlist outputs protect native names resembling Windows absolute spellings with `./`. The shared absolute-path recognition still admits foreign Windows, UNC and verbatim sources; absolute exports keep their original spelling. Generated album/artist entries and copied companion output preserve selected occurrences, including repeated tracks and adapted/raw names. Existing ambiguous playlists can be regenerated; source names and media are unchanged.

On Windows, CLI playback and catalogue selection reject M3U entries such as `C:track.flac`, whose meaning depends on the drive's working directory. Native absolute and ordinary relative paths retain their existing handling. The same spelling remains a literal filename on Unix.

Companion remapping requires an ASCII letter for a Windows drive path. Unix relative entries such as `1:/01.flac` and their repeated occurrences resolve against the companion's parent.

Companion playlist remapping gives exact Windows path spellings priority. A case-insensitive lookup is used only when it names one selected source. Ambiguous entries are counted as omitted, so case-distinct files keep their own outputs.

Ordinary and verbatim Windows source spellings can match when a Unicode component exceeds the portable output budget in UTF-8 bytes. Characters, trailing punctuation and device names that would change the spelling still prevent fallback to an ordinary alias.

Windows parent components in companion playlists cannot remove the drive or UNC share from the path used for remapping. Root-relative entries use the playlist's drive or share, including verbatim UNC paths. Drive-relative entries that depend on the working directory are omitted.

Selection playlist preparation indexes the copy plan by source identity once. Requests with many tracks avoid a full plan walk per entry, while retaining the first planned destination and repeated occurrences in selection order.

Portable device-name adaptation includes the Windows COM/LPT Latin-1 superscript digits 1–3. The same reserved vocabulary applies before every extension and after Unicode shortening. Near names, other digits, byte limits and idempotence keep their rules; a real safe-copy/M3U regression retains original source/store bytes while referring to the adapted outputs. Native Windows filesystem acceptance remains separate.

Copy overlap admission compares the canonical destination with both retained watched-root spellings and their current canonical locations, in both ancestry directions. A root moved behind a completed directory symlink cannot permit a copy back into the physical library; unavailable roots retain lexical protection without forbidding a genuinely external copy. Real CLI JSON/SQLite cases retain source and store bytes. This does not claim protection against concurrent ancestor replacement or native Windows link acceptance.

Directory placements are keyed by actual source ancestry rather than generated output names. Image-member placement uses a virtual hierarchy with the physical image pathname, never an opaque public source token. Different images and a real `<image>.files` directory stay separate while sharing their genuine parent directories. Output paths retain portable separators, including for conversions; Windows verbatim source spelling and public selection identities remain unchanged. These catalogue/plan tests cover native path spellings without claiming native Windows filesystem acceptance.

Direct CLI playback and copy companion remapping share a regular-file UTF-8 reader capped at 16 MiB. It checks the pathname and descriptor snapshots around its bounded read and refuses a detected replacement or truncation before consuming the entries. Playlist entry paths never trigger network access during remapping.

The shared M3U reader also detects in-place edits with a restored modification time on Unix. Batch admission charges the inspected file size before opening it and uses that same snapshot to bound the read, including content that later fails validation. On Windows, catalogue-only resolution can match ordinary and verbatim drive or UNC paths when the alias preserves every component and identifies one track. Exact catalogue paths retain priority.

Generated/remapped playlist resume and read-back verification compare planned bytes through a shared Core fixed-buffer reader. Different lengths refuse comparison without loading the destination; equal-length reads require equality through EOF and propagate errors. A stale large output cannot force an allocation proportional to its size. Publication, replacement and source/store preservation rules stay unchanged.

Playlist preparation applies all remapped paths and sizes after every selected playlist has validated. An unreadable companion or unrepresentable selected path leaves the original copy plan available for retry.

Companion M3U remapping skips whitespace-only lines without increasing the omitted-entry count or detaching metadata from the next track. A path with leading whitespace retains its literal spelling when resolving the source.

Companion M3U remapping omits `file:/` URIs before normalizing paths. The `./` prefix preserves explicitly relative native names, including a folder named `file:`. Playlist readers and writers recognize the scheme regardless of ASCII letter case.

Generated relative M3U entries also use `./` for native names beginning with a Windows drive prefix or backslash. Absolute catalogue paths retain their original spelling.

Plain copy resume compares the existing destination size against the current regular source. A stale cached size cannot qualify an older copy as complete. A pending write with a stale size requests a scan and preserves the destination. Exact `--verify-existing` checks retain their byte comparison.

Plain and image-member copy verification require every expected byte, so matching short reads cannot count as a verified copy.

Successful byte comparisons also recheck the descriptor and pathname snapshots of the files they compared. An observed rewrite during the read cannot qualify an older byte sequence as a verified output.

Ordinary copy and standalone conversion confirm the source snapshot before publishing. A detected source change leaves the existing destination intact. Conversion estimates calculate the full scaled byte count before saturation.

Resuming image-member or SACD output validates the current source selection before skipping an existing destination. The unconverted SACD path compares the destination with the DFF size derived from that source.

An originally empty plain file, such as a log, can resume against an empty destination. An empty source with a recorded nonzero size still requires a scan.

Resume probes FFmpeg only when an encode is required; verification/replacement/new outputs retain their stricter tool admission. Ogg stream tags remain mapped and unsupported precision loss is refused rather than silently turning 32-bit or floating audio into lower-depth integer output. Encoder stdout is discarded and stderr fully drained with a 4,096-byte retained tail; interrupted reads retry, failed readers terminate/reap children, and failed outputs never replace the prior destination. [Copy documentation](../copying.md) retains operation-level rules.

Verification accepts valid integer or floating PCM programmes shorter than one millisecond only after bounded native decoding finds real frames. A rounded zero duration cannot verify a source measured at more than one millisecond. A FLAC with a positive declared duration must also contain a decodable audio block, so retained STREAMINFO alone cannot verify a truncated export.

## Resource measurements


### Diagnostic graph traversal

Duplicate/other-edition diagnostics previously traversed every relation once per release. They now traverse release-to-release edges once, retaining pair deduplication and the same diagnostics. The repository example can be run with:

```sh
cargo run --offline -p aede-core --release --example doctor_bench
```

Before/after measurement compiled the same harness with `rustc --edition=2024 -C opt-level=3 -C lto=thin`, linking the respective existing release `aede-core` artifacts. This is a matched harness comparison, not a claim to rebuild both full workspaces with independently verified identical compiler flags. It uses the same in-memory synthetic graph and five timed diagnostic runs per size. Construction is outside the timed region; each result is checked empty, with one artist, one track per distinct album and eight relations per album (8,000, 16,000 and 32,000 observed edges). Median times on this Mac:

| Albums | Before | After |
| ---: | ---: | ---: |
| 1,000 | 12.373 ms | 2.502 ms |
| 2,000 | 44.559 ms | 4.925 ms |
| 4,000 | 167.560 ms | 10.613 ms |

The 4,000-album probe improves about 15.8×. This measures that diagnostic workload, not whole-app startup, large real-library memory or target-NAS acceptance.

### Playlist comparison memory

The optional macOS probe runs the real CLI against a matching selection playlist, then a stale sparse 64 MiB destination while the planned text contains 48 bytes:

```sh
python3 tools/copy-playlist-memory-probe.py --binary "${CARGO_TARGET_DIR:-target}/debug/aede"
```

| Build | Matching destination peak RSS (bytes) | Stale destination peak RSS (bytes) |
| --- | ---: | ---: |
| Before | 21987328 | 89358336 |
| After | 22249472 | 22200320 |

Each cell is one `/usr/bin/time -l` sample in the CLI debug/test profile on this Mac, with the same fixture and command. Setup is outside the measurement; CLI startup and copy planning are included. The probe checks that the mismatching destination retains its 64 MiB length and that original audio/store bytes remain unchanged, and asserts less than 24 MiB of additional peak RSS relative to the matching control. The ordinary copy regressions separately verify destination bytes on refusal and replacement. The corrected difference is measurement noise rather than a negative allocation. This qualifies the stale-output regression, not arbitrary library sizes, release throughput or other native platforms.

### Verbose encoder output

The same confined 32 MiB-output probe measured maximum process RSS of 76,840,960 bytes before and 7,274,496 bytes after; elapsed times were 0.78 and 0.76 seconds. Measurement used `/usr/bin/time -l` on the `aede-core` unit-test binary in test/debug profile, running only `copy::transcode::tests::excessive_encoder_diagnostics_are_drained_and_bounded_without_publishing_output` with `--exact` and `--nocapture`. The binary was rebuilt with the same Cargo command/profile for each version; each version had one instrumented run. This calls the real `copy::transcode::convert` API with the fake encoder, not the CLI or entire application. The returned diagnostic is bounded, its final cause survives, the child exits and temporary files are cleaned. This single illustrative output-capture measurement is not an audio-encoding throughput benchmark.


## Phémios impact

Phémios reads the connected Aède API for catalogue and personal features. Its mounted-volume and MTP transfers also run `scan` and `copy` through the local bundled Aède executable. The API and executable may be from different installations. The following mapping is based on the source entry points.

| Area | Phémios impact |
| --- | --- |
| Metadata readers, scan cache, and root exclusions | Shared catalogue effects through the scan job and local engine. Covers, dates, compilations and stream metadata reach browsing after the relevant file is rescanned. The album-video API also uses the MP4 duration parser directly. The scan change list is exposed by the CLI preview and JSON report. |
| Graph lookup, global search and query interpretation | Shared through catalogue commands, global search, saved selections and the visual query editor. Exact identifiers, punctuation, text equality, credited-name admission and catalogue sort corrections reach those shared paths. `albums --query` argument composition and terminal navigation hints are specific to their CLI entry points. |
| Diagnosis, statistics and album decode | Phémios reads `/api/v1/doctor` and `/api/v1/stats`; Core diagnosis and bucket corrections affect those views. Formatting and paging changes inside the CLI `stats` command apply to its own output. The album check job calls `check --decode-test --json`, so source replacement detection and rejection of empty decoded audio affect the album integrity view. |
| Catalogue CSV documents | The Albums CSV and Tracks CSV actions in Phémios use the same table exports as the Aède CLI. Missing losslessness data appears as an empty cell. |
| Personal documents and account backup | Common store admission, collection names, listening evidence and owner-scoped resolution affect API reads and writes. Clearing an annotation can return a conflict when an older alternate record would reappear. Account restore preserves unrelated owners when a reattachment, collection or playlist ID is already in use on the destination installation. Conflicting playlist IDs are updated in matching undo snapshots. The CLI `notes --import` retains distinct positioned visits and merges undo history. Phémios account restore uses an owner-scoped replacement. |
| Export planning and conversion | Phémios requests `/api/me/v1/exports/plan` for original paths and conversion previews. Precision checks, staged member extension handling and SACD WAV size admission apply before download. Companion enumeration, encoders, destination checks and resume rules affect the shared mounted-volume and MTP paths when they call the local executable. Apple's iPod sync has a separate path. |
| Companion playlists and the default cover mode | Phémios stages companions with `all` or `none`, and the export plan omits M3U/M3U8 companions. The default `cover` exclusion guard and Windows companion-playlist remapping apply to the CLI copy workflows. Shared playlist generation remains available through its own endpoints. |

The engine refinements above retain the existing request and response shapes. The macOS root gate verifies the Aède engine and site. Phémios passes its standard macOS gate with its reviewed engine pin. Its 192 native app tests also pass with the local Aède source and executable, including the managed server and transfer tests.

## Verification and limits

The regression suite covers real encoded fixtures plus structural synthetic controls, malformed files, owner isolation, exact output bytes and failure-preserving publication. Existing meaningful tests are retained. Benchmarks above isolate their named workloads; they do not establish full-app startup, peak RSS, arbitrary concurrent filesystems, target-NAS capacity or physical audio output. Full/feature-specific procedures are in [engineering rules](engineering-rules.md) and [current state](current-state.md).

### Low-priority follow-up

- An isolated legacy catalogue with zero-valued sample rate, bit depth, channel count and bitrate produces those zeros in `track --json`. The same track returns `null` for those fields in `query --json`, which treats legacy zeros as unknown. Align the detailed JSON when reviewing that output's compatibility with existing consumers.
- The artist-tag splitter removes leading and trailing hyphens, including when a hyphen is part of the credited stage name. Review the distinction between an artist name and a list separator alongside identity preservation on rescan.
