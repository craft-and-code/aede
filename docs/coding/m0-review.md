# M0 catalogue, storage and copy safeguards

M0 includes local metadata/graph construction, persistence/conclusions, queries/personal interchange, diagnostics and copy/conversion. This consolidates the former chronological reviews; regression mechanics remain in declared sibling suites and Git. [Current state](current-state.md) records qualified verification, not a claim that every input/interleaving is covered.

## Native readers and file admission

Readers preserve container boundaries, checked arithmetic and unknown properties rather than guessing unsupported codecs. ID3v2.4 unsynchronisation applies after consuming each encoded frame; v2.3 retains whole-tag handling. Group headers, original-date priority, leading ID3 on FLAC and recording-versus-placement identifier fields remain distinct. Ogg duration scanning uses complete page boundaries rather than matching header-shaped packet bytes; synthetic structure fixtures do not replace real codec tests or whole-file CRC verification.

Opus metadata uses the shared container inspector's programme length minus pre-skip, selecting the logical serial already used for identification/tags. Absolute granule origins cannot inflate duration, and a multiplexed file's default probe track cannot replace the selected stream. Existing metadata caches need `scan --full`; native decoder profile admission stays separate. Four synthetic Ogg guards retain their page constructions, read-window limits and arithmetic assertions directly against page/granule helpers; real mono/stereo and multiplexed encoded fixtures qualify public Opus timing.

FLAC container integrity sums only CRC-verified frame block sizes and compares them with a nonzero declared sample count. Complete-frame truncation and inconsistent known totals are damaged even when surviving checksums match. Unknown totals retain CRC-only scope; existing verdicts need an explicit full recheck.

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

MP4 ordinary and free-form text data type 2 uses one native UTF-16BE decoder, including surrogate pairs; UTF-8 and artwork admission remain separate. Lossy malformed-surrogate handling and an ignored odd tail match the existing ID3 policy. Real ALAC metadata replacements preserve the entire original media prefix and offsets, and graph/lyrics round trips retain Unicode through JSON and SQLite. Existing metadata caches require `scan --full`.

WAV/AIFF chunk admission requires the full declared payload inside the file. The optional final word-alignment pad is separate from payload bytes; a complete odd-sized payload remains readable without that final pad. A truncated chunk cannot supply duration or format properties merely because it is short by only one byte. These metadata boundaries are separate from complete audio-integrity verification.

MPEG Xing/VBRI/LAME readers confine duration and gapless evidence to the first declared frame, even when the probe contains later frames. Complete own-frame headers remain readable in otherwise truncated audio. Metadata revision 2 refreshes existing MPEG entries once, retaining unchanged-byte integrity. Fingerprints survive only when programme duration agrees. Vorbis revision 1 remains reusable; unavailable sources keep their prior facts until actually read.

MP4 sound-description versions above 1 leave technical fields unknown after resetting the selected description. Their compatibility constants cannot become channel/rate/precision facts. Reader revision 3 refreshes MP4 metadata once; the required revision also includes every image member, retaining current MPEG 2 and Vorbis 1 scopes. Fingerprint reuse compares each member's path, encoded size and programme duration as well as the physical source duration; physical `None == None` cannot conceal a changed programme.

## Scan and graph identity

Plural artist/original-date diagnostics follow the builder's actual fallback rules. Feature splitting operates on original string byte offsets, preserving Unicode names and the earliest matching marker. Indexed label identifiers do not spill into another name. Late release-group evidence keeps internal/public identities consistent; conflicting identifiers are not silently merged.

Cache reuse requires usable source identity. Unknown/pre-epoch modification precision cannot collapse into a reusable zero stamp. Retained unavailable roots are not evidence of deletion or permission to recreate their folders. Inverse graph memberships must agree with forward references. Duplicate/edition inference requires positive known duration and compatible channels/properties, not matching display labels alone; unknown evidence never advertises recoverable bytes.

