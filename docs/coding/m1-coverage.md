# M1 audit coverage

The [roadmap](../design/roadmap.md) defines M1. This page records what was examined and which checks apply to the current changes. The [source safeguards](m1-review.md) describe the behavior Aède intends to preserve.

## What has been run

- The [historical manual record](m1-manual-verification.md) documents a September rehearsal on a disposable album and an isolated offline catalogue. The owner reported successful AcoustID, Fanart.tv, lyrics and missing-cover checks on 2026-10-03. The rehearsal also exercised MusicBrainz facts and credits, country and lineup views, missing albums, Wikipedia language fallback and offline source review.
- The [current-state log](current-state.md) records earlier software gates, including the 2026-11-07 source/documentation gate and the 2026-12-19 workspace gates. Those results describe the versions reviewed at the time.
- The December 20 audit started from `9e289bff0` plus the pending M1 changes. The workspace tests, documentation and optimized build were completed on Apple Silicon macOS. The server suite was rerun with six test threads after an intermittent playback failure. Counts and scope are recorded in [current state](current-state.md).

## Static coverage already recorded

| Area | Paths examined |
| --- | --- |
| MusicBrainz identity and sources | Exact lookups and name proposals, canonical IDs and verified redirects, review acceptance/rejection/undo, legacy recording-review IDs, source version admission, direct release types, portable import and retained evidence. |
| Credits, memberships and works | Recording/edition/work scope, lookup receipts and coverage, contributor destinations, manual and symbolic credits, reciprocal memberships and explicit ended states. |
| Artwork | Cover Art Archive index and thumbnail/original handling, missing-album covers, Fanart.tv family receipts and release-group identity, Wikidata/Commons logo selection and attributed portrait storage. |
| Biographies and artist facts | Wikipedia language fallback, biography provenance and review status, current versus legacy artist keys, catalogue-wide UUID ambiguity, origin/activity, country keys and saved country selection. |
| Discographies and missing albums | Page totals and offsets, completion and empty replies, canonical versus legacy claims, principal-artist selection, ownership, types, exclusion decisions and HTTP/CLI report consistency. |
| Lyrics | Explicit LRCLIB/Kugou lookup, malformed results, ranking and chronological cue deduplication, clearing cues, file revision and sidecar checks. |
| Acoustic identification and edition proposals | Stored Chromaprint scope and receipt identity, AcoustID answer admission, revision checks around the Tag Editor lookup, MusicBrainz edition positioning, release-track UUIDs and performer credits. |

These are reviewed scenarios and boundaries. Individual files and callers outside those scenarios may still need examination.

## Paths reviewed by this audit

| Area | Paths examined | Findings |
| --- | --- | --- |
| Delegated enrichment | The agent followed HTTP admission into CLI arguments, exact artist/credit/lyrics selectors, MusicBrainz pre-identification, cache, cancellation, stored results, progress and task polling. | Fixed chain failure after exhausted MusicBrainz requests and retained the last contributor-portrait progress when the parent job ends. Cache hits, empty matches and HTTP 404 responses allow the chain to continue. |
| Source-backed diagnosis and export | The agent compared `doctor` to current and old retained snapshots, artist-filing guards, and CLI and HTTP export paths for graph, source evidence and personal data. | Fixed edition comparison across aliases and UUID comparison for artist filing and recording disagreements. Equal-priority reciprocal memberships now prefer the observation from the member in the exported graph. |
| Phémios consumption | The agent traced Tag Editor Analyze → Editions → draft in the development checkout and read the artist details, credits, biography and explicit review consumers. | Aède returns the specific AcoustID refusal, bounds display text for Phémios, normalizes edition UUIDs across pages and validates proposal text against the tag writer. Phémios commit `5aaf3982` prevents a replacement proposal from inheriting fields from an older acoustic result, and retires matching choices when a fresh read detects a changed file. No further defect was confirmed in the inspected artist and credit paths. |
| Fanart.tv album selection | The CLI regression covers malformed tags, retained group evidence, a linked catalogue group and review decisions. | An unusable group tag by itself no longer hides a trusted provider UUID. An established catalogue group still bounds trust. |
| Subsonic cached album identity | Independent review of `getAlbumInfo` and `getAlbumInfo2` local edition tag, release-group tag, catalogue group and trusted-source fallback. | Fixed fallback when a malformed edition tag hides a valid group. Regression cases cover malformed local IDs and edition precedence. |
| Label logo searches | Local MusicBrainz selectors, verified redirects, retained reviews and the fallback through tagged editions. | A rejected label identity cannot be rediscovered through a local tag or the label credit of an edition. A different exact local ID remains usable. |
| Lyrics edition timing | MusicBrainz length lookup when the local audio lacks a usable duration and the same recording appears on more than one disc. | A local disc number of zero follows the catalogue's first-disc convention. A positive disc number still selects the exact medium. |

