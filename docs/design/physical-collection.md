# Personal physical music collection

**Status: initial implementation, 2026-11-26.** Each authenticated account owns its inventory independently. The core store, revision-checked personal HTTP API, managed photographs, self-contained backups and Phémios Library view are implemented. The sections below retain the complete product direction; the delivery record distinguishes the current surface from later tooling.

### Delivered surface

- Individual copies across fourteen formats, pressing identifiers, independent media/sleeve/case/booklet grades, structured format details, notes, tags, locations, acquisition and resale facts.
- Five adjustable reversible alpha layers, an explicit grade-based suggestion and original-image preview. Grades never change merely because a visual slider moves.
- Nested containers, expected quantities, completeness, component navigation, whole-box loans and partial returns with preserved history. Moving or deleting an outstanding loan is refused.
- JPEG/PNG originals copied to owner-private managed storage (6 MiB each, twenty per copy), main-picture selection, thumbnails and explicit exact-edition Cover Art Archive retrieval. Removed references leave recovery originals on disk; full backups include referenced originals only. A future explicit orphan cleanup must not delete images still used by a record.
- HID keyboard barcode input, check digits, leading-zero preservation, a bounded session queue retaining duplicate scans, existing-copy counts and explicit MusicBrainz edition choice. Save-and-next keeps completed copies durable; unsaved session entries are not persisted across logout or view disposal.
- Exact digital-edition lookup/link and the existing playback/cover actions. Playback retains ordinary availability, exclusion and account policies; the physical object alone cannot become playable.
- Explicit public Discogs release-stat lookup, with source, observation/expiry, currency and lowest **asking** price. Manual personal estimates and sale records remain independent. Totals include owned/for-sale root objects once, grouped by currency, and report priced-object coverage.

Not yet delivered: camera/phone scanning, unique inventory-label printing, stocktaking rounds, configurable sorting/cover size, Album-detail reverse inventory links, CSV preview/import/export, collection-only portable archives, insurance/resale PDF, loan reminders and sold-price provider adapters. Full Aède backup/restore already includes inventory and original photographs. These follow-ups do not gate manual inventory, HID entry or existing digital playback.

### Storage and admission

The [shared inventory crate](../../crates/aede-physical/README.md) owns the copy envelope, revision checks, containment graph, loan groups, photo reference edits and value totals. Aède keeps the music-specific item, provider source checks, original image files and account admission. The serialized names and the format of `physical_items` are unchanged. Zénodote uses the same inventory rules with book-specific observations and a separate SQLite store.