CLI root and exclusion edits use the same bounded identity resolution as scan selection. Surviving links keep their unavailable target identity for exclude/include and root removal. Loops, missing-parent ambiguity and file/.. cannot be flattened into another rule or saved as an effective exclusion. Only an explicitly removed exact stored spelling may bypass an unresolved identity, preserving repair of older rules without deleting a neighboring canonical rule. --no-scan retains the current view until scanning; audio, personal data and retained conclusions stay intact.

CLI conclusion attachment shares Core's programme-duration/member-identity guard. A retained prefix fingerprint rejected by a metadata refresh cannot reappear through `conclusions.json`, in normal or full scans. Same-programme recovery, reintroduced paths and unchanged-byte integrity retain their prior rules; publication removes the obsolete fingerprint before the next cached scan. Real chained Vorbis exercises JSON and SQLite orchestration.

Release barcodes and media descriptions follow the other optional edition facts: later track metadata fills an absent field while the first known value remains authoritative. Ordinary files and image-member metadata share this behavior. Graph rebuilding applies it from retained tags, with JSON/SQLite persistence and input-order controls.

The retained `background_vocals` credit is a performance, with guest/compilation participation, collaborations and performing selections. Composing/producing remain non-performing. Relation rule 7 rebuilds older complete JSON/SQLite graphs in memory without rereading audio or changing credits; a normal scan republishes those relations into existing indexed SQL views.

Filename-derived track and recording titles only drop prefixes that the existing track-number inference admits. A rejected numeric prefix or ordinary initial punctuation remains title text; explicit title tags and admitted numbering retain their priority. Normal catalogue rebuilding applies the correction even when raw metadata is reused.

Supplied optional graph identifiers must be valid unsigned 32-bit references. Album-artist, release-group, track-release and recording references cannot silently become absence or a legacy default when their supplied value is malformed, including when no inverse membership exists. Missing/null fields retain their legacy behavior. JSON and SQLite loads refuse malformed references without rewriting the store.

Known catalogue/entity scalar properties share the file-field type guards. Invalid text, booleans and unsigned integer fields cannot silently become empty strings, false or absent values; credit attributes must be arrays of named rows with valid optional text. Missing/null optional fields keep historical defaults, and valid older relation-rule versions still trigger derived-link reconstruction. Both stores refuse malformed input without rewriting it or introducing a format migration.

Artist identity evidence follows the metadata records actually consumed by graph construction: ordinary files and non-CUE container records retain their own evidence, and every image member contributes its own unambiguous artist/identifier pairs. Physical CUE artist tags that do not create entities cannot merge unrelated artists. The existing homonym and contradictory-identifier guards remain unchanged; rebuilding the catalogue applies the corrected alias evidence without rewriting original tags.

Artist MBID enrichment requires one original credited name and one identifier before compilation-placeholder filtering. Various Artists/VA plus a real album artist remain ambiguous rather than assigning the sole ID to the surviving name. Native path/descriptor reads and JSON/SQLite graph controls retain unique names, compilations and original FLAC frames; a normal scan rebuilds existing identities from retained metadata.

Edition classification and diagnosis use each selected member’s codec, precision and channels rather than its shared container properties. Relation rule 6 rebuilds older inferred edition links on load without rescanning or changing the storage format. Track duplicate diagnostics use member artist/title metadata without container fallback. Recoverable-byte estimates exclude shared image/native selections, including album-level estimates; identifying a repeated member never makes its entire physical image disposable.

The album mixed-quality diagnostic also consumes selected-programme codecs/sample rates. A real ISO's FLAC and PCM members must produce the warning in both human and JSON CLI output; retained rate differences remain visible. Ordinary albums and homogeneous ISO/CUE/SACD programmes retain their existing results and physical report paths. This diagnostic needs no rescan because it reuses retained member facts.

Cover completeness and missing-cover diagnostics share retained per-edition presence: member artwork belongs to its own internal album, while ordinary, sidecar and CUE evidence keep their established scopes. Missing-track/disc diagnostics read an ordinary image member's own declared totals. CUE retains physical APE totals, which are not copied into every programme tag record.