## Focused revalidation (2026-12-28)

| User path | Evidence on the validated engine |
| --- | --- |
| Identify a track and review the claim | Focused AcoustID and CLI review fixtures cover replacement of audio after fingerprinting, retained reviews when a provider answer fails, and persistent acceptance, rejection and undo. |
| Preview enrichment before making a request | The combined fetch dry run checks offline, read-only behaviour. Scoped artwork fixtures cover preservation of guest credits and exact local contributor choices. |
| Open a suggested artist and album | Nine core cases cover separate relationship and similarity rankings, private omissions, and current acoustic evidence. A disposable four-album catalogue exercised the optimized CLI: a shared performer produced a linked artist, a shared genre produced a similar artist, both exact album references opened, and the catalogue matched its pre-read bytes. The workspace gate also exercised HTTP, both OpenSubsonic artist-info methods and the MCP relay. Three Phémios development tests checked the same response contract, including source identity and stale results. |

All 33 focused Aède tests and the three Phémios frontend tests passed. No new defect was confirmed on these paths. Live provider and interactive client acceptance remain tracked below.

## Live validation on macOS (2026-12-28)

| User path | Observed result |
| --- | --- |
| Open an enriched artist, album and track in Phémios | The native development executable with the frontend built from the same working tree opened a disposable catalogue. The artist page showed the biography, country and discography, including missing titles. The album showed its retrieved cover and the two tracks with synchronized lyrics. |
| Identify a track and review or write its tags | The AcoustID service returned seven candidates with its documented temporary application key. In Phémios, the user-facing flow selected a recording, listed MusicBrainz editions, selected an edition and track position, and presented the exact changes for confirmation. A write to one disposable FLAC kept the encoded audio SHA-256 identical, backed up the prior tags and invalidated the acoustic draft. The source FLAC retained its prior edition ID. |
| Preview Fanart.tv artwork | A native development probe used the retained key through Phémios's protected configuration and normal credential attachment. A test account received a valid PNG artist-logo candidate from the Aède preview endpoint. Previewing requires an explicit request and an accepted candidate before publication. |
| Fetch the public sources directly | MusicBrainz stored four artist or album claims and four recording-credit results, and returned a discography after a delayed retry. Wikidata and Wikipedia supplied two portraits and two biographies. Cover Art Archive supplied both missing covers and LRCLIB supplied two synchronized lyrics sidecars. The label pass hit the provider's rate limit on both attempts, so the subsequent Discogs pass did not finish. An additional contributor portrait lookup was also rate-limited after the two artist portraits were saved. |

The locked offline Aède gate passed, including 5,830 Rust tests, four doctests, six patched Vorbis tests and the optimized build. Phémios passed 168 Node tooling tests, 3,762 frontend tests and 192 native App tests, plus its frontend and native development builds. One frontend test and nine Aède cases were skipped or ignored by their suites.

The bulk lyrics path omits the provider marker on an exact timed LRCLIB hit. Version-choice and fallback results already attach a marker. The missing metadata does not prevent display or synchronization of the sidecar.

On the next direct attempt, MusicBrainz stored both label identities. Discogs refused the linked Blackened label biography with HTTP 401. The contributor-portrait retry remained rate-limited.

The two-key Phémios build retained both keys across a restart. The first lookup surfaced AcoustID's explicit refusal of the user key. After replacing the key, the same native tag-editor lookup identified Metallica's “Battery” and opened its MusicBrainz editions, including the 1986 release of `Master of Puppets`. A separate Phémios enrichment task delegated to the Aède CLI identified all four fingerprinted tracks in the disposable catalogue.

## Still open

- Acceptance remains open for actual OpenSubsonic clients and other target platforms. The delegated CLI built without `fetch` still needs an end-to-end capability check.
- Retry the Wikimedia contributor portrait after its rate limit clears. Discogs label biography acceptance requires a successful provider response. AcoustID's mandatory user-key policy starts on 2027-01-01.