`user.json` format 5 reads versions 1–5 and retains `physical_items` per owner. The format-5 increment protects the separate persistent Subsonic client queues from older writers; see [client queue storage](../server/subsonic.md#personal-storage-and-recovery). Full backup envelope 6 reads versions 1–6 and adds `physical_photos`; unsupported future versions are refused. Restore validates identity, originals and destination collisions before publishing other parts. The full-backup photo budget is 256 MiB of binary originals; exceeding it explicitly refuses the archive instead of silently omitting photographs. Photo-free older backups remain readable. The existing App HTTP document transport keeps its 64 MiB JSON limit; larger complete archives use the CLI backup path. An unavailable referenced original refuses both CLI and HTTP export rather than yielding a broken archive.

The additive `physical_collection_v1` engine capability and `physical_collection_bridge_v1` native bridge capability require matching running versions. No administrator-token inventory route exists, and owner IDs are never accepted from a request. Auditors can read only; supervised sessions are explicitly unavailable until inventory visibility policies are designed. Network enrichment starts only from explicit buttons, uses existing bounded provider clients and never overwrites a saved edition without user review. See [personal API](../server/personal.md#physical-collection).

## Product shape

Add **Collection physique** under **Bibliothèque**, with all formats in one view and filters for vinyl, cassette, CD and other objects. Reuse cover/list modes, search, sort, cover size, pagination, shared icon actions and explicit asynchronous feedback. Keep the existing musical **Collections** feature and its saved queries independently named and functional.

The collected thing is an **individual physical copy**, with its own immutable ID. Two copies of one pressing have independent condition, photographs, location, price and loan history. An item can exist before identification, without any digital album and without an Internet connection. A rescan, missing digital file or rejected provider match cannot remove it.

Distinguish three identities:

- The musical release group identifies an album family.
- The edition/pressing identifies a particular product (format, country, date, label, catalogue number, barcode, matrix/runout).
- The physical copy identifies the thing this person owns.

An external MusicBrainz release or Discogs release is evidence about an edition, never an inventory-copy ID. A barcode is an identification aid; it is neither unique per copy nor reliable proof of a particular pressing. Existing Aède release objects remain the canonical musical catalogue. The feature must not manufacture audio files or pretend that a physical record is a locally playable release.

## Item fields

The initial form asks only for format, artist and title, with an Unknown choice where appropriate. Identification, photographs and advanced details can be completed later. Preserve the difference between an empty field, an unknown fact and an explicit No.

| Area                 | Fields and behavior                                                                                                                                                                                                                 |
| -------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Identity             | Stable inventory ID, artist/title display, edition subtitle, aliases, exact optional MusicBrainz/Discogs release IDs, attributed metadata candidates and explicit confirmation.                                                     |
| Object               | Vinyl, cassette, CD, SACD, DVD-Audio, Blu-ray Audio/video, MiniDisc, reel-to-reel, 8-track, collector box, booklet/book, poster, accessory and Other with a custom label. A hybrid SACD is one physical disc with multiple layers.  |
| Vinyl                | Diameter (7/10/12 inch or custom), speed (33/45/78/custom), colour, picture disc, weight if known, mono/stereo, side labels and matrix/runout for each side.                                                                        |
| Cassette             | Type if known (I/II/IV), commercial/home-recorded status, side labels, case/J-card, duration and recorded programme. User-created tapes need no provider edition.                                                                   |
| Disc/packaging       | Number of discs, jewel case/digipak/gatefold/custom packaging, layers, region where relevant, label/catalogue number, country, edition date and pressing/manufacturing details.                                                     |
| Collector details    | Limited/numbered edition, copy number and total if known, signed status and signer, promo/test pressing/reissue, stickers, obi and inserts. Preserve observed facts separately from an unverified seller claim.                     |
| Condition            | Separate media, sleeve/J-card, replaceable case, booklet and accessories grades; defects; tested/not tested; playback observations and inspection date. Per-disc/side assessment is optional.                                       |
| Ownership            | Owned, borrowed, wanted, for sale, sold, given away, lost/stolen, or archived. Historical records remain after a sale or gift. Wanted items do not count as owned stock.                                                            |
| Location             | Room/furniture/shelf/bin or free text, a stable optional storage-location reference and a private inventory label. A storage location is different from a collector-box parent.                                                     |
| Acquisition          | Purchase/gift/inheritance/trade, acquisition date, seller/shop, price paid, currency, shipping, optional receipt and provenance note. Unknown price is never zero.                                                                  |
| Personal information | Free notes, tags, favourite, personal rating if desired and dated maintenance/inspection events. Ratings for a physical copy must not silently change the album's musical rating.                                                   |
| Loans                | Borrower display name, optional contact, loan date, expected return, actual return, selected contents, return condition and notes; complete history. Borrowed-from records use the same event structure with an explicit direction. |
| Contents             | Parent container, ordered actual child items, expected components, present/missing/unknown counts, separately identified editions and component notes.                                                                              |
| Photographs          | Original cover, back, spine, media/sides, labels, matrix/runout, inserts, defects, signature, receipt and Other; caption, order, date and primary-image choice.                                                                     |
| Digital access       | Zero or more exact source-qualified Aède links, their confirmed equivalence level, current availability and a clear action for choosing another digital edition.                                                                    |
| Value/sale           | Personal estimated value, desired sale price, actual sale price/date/fees, optional provider observations with source/date/currency/type and an exact edition reference.                                                            |
| Custom fields        | A small bounded set of named text/number/date/boolean fields, introduced after the standard model proves insufficient. Avoid implementing a general form builder for the initial release.                                           |

Use integer monetary amounts with an explicit currency and its minor-unit convention, never binary floating-point money or a universal two-decimal assumption. Store dates with their known precision; an edition known only as 1994 must not acquire a fictitious month/day.

## Condition and reversible ageing

Provide the familiar Goldmine/Discogs media and sleeve grades: M, NM, VG+, VG, G+, G, F and P, with clear French explanations. Also admit Unknown, Not graded and Not applicable; sleeve-only values such as Generic/No cover must not be accepted as playable-media grades. A replaceable CD case has its own assessment rather than being folded into the disc grade. Grading is a user assessment, not a measured sound-quality score or automatic price multiplier.

The illustrated view starts with an unchanged cover, then composes independently adjustable transparent layers:

1. Format-specific frame/material: paper sleeve, CD case, cassette/J-card or collector box.
2. Sleeve-edge/corner wear and paper rubbing.
3. Vinyl ring wear, creases, tears or seam wear where selected.
4. Optional fading, yellowing, stains or sticker residue.
5. Case/shell scuffs for CD/cassette materials, independently of the paper artwork.

Each layer has enablement and intensity; compatible layers can be combined. The sleeve grade can suggest a preset, with a visible **Personnaliser l'usure** override and a reset. The object ID plus a retained seed stabilizes the wear pattern across navigation, sorting and computers. The application does not progressively worsen an assessment as calendar time passes.

Keep grade, observed defects and illustration parameters separate. A slider cannot regrade the object. Dirt in an illustration is not a real photograph of damage. Show **Illustration de l'état** where appropriate and provide a **Pochette originale** toggle. Default real photographs to their actual unmodified appearance. Preserve the original artwork bytes, artist/album artwork and audio tags. Render the same cover geometry with/without wear so items and controls do not jump. Keep the subject/title visible, respect the material's aspect ratio, clip textures to the object and avoid random overlays obscuring essential information.

Implement the first renderer as a reusable cover presenter with static local SVG/alpha texture layers and opacity controls. Reuse the existing cover-action positions; add no canvas/WebGL engine, photo-generation service or dependency merely for wear effects. Painting should scale with visible cards, not total inventory. Allow the user to disable illustrated wear globally. Separate actual cover photographs from synthetic display layers in ordinary exports; explicitly illustrated PDFs can label the presentation.

## Boxes, components and multiple copies

A collector box can contain independently tracked vinyl records, CDs, books, posters and accessories. Components can have their own photos, condition, identity and digital links. An expected poster that is missing is a missing component claim, not an owned inventory item.

Example: one numbered collector box contains two vinyl records, one CD, one booklet and one expected poster which is missing. Display **1 coffret, 3 supports audio, 1 livret, incomplet**. The box is not a fourth playable album. Keep the box's purchase price distinct from any allocation to components.

Containment is an ordered acyclic tree with one parent per physical copy. Refuse self-parenting, cycles, cross-owner attachments and moving a child into a descendant. Treat depth/child-count bounds explicitly. Detaching a component preserves its ID, photographs, notes and history. Removing a parent requires a concrete choice to detach or remove its children; no implicit cascading loss.

Loaning a box includes its present contents. Every copy in the loan must be owned or for sale. A new loan may start on the previous return day. Return an outstanding loan before changing ownership. Returning a component closes each completed enclosing box in that loan group on its latest actual return date. Other branches remain outstanding. Keep the expected packing list separate from current completeness and loan availability.

For totals, show collectible units, audio supports and album/edition counts separately. A whole-box valuation covers its children and cannot be added again to their values. An Unknown component value does not make it worthless. Multi-currency totals remain separate unless an explicit dated conversion is available.

## Barcode/scanner flow

Prefer a USB/Bluetooth scanner configured as a keyboard (HID), with an Enter suffix. It uses a focused native input rather than device-specific drivers, a global keyboard hook or a timing heuristic which might intercept ordinary typing. Ordinary typing/paste follows the same path. Hardware layout and prefix/suffix configuration need acceptance on macOS with French/English keyboard layouts.

Provide **Scanner des objets** as an explicit batch mode:

1. Focus the barcode field; Enter creates a bounded pending identification entry.
2. Check the current owner's inventory for existing copies and show **Déjà présent : 2 exemplaires** without silently rejecting a legitimate third copy.
3. Search confirmed local edition metadata first. An explicit Internet lookup can query MusicBrainz by barcode and an optional authenticated Discogs search if that integration is available.
4. Show candidate edition cards with format, country, date, label/catalogue number, track/disc count and cover. One result is still a proposal to confirm, not proof of the pressing. Matrix/runout and catalogue-number search help resolve ambiguity.
5. Confirm the chosen edition or save a manual/unidentified item. Never discard a successful scan because the provider is unavailable or returns no match.
6. Reuse selected defaults (format, location, acquisition date, condition), then return focus for the next scan. Saved copies stay saved if a later entry fails. A visible session list supports retry and deliberate removal of drafts.

Preserve leading zeroes and the raw observed barcode. Validate supported EAN/UPC/GTIN check digits without treating codes as numbers. Expanded UPC-E, supplementary codes, internal Code 128 labels and barcodeless records need explicit handling; never invent a product identity by blindly padding digits. Retain an unrecognized internal identifier as user data rather than submitting an arbitrary URL or guessed provider query.

The same scanner can retrieve an existing copy and help with loan returns or stocktaking. A product barcode matching multiple physical copies requires an explicit copy choice; an optional private unique QR/Code 128 inventory label can select one copy directly. Do not overwrite commercial barcodes. Camera/phone scanning is a later input adapter, with separate permission and device testing; the first version needs only keyboard HID.

Submitting a valid HID/manual scan explicitly initiates edition identification; merely typing or browsing inventory does not. Phémios retrieves candidates automatically for that submitted occurrence, while applying an edition still requires confirmation. Existing-copy counts run independently and never replace edited fields.

Provider work is explicit, rate-limited and cancellable. Identification retries a transient MusicBrainz HTTP 503 once after two seconds using the same rate-limited client; 429, network failures and other refusals are not automatically retried. Persistent busy, rate limit, transport failure and invalid response have separate public error codes, without reflecting untrusted provider text. Provider unavailability must never become an empty edition list. Deduplicate repeated pending provider queries, not physical copies. Recheck the initiating source/account, parental scope and UI intent before accepting a response. In offline mode retain drafts and manual inventory; any queued future network work needs an explicit resume, not a surprise fetch after reconnecting.

## Link to digital playback

Reuse Aède's existing source identities and authorised selection/playback operations. Candidate links can be found using confirmed release IDs; a release-group match means the same album family, not the same mastering/pressing. Matching only artist/title is a suggestion requiring confirmation. Allow one physical object to link to several digital editions, and a box to link per component.

Show **Lire** when the confirmed linked digital edition is currently accessible. Where only another edition exists, label that distinction before playback, for example **Lire la version numérique — autre édition**. Opening the digital Album or Artist view must remain possible independently. Revalidate availability and exclusions at click time; a missing or restricted source gives its ordinary explanation. Do not read vinyl/cassettes through this button or assume a physical CD is inserted. Existing CD Audio drive playback stays a separate operation.

Digitisation tracking can later record Not digitised, Partial, Complete and Needs another transfer, with source/date and exact linked edition. Playback does not itself prove that the user's physical object was digitised. Selling or losing an object must not delete its digital release, and removing the digital release must not delete the physical copy.

## Photographs and durable storage

Use an OS picker and optional drag/drop, copying selected originals into account-private managed assets. Never retain only an external path to a phone, removable drive or Downloads. Do not place personal inventory photos in watched music folders or replace the shared album cover. Preserve ordered captions and a stable primary-photo choice; thumbnail generation can rotate from image orientation without changing the retained original.

Start with admitted JPEG/PNG; add HEIC/WebP only through a verified native decoder with explicit capability and refusal when unavailable. Validate type, dimensions and bounded decoded allocation before processing; suffixes do not establish the format. Stream bounded uploads and generate bounded thumbnails for cards/gallery. Candidate initial limits are 20 photos per item and 20 MiB per original, plus an explicit account-storage quota; qualify them against ordinary phone pictures before freezing the contract.

Assets require the same owner checks as records. Atomic metadata publication must not reference incomplete bytes. Backup/export includes originals, captions, containment, loans, sale history and a manifest, with import preview and conflict handling. Unreferenced staged bytes are disposable; a referenced original is personal data. A missing photograph is an explicit repairable condition, never a reason to discard its inventory record. Restore must preserve copy IDs and borrower history.

## Loans and lifecycle

The item detail has **Prêter**, **Retourner** and **Historique** actions, with a **Prêts** filtered view for due/overdue items. Returning records actual condition and incomplete components. Keep the distinction between overdue, returned and lost. Dates do not silently return an item. In-app reminders are sufficient initially; email, messages, calendar writes and contact synchronisation require a separate explicit feature and authorisation.

Archive a sold/gifted/lost object rather than destroying its provenance by default. A deliberate permanent deletion names the affected item/photos/children and remains separate from ordinary state changes. A sale records the user's actual amount and date; it does not automatically publish a marketplace listing or transfer any borrower/receipt information.

## Price research and resale

Display distinct facts: **Prix payé**, **Prix demandé**, **Observation du marché**, **Estimation personnelle** and **Prix de vente obtenu**. A current listing is an asking price, not a completed sale or an estimated net return. Provider observations must identify the exact edition, currency, date, condition basis, observation type and source link. Absence is **Non disponible**, never zero. No provider refresh overwrites the user's own amount.

Discogs is the first provider candidate because its catalogue, grading and collection workflow concern the same objects. Its API terms classify marketplace data/pricing suggestions as restricted, impose usage conditions and limit stale display. A public Discogs collection valuation is not proof that the same historical-sales data is exposed to an application. The developer documentation returned HTTP 403 during this study; exact pricing endpoints, account/seller requirements and product eligibility remain an integration spike, not an implemented promise. Keep own valuations durable and provider caches disposable under their applicable display/retention rules. Do not build an unrestricted historical price database or archive expired provider quotes into backups/PDFs by assumption.

eBay Browse is a candidate source of active listings through its approved API. Its public documentation says Marketplace Insights is restricted and not open to new users; completed-sale access cannot be a baseline promise. A deliberate link to the exact edition's external marketplace page and a manually entered estimate remain useful even when an API is unavailable. Do not scrape restricted pages to fill a missing capability.

Offer a **Consulter les prix** action, with a visible provider/configuration state and timestamp. Initial integration must prove a real authorised lookup and accurate empty/error handling before being advertised. Fees/shipping and currency conversion are separate known inputs; do not invent a universal haircut or infer a valuation from condition alone. Totals show coverage, for example **18 objets estimés sur 32**, and exclude double-counted box components.

## Phémios views and interactions

| Surface             | Proposed behavior                                                                                                                                                                                         |
| ------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Collection physique | Cover/list display, format chips, search, sort, paged results, Add and Scan. Filters include location, condition, loan status, owned/wanted/sold, incomplete boxes, duplicates and digital availability.  |
| Item card/row       | Format and state labels, original/illustrated cover, precise copy identity, loan indication and the shared actions. Reuse Play and navigation conventions; reserve container actions for the item detail. |
| Item detail         | Cover/photos plus a concise summary; tabs or sections for Edition, Condition, Contents, Photos, Acquisition/value and Loans/history. Progressive disclosure keeps initial entry short.                    |
| Digital Album       | A compact **Mes exemplaires physiques** section with format, grade and location, linking to each copy. A digital-only album remains independently usable.                                                 |
| Artist              | Optional physical holdings beside owned digital editions, with separate counts and a same-owner link. Physical ownership does not alter digital missing-album claims.                                     |
| Loans               | Outstanding/overdue/returned filters and exact-copy return actions; returning a filter/list view preserves scroll and selection.                                                                          |
| Home/statistics     | Optional hidden-by-default widgets for recent physical acquisitions, overdue loans and inventory composition; price coverage and currencies remain explicit.                                              |
| Import/export       | CSV preview/mapping and JSON-plus-photo archive; Discogs/CLZ import is a later tested adapter. Never interpret the same pressing row as proof that two exports describe the same physical copy.           |

Account/source changes retire editors, scanner responses, photo loads and pending saves. Keep the current draft recoverable under its original owner without publishing it to another login. The collection remains account-private even on a shared Aède engine. Future explicit sharing can add scoped read access, but is not implied by family membership or public catalogue visibility. Auditor/read-only and parental admission must follow an explicit core/server contract.

## Engineering boundary

- **aede-core** owns copy IDs, schema/validation, containment, condition rules, loan and sale state, revisions, migration and import/export. Ordinary browsing and edits require no provider. Preserve the established personal-data/backups invariants; inventory is durable user data rather than cache or an album tag.
- **aede-server** owns account/role/parental admission, paged inventory/filtering, conflict-checked writes and private asset transport. Proposed capability: `physical_collection_v1`. Proposed route family: `/api/me/v1/physical-items`; exact routes and limits need API design alongside implementation. Never accept an arbitrary owner or filesystem destination from a client.
- Existing **provider adapters** own explicit MusicBrainz/CAA acquisition, identity evidence and service throttling; a future Discogs price adapter has a separately verified capability. Reuse them rather than calling an unrestricted fetch from a cover component.
- **Phémios core/native** owns the selected file picker/read and bounded decoding where necessary; typed desktop IPC carries the initiating account/source. No database or second inventory rule engine in the WebView.
- **Phémios UI** owns forms, scanner input, cover layers, editing feedback and canonical playback/navigation actions. It does not infer domain identities, expand boxes for accounting or calculate which private records another account can see.

Persist records under the existing account-owned personal-data architecture, with an additive optional collection and managed asset references or a specifically versioned inventory store integrated into the same backup transaction. Choose that physical storage after checking actual personal-store size/migration costs. No new storage engine/product dependency is justified by this proposal. An older writer must preserve or explicitly refuse data it cannot round-trip; silently stripping inventory is unacceptable.

The existing SQLite catalogue remains a projection of music files. Inventory copies can be linked to it without requiring their source folder to exist. Paginate/filter in the owner store/index; do not download an entire collection merely to compute one page. Reuse optimistic revisions and single-writer admission. All externally obtained metadata keeps provenance and user-reviewed overrides.

## Delivery slices and acceptance

These slices describe the product direction. The delivery record above is authoritative for the current implementation:

1. **Durable inventory:** migration/backups and copy CRUD; formats, edition metadata, separate grades, notes, tags, location, acquisition, manual photos, containers, loan history, digital links and the Library views. Include a simple tested reversible wear preset.
2. **Rapid entry and visual refinement:** HID batch capture, barcode validation/local lookup, explicit MusicBrainz candidate selection, expected contents/completeness, unique inventory labels, configurable wear layers, stocktaking and structured CSV/archive import/export.
3. **Provider-dependent resale tools:** real authorised Discogs/eBay access qualification, attributed fresh price observations, personal estimates and sale records, covered-value totals and optional resale/insurance PDF. The first two slices must work independently of this service access.

Minimum behavioral acceptance includes:

- Create two copies of one pressing, edit/loan one, and prove the other is unchanged.
- Restart/rescan/restore a backup without losing IDs, notes, photos, contents or loans.
- Keep another account's records and assets inaccessible; reject late results after login replacement.
- Scan a leading-zero barcode twice; flag existing copies while allowing deliberate additional ownership.
- Handle malformed/unknown/ambiguous barcodes, no Internet, provider refusal and a cancelled batch without losing saved entries or guessing a pressing.
- Link to an exact digital edition, distinguish an alternate edition, respect exclusions and report a removed/restricted source before playback.
- Reject containment cycles/cross-owner moves; detach a child without deleting its history.
- Loan a full box, return it incompletely, and refuse overlapping component loans.
- Preserve the clean cover bytes; ensure grade and wear controls stay independent and visually stable at wide/narrow sizes with keyboard access.
- Add photos from a removable location, remove that source and still view/restore the retained originals; reject malformed/oversized assets without losing the item.
- Show price source/type/currency/age, unavailable values, mixed currencies and partially priced inventory; count a valued box once.
- Preview imports, preserve unknown fields or refuse unsupported versions, and prevent stale edits from replacing another session's change.

Native HID scanners, keyboard layouts, phone-photo decoding and physical pressing identification need actual hardware/media acceptance. Mock fixtures and source tests alone do not establish them.

The ignored `explicit_physical_barcode_provider_probe` is an opt-in, public-provider transport check. Run it with `AEDE_PHYSICAL_BARCODE_PROBE=<valid EAN/UPC> cargo test -p aede-server --features fetch explicit_physical_barcode_provider_probe -- --ignored --nocapture`. It performs a real MusicBrainz request through Aède’s identified/rate-limited client and checks exact-barcode candidates, without opening a private inventory or writing a copy. It remains outside offline gates. The 0602557932447 probe returned one Master of Puppets / Metallica edition, represented by MusicBrainz as the equivalent UPC 602557932447; this does not certify the user’s physical pressing.

## Research references

Checked against primary sources on 2026-11-26. These are feature inspirations and integration constraints, not dependencies or a reuse licence for their UI/assets.

- [CLZ Music](https://clz.com/music): barcode/title entry, cover/track metadata and collection organisation; [CLZ loan management](https://clz.com/music/web/whatsnew/2018/05/23/new-use-music-connect-to-keep-track-of-loaned-albums): due/return dates, history and return by scanning.
- [MusicBuddy](https://www.kimicoapps.com/musicbuddy): barcode input, borrowed/lent records and wish lists.
- [Discogs collection](https://support.discogs.com/hc/en-us/articles/360007331534-How-Does-The-Collection-Feature-Work): folders and explicitly approximate valuation; the site's sale-history valuation must not be assumed to be an available API response.
- [Discogs grading](https://support.discogs.com/hc/en-us/articles/360001566193-How-To-Grade-Items): separate media/sleeve guidance across vinyl, CD and cassette.
- [MusicBrainz release](https://musicbrainz.org/doc/Release) and [API search](https://musicbrainz.org/doc/MusicBrainz_API/Search): edition identities, media and barcode/catalogue-number search.
- [Discogs API terms](https://support.discogs.com/hc/en-us/articles/360009334593-API-Terms-of-Use): catalogue versus restricted marketplace data and display/retention conditions; [developer reference](https://www.discogs.com/developers/), not retrievable by this study's browser.
- [eBay Browse](https://developer.ebay.com/develop/api/buy/browse_api) and [Buy API filters](https://www.developer.ebay.com/api-docs/buy/static/ref-buy-browse-filters.html): active-listing discovery and restricted Marketplace Insights access.
- [Zebra keyboard-HID defaults](https://docs.zebra.com/us/en/scanners/general/sp72-prg/r-sp72-default-parameters.html): keyboard scanner mode; real configured device acceptance remains necessary.

Cover provenance admits exact Cover Art Archive release URLs and the explicit release-group illustration fallback. Both remain canonical ID-only HTTPS sources; accepting the fallback does not claim that the cover identifies the actual pressing.