Cross-folder missing-disc diagnosis separates conflicting explicit edition identifiers even inside one release group. Same-ID UUID casing and the legacy fallback for unidentified halves remain compatible. Discs are indexed once into total/unidentified/per-identifier sets, without rescanning all releases for each release; diagnosis preserves catalogue and store bytes.

## Queries, private interchange and presentation

CLI windows/options are validated before empty-result returns or cached fast paths. JSON/CSV/M3U selections apply the requested window exactly once, and empty machine output stays machine-readable. Valueless flags reject inline values (`--yes=false` is not confirmation); incompatible actions/formats and extra positional arguments are refused. `--output` without a usable format cannot silently succeed.

An explicit catalogue sort orders selected track IDs by construction ordinal before applying its direction and pagination. Reversed saved browse selections do not reverse the meaning of catalog/catalog-. Omitting the sort retains the saved order; other keys preserve equal-value input order and repeated Core occurrences remain present.

Export and positional-backup guards reserve unresolved ASCII case aliases of private stores/locks before any mutation or parent creation. At the first differing component, only two NotFound prefixes qualify as an ambiguous future name; observed existing names keep their platform comparison. A new USER.JSON must not become an absent user.json on a case-insensitive volume.

The shared CLI CSV separator parser refuses quote, CR and LF before report publication or notes relinking. Cell text, quoting and valid comma/semicolon/tab/custom separators remain unchanged. Genre album pages use the catalogue's direct-edition/track union, retaining valid empty editions while track exports keep their actual track-only selection.

The unfiltered albums inventory retains valid empty editions before sorting and pagination, in human and machine output. Selection filters retain their established fold over matching tracks; presentation/window options alone cannot turn the inventory into a track-only projection.

Album exports and CLI detail summaries share Core’s present-disc count: missing/zero positions count as disc one, distinct positive positions count once and gaps do not invent media. Raw disc tags, ordering and other export columns remain unchanged. Missing-track/disc diagnoses use the same zero/absent-to-one interpretation for local track grouping, present discs and sibling-folder evidence. Positive gaps remain visible without inventing a disc zero or rewriting retained numbering.

Literal filters preserve punctuation and quote semantics. Runnable continuation commands remain complete, shell-quoted and untruncated; terminal display width/control escaping stays separate from machine exports. Aggregate totals saturate rather than wrapping. Album integrity summaries distinguish partial/no-check evidence from verified intact results.

Raw JSON tables admit integer cells before fractional numeric conversion, retaining exact unsigned 64-bit quantities even when exact source measures add up beyond `2^53` or saturate at `u64::MAX`. JSON and CSV keep the same raw quantities; empty cells, booleans, fractional values and literal text retain their existing types. Actual JSON/SQLite CLI album listings preserve exact totals through windows and stdout/file publication without rewriting independent stores. Structural catalogue persistence and query evaluation retain their existing contracts.

Quoted-empty query conditions retain explicit All semantics inside boolean groups and negation. The visual rule codec preserves all nodes within ordinary and browse conditions; direct queries, JSON/CSV exports and saved collections share the same selection. Empty groups, missing boolean operands and fields lacking a value, such as `title:""`, retain their refusals. Existing rule, depth and field-validation budgets are unchanged; evaluation preserves retained catalogue and personal bytes.

The closed vocabulary for role text includes retained local relationship names (`credited_as`) already consumed by query evaluation. These names do not become global artist aliases. Known people absent from a requested role remain empty selections; unknown names and explicit identifier comparisons retain their existing admission.

Human inspection, detail/list pages, statistics and extraction previews literalize external text before applying trusted application styles, including metadata that contains otherwise supported SGR sequences. The style-aware table/color renderer keeps its internal contract; source text cannot become application colour or disappear under `NO_COLOR`. Human shared formatters retain the unplayed marker's colour, while JSON/CSV and stored values keep their original bytes.

Cached integrity, decode and shared failure tables use the same literal boundary for external paths/reasons. The human decode report prints its heading, while structured paths/messages and legitimate verdict publication remain unchanged.

Scan change/unreadable-path tables, playlist previews and copy-renaming previews also literalize external paths/reasons before styling or shortening. Real CLI regressions exercise added, changed, removed and unreadable scan paths, portable copy names and playlist destinations under NO_COLOR and delegated colour modes. Preview reads retain source/store bytes and structured scan reports keep their original path text. Native control-character filename witnesses run on Unix, where those names are representable.

Exact `ref:=` selection compares the full stable track token literally, including case, punctuation and image-member coordinates, as `EntityRef::resolve` does. Textual `ref:` searches and normalized title/name comparisons retain their existing semantics. Boolean composition, sorting and pagination cannot widen an exact reference into a neighboring source.

Fractional duration boundaries shift decimal units before float conversion, so 1.001 seconds retains its 1001-ms endpoint across equality, ordering and inclusive ranges. Fractional millisecond bounds and scientific notation keep their existing admission. Minute/second input converts its fractional seconds separately; query-editor output moves the decimal point without another floating division, preserving rule round trips and readable seconds. Core and real CLI JSON/SQLite cases retain sorting, windows and source/store bytes.

Numeric equality compares the admitted boundary directly, like an inclusive point range and the paired ordering comparisons. A tiny positive finite bound cannot select a known zero through an absolute epsilon. Unknown properties remain absent from comparisons; boolean composition, exports and pagination retain the same selection through built, JSON and SQLite catalogues.

Explicit country sorting shares the other listings' ascending/descending rules and alphabetical tie breaking before pagination. The default largest-artist-count-first order remains unchanged.

Raw track and album tables use the selected programme's codec, sample rate, precision and channels, including image members. Physical paths, byte counts and integrity remain attached to their source files; album byte totals count each shared container once. JSON and CSV consume the same rows.

Human album, artist and release-group tables follow the same selected-programme quality contract. Shared album-format summaries retain mixed member codecs rather than displaying the physical image format; artist track rows keep physical byte counts alongside the selected audio quality.

Genre rankings, completeness and CLI tables use the same direct-track/edition-membership union as queries. A borrowed per-link expansion visits each assertion once and expands edition membership directly, without rescanning all assertions per genre. Duplicate track memberships count once; empty editions and other entity kinds add no implied tracks.

Personal listing/removal/relink/merge/exclusion operations retain their owner namespace, including through accepted aliases. Notes preserve trailing newlines and explicit append/source semantics; rules imports reject unrelated media/preference tables. Raw personal imports use the same bounded loader as ordinary stores. Backup parts remain independently recoverable when conclusions or optional stores are unreadable. See [account isolation](account-isolation.md).

M0.5 saved collections validate supplied non-null creation/update dates before legacy defaults or identity migration. Invalid dates cannot become zero through protected load/save or personal/rules imports. Missing/null legacy dates, explicit zeros, valid dated merges and other owners retain their existing behavior across supported personal versions and both catalogue stores.

CLI sources/rules imports use the shared ordinary-source admission before reading their JSON inputs. Static FIFOs/devices/directories cannot block while the data writer is held; ordinary links and valid documents retain their format/merge behavior. Owned child/deadline regressions reap blocked baseline imports before checking writer release and original store/audio bytes. This is static admission, not confinement against concurrent path replacement.

Entity and relationship annotation admission reuses the stored-field guard before reading notes, string-only tags and dates, plus entity favourites/ratings and optional relationship source IDs. Supplied non-null malformed fields cannot become defaults that overwrite existing private data on the next save/import. Legacy missing/null defaults, valid zero dates, existing rating clamping and unknown additions remain compatible; the storage version is unchanged. Read/modify/save and real CLI notes/rules imports cover all supported personal versions and JSON/SQLite catalogue selection, including independent refusals, valid merges and other-owner preservation.

Complete personal imports reconcile incoming references before merging, using the existing evidence/unicity rules and the union of incoming/local owner-scoped undone track references as inference vetoes. They do not replay audit events or alter ordinary reconciliation's conflict guards. Repeated imports after a demonstrated move keep one note/event/counter; canonical timestamp precedence, other owners and ambiguous waiting references remain intact. Real scan/export/import/waiting commands qualify JSON and SQLite with source/store preservation.

Personal admission checks both incoming JSON and its normalized persistent representation against the existing 64 MiB byte budget. Legacy ownership/timestamp/table defaults count toward the latter without changing their values or the format version. An unpersistable nested personal document is an independently unreadable backup part before restoration starts; other supported parts can restore while current personal and absent stores stay untouched. Under-budget legacy versions remain load/save compatible.

Album/bulk omissions index the first exact Track annotation for the requested owner before checking album_hidden, matching private reads and queries. Later retained duplicates cannot override that decision. Other owners/aliases, explicit-row playback, selection order and repetitions retain their rules; no saved evidence is merged or deleted.

Native plays and cumulative counters reuse scalar admission before legacy defaults or completed-count recovery. Supplied non-null dates/durations/counts and completion markers cannot become silent zero/false evidence through protected rewriting or complete imports. Flat relink snapshots and event rows are admitted as a complete fallible sequence; malformed records cannot disappear with their undo/veto evidence. Optional origin/undo integer guards retain legacy origin fallback and zero dates. Protected read/save cases cover all supported personal versions; actual JSON/SQLite CLI imports qualify refusals, valid idempotent history merges, retained inputs, other owners and an actual valid undo.

History-removal preflight and domain deletion share one read-only owner-scoped count of native plays, client scrobbles, radio/podcast/video visits and per-track counters. External-only imports require confirmation and can be cleared; the announced scope agrees with the result. Other owners, annotations, durable external totals and retry evidence retain their separate lifetime.

Restore previews align all seven store files with their actual destinations and describe the managed photograph collection separately. The integrity part is admitted and shown even when it is the only supported held part. File-target preflight remains separate from managed-photo validation; the archive and absent stores stay intact.

## Retained analyses

Independent integrity conclusions validate supplied non-null method/detail text and unsigned checked_at dates before either catalogue or conclusions publication. Missing/null provenance, valid zero dates and unknown extra fields retain compatibility. The legacy catalogue's unknown-verdict degradation remains separate; malformed native evidence must not be silently rewritten with defaults.

Attachment and convergence preserve exact source/date identity, prefer applicable current-byte evidence over stale exact paths and keep the newest valid dated result. Incremental/full scanning must not duplicate waiting and attached rows. Unknown source fields and original timestamps survive reuse/export. Imported numeric fields are range-checked rather than narrowed with wrapping casts; malformed supplied fields are refused rather than replaced by defaults. See [M2 analysis/publication](m2-server-review.md#analysis-and-derived-file-publication).

A waiting report with a newly unique file match can supersede applicable exact-path evidence only with a strictly newer known date. The current-date index retains the maximum date and an unknown-date veto across exact legacy duplicates. Stale rows and independent sources stay separate; the existing relocation, dated deduplication and conclusions publication preserve source data and measurement times through normal/full JSON/SQLite scans.

Import and analysis-cache reuse read raw report text and its fallback date from the same open regular-file descriptor. Atomic pathname replacement cannot attach a newer file's date to an older payload; in-place size/date changes during the bounded read are refused. Upstream parsing retains exact numbers and unknown fields.

Import summaries and stored/pending analysis tables literalize external folder and source/tool names before application styling. Embedded colour escapes remain visible with colour enabled or disabled, while exact source filtering still uses the original stored text. Report files, measurements and independent catalogue/conclusions/private/source stores retain their original data.

## Copy and conversion

Local embedded-art extraction retains every per-picture outcome. Successful extras on either side of a refused image are counted and announced, each refusal is reported, and existing images are neither replaced nor recounted on retry. Original audio and catalogue/conclusions/private/source stores remain unchanged; a completed batch keeps its existing per-item error exit policy.

Copy-worker failure tables literalize external source paths and reasons at their presentation boundary, retaining application styles and the established nonzero failure exit. Real copy refusals under NO_COLOR and delegated colour modes preserve original audio, mismatching destinations and all independent stores.

Planning protects originals, detects source/destination aliases and portable collisions, and preserves intentional selected M3U order. Playlist parsing retains legitimate native whitespace/colon filenames without reinterpreting external URI entries as selected local files. Shared-library entry counts, catalogue resolution and CLI playback use the same line separation: initial filename whitespace is preserved, and only a first-column `#` starts a comment. Reading or remapping strips at most one initial encoding BOM; subsequent BOM characters belong to the first filename. Generated and remapped relative paths beginning with a literal BOM character use an explicit `./` prefix, so a simple playlist's first filename cannot lose that character as an encoding mark. Reserved Windows names and trailing dot/space rules are rechecked after Unicode shortening.

Catalogue-only M3U resolution retains literal tab characters, matching the generated playlist and shared document reader. Both dialects preserve repeated occurrences, initial tabs and tabs within names, without opening entry paths. Other controls and URI entries remain refused.

M0.6 known-relative playlist outputs protect native names resembling Windows absolute spellings with `./`. The shared absolute-path recognition still admits foreign Windows, UNC and verbatim sources; absolute exports keep their original spelling. Generated album/artist entries and copied companion output preserve selected occurrences, including repeated tracks and adapted/raw names. Existing ambiguous playlists can be regenerated; source names and media are unchanged.

Portable device-name adaptation includes the Windows COM/LPT Latin-1 superscript digits 1–3. The same reserved vocabulary applies before every extension and after Unicode shortening. Near names, other digits, byte limits and idempotence keep their rules; a real safe-copy/M3U regression retains original source/store bytes while referring to the adapted outputs. Native Windows filesystem acceptance remains separate.

Copy overlap admission compares the canonical destination with both retained watched-root spellings and their current canonical locations, in both ancestry directions. A root moved behind a completed directory symlink cannot permit a copy back into the physical library; unavailable roots retain lexical protection without forbidding a genuinely external copy. Real CLI JSON/SQLite cases retain source and store bytes. This does not claim protection against concurrent ancestor replacement or native Windows link acceptance.

Directory placements are keyed by actual source ancestry rather than generated output names. Image-member placement uses a virtual hierarchy with the physical image pathname, never an opaque public source token. Different images and a real `<image>.files` directory stay separate while sharing their genuine parent directories. Output paths retain portable separators, including for conversions; Windows verbatim source spelling and public selection identities remain unchanged. These catalogue/plan tests cover native path spellings without claiming native Windows filesystem acceptance.

Direct CLI playback and copy companion remapping share a regular-file UTF-8 reader capped at 16 MiB, checked both before and during reading. Oversized input is refused explicitly rather than loaded without a bound or silently omitted; playlist entry paths never trigger network access during remapping.

Generated/remapped playlist resume and read-back verification compare planned bytes through a shared Core fixed-buffer reader. Different lengths refuse comparison without loading the destination; equal-length reads require equality through EOF and propagate errors. A stale large output cannot force an allocation proportional to its size. Publication, replacement and source/store preservation rules stay unchanged.

Plain copy resume compares the existing destination size against the current regular source. A stale cached size cannot qualify an older copy as complete. A pending write with a stale size requests a scan and preserves the destination. Exact `--verify-existing` checks retain their byte comparison.

Resume probes FFmpeg only when an encode is required; verification/replacement/new outputs retain their stricter tool admission. Ogg stream tags remain mapped and unsupported precision loss is refused rather than silently turning 32-bit or floating audio into lower-depth integer output. Encoder stdout is discarded and stderr fully drained with a 4,096-byte retained tail; interrupted reads retry, failed readers terminate/reap children, and failed outputs never replace the prior destination. [Copy documentation](../copying.md) retains operation-level rules.

Verification accepts valid integer or floating PCM programmes shorter than one millisecond only after bounded native decoding finds real frames. A rounded zero duration cannot admit an empty or inconsistent file.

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


## Verification and limits

The regression suite covers real encoded fixtures plus structural synthetic controls, malformed files, owner isolation, exact output bytes and failure-preserving publication. Existing meaningful tests are retained. Benchmarks above isolate their named workloads; they do not establish full-app startup, peak RSS, arbitrary concurrent filesystems, target-NAS capacity or physical audio output. Full/feature-specific procedures are in [engineering rules](engineering-rules.md) and [current state](current-state.md).
