# Discogs — label profiles and future styles

**Status:** A label-profile fallback is implemented for `aede label <name>` when no Wikipedia biography is available. The explicit `fetch --discogs` pass also exposes this fallback to administrative desktop jobs. Release styles remain deferred.

A completed batch with unavailable labels remains a nonzero final result, while the combined fetch dispatcher continues subsequent artwork passes. A provider rate limit remains a stopping error. Previously saved profiles are retained in either case.

A usable Discogs link retained in a trusted MusicBrainz label claim is sufficient for a profile read, including the explicit batch, even when no MusicBrainz ID is available. If the link itself needs completion, the MusicBrainz request requires a valid UUID from the selected local or retained identity. Malformed selectors are refused before HTTP access, preserving stored claims and reviews. Rejected claims remain ineligible to supply the link, and dry runs perform no requests or source writes.

The label page follows the Discogs URL attached to the MusicBrainz label on each visit unless `--offline` is given. It never searches Discogs by name and never treats a name match as an identifier. A response must repeat both the numeric label ID and the expected name before its profile is stored in `sources.json` as a distinct `discogs` claim. A failed check does not erase the stored copy; the label page shows it with an update notice, while other readers and exports hide copies older than five hours. The display puts “Data provided by Discogs.” and a link to the label page beside the text. Discogs provides the original profile, normally in English; its French website does not translate that field. Discogs markup is rendered as plain text: linked labels and artists are looked up by Discogs ID and shown by name, independently of the local catalog, and presentation tags are removed. The original markup is kept to avoid repeating linked-entity requests while their names remain fresh for the same profile and unchanged markup. Reuse preserves the original linked-name observation date, so repeated profile-only checks cannot extend their lifetime indefinitely. Expired names and stored unresolved artist codes are resolved on the next successful visit. No images are fetched.

The display preserves the profile's source line breaks and blank lines, wrapping long lines individually. The label-code line is emphasized in bold when terminal styling is enabled. This also applies to stored profiles without another lookup.

A malformed saved Discogs link can be replaced by a valid link from an exact MusicBrainz lookup. A malformed link returned by that lookup leaves the earlier claim and review intact. The label name check preserves literal punctuation when normalization yields an empty name.

Cached prose and resolved link names are reused only when the profile is trusted and its identity and age still qualify. A profile containing only presentation tags cannot replace readable stored text. The CLI label page shows the provenance and review status of an untrusted biography. The body is displayed once the source claim is trusted, with the existing update notice when applicable.

The terminal shows an animated loading line during MusicBrainz and Discogs requests, including rate-limit waits and linked-name lookups. The line is cleared on success or failure; redirected output contains no animation.

## What it would bring

Ranked by what this catalog does not already have.

|               | MusicBrainz        | Discogs                                                                                                    |
| ------------- | ------------------ | ---------------------------------------------------------------------------------------------------------- |
| **Styles**    | nothing equivalent | a two-level taxonomy — a broad `genres` list and a specific `styles` list — filled on almost every release |
| **Credits**   | uneven             | producer, engineer, mixing, mastering, photography, per release and per track                              |
| **Pressing**  | label only         | label, catalogue number, country, format (180 g, reissue, promo…)                                          |
| **Cover art** | —                  | out of reach: images need authentication and are not openly licensed                                       |

**Styles are the only one where Discogs systematically beats MusicBrainz.** The
comparison machinery for it already exists: `sources::verdict_set` compares two
sets of genre-like strings and reports overlap rather than equality, which is
exactly the shape a style list has.

## The part that was expected to be hard, and is not

The note that held this back said Discogs "needs an API token design". It does
not, and the reason is worth writing down because it generalises.

Discogs requires authentication for **search**. It does not require it for a
**lookup by identifier** — artist, release, master and label all answer
unauthenticated. And this program never needs to search, because it already
holds the identifiers: MusicBrainz returns a `discogs` URL relationship, Aède
already asks for `url-rels` on every artist lookup, and
[`sources::ArtistFacts::discogs`] has been storing that address since M1.1. It
is printed by `aede sources --whence`.

So the route in is:

```
MusicBrainz artist  →  relations[] type "discogs"  →  discogs.com/artist/12345
                                                      api.discogs.com/artists/12345
```

Which buys three things at once:

- **no search**, therefore no token on the critical path;
- **no name matching** — arriving by identifier means `Confidence::Identified`
  rather than `Matched`, the difference between a value that can be displayed
  and one that has to be read twice;
- for albums, the same route needs **one word** added to
  `musicbrainz::RELEASE_INCLUDES` (`url-rels`).

The general shape, worth remembering beyond this page: **before designing
credentials for a service, check whether the identifiers you already hold let
you skip the endpoint that demands them.**

## The service's terms, as of September 2026

- **Rate limit:** 25 requests per minute unauthenticated, 60 authenticated,
  over a moving 60-second window. `X-Discogs-Ratelimit` headers report usage.
  Note that unauthenticated is _slower_ than MusicBrainz's one per second.
- **User-Agent:** mandatory and must identify the application. A default `curl`
  or browser string is explicitly refused.
- **Authentication**, when wanted: a personal access token is the simple form —
  a `token=` query parameter or an `Authorization` header. OAuth 1.0a exists for
  applications acting on behalf of other users, which this is not.
- **Licence:** label notes are listed as CC0 data. Images are restricted data;
  the label-profile fallback does not fetch them.
- **Freshness and attribution:** the API terms prohibit displaying data more
  than six hours out of date and require a linked “Data provided by Discogs.”
  notice. Aède uses a five-hour display window and retains the fetch timestamp.
  The terms also say not to keep cached content longer than needed. Aède drops
  expired Discogs profiles from general read views and exports, while retaining
  the local copy across unrelated writes so it can be refreshed on the next visit.
  The label page deliberately shows that retained copy with an update notice
  when a refresh is unavailable. If the source has changed and the copy cannot
  be checked for more than six hours, this requested offline fallback may not
  satisfy Discogs' display limit; a notice cannot substitute for revalidation.

Sources: <https://www.discogs.com/developers/>, <https://support.discogs.com/hc/en-us/articles/360009334593-API-Terms-of-Use>

## What implementing it would look like

Sketched, not decided.

1. `fetch --styles` (or `--discogs`), a second pass over what `fetch` already
   stored, in the shape `--summaries` and `--discography` already have.
2. One request per album, at the service's rate: roughly five minutes over a
   hundred-album library with no token, two with one.
3. A `discogs` source in `sources.json` for release styles, alongside the label
   profiles now stored there. The store is keyed on source name already.
4. Styles into a new field on `ReleaseFacts`, compared with the tag by
   `verdict_set` and shown in the `sources` panel like genres.
5. A token, if wanted at all, as an **optional** `AEDE_DISCOGS_TOKEN`: it works
   without one and goes faster with one. No secret is written to disk by this
   program.

## Why release styles remain set aside

Three sources are already fetched — MusicBrainz, Wikipedia, the Cover Art
Archive — and each one is a rate limit to honour, a shape to parse, a licence
to carry and a set of failure messages to word. A fourth earns its place when
somebody wants what only it has. Styles are a real gap; nobody has yet said it
is a gap that hurts.


## Explicit batch acquisition

`fetch --labels --summaries --discogs` identifies labels, tries Wikipedia, then acquires the remaining identifier-linked profiles. The Discogs flag alone uses already identified labels; it never searches Discogs by name. Names/folder scopes narrow labels like the existing labels pass. `--dry-run` previews without HTTP or writes; profiles younger than five hours are reused unless `--full` asks again. A failure stops explicitly with completed source writes preserved. One Discogs client retains its 2.5-second throttle across all label and linked-name requests in the entire run, separately from the MusicBrainz client. HTTP 429 stops immediately and persistent 503 exhausts the existing bounded backoff. No API key is required for these ID lookups; no images or audio tags are modified.

Native label GET only displays trusted retained profiles within the existing freshness contract. Phémios requests enrichment explicitly and shows the linked attribution beside Discogs prose.

An explicit administrative image preview tries the primary Discogs image first. If that file is missing, oversized or unreadable, Aède can use the listed thumbnail or another image from an approved Discogs host. Each response stays within the preview bounds. The lookup tries at most four distinct image addresses and stops on a provider throttle.

The acquisition path also checks the exact MusicBrainz label review before following its Discogs URL. Completing a missing link can reveal a redirected canonical identity with a different decision, so acquisition checks the retained identity again after that completion. A pending, rejected or conflicting claim cannot publish a new independent Discogs claim, including through the online CLI label page; review the MusicBrainz identity first. Verified MusicBrainz evidence and earlier independent profiles remain stored when this check refuses acquisition. Acceptance keeps the original MusicBrainz match confidence. The independent Discogs lookup is identified by its exact numeric ID and confirmed name, making its profile displayable without inventing a second review; an explicit existing Discogs rejection still takes precedence. Older approximate Discogs copies become identified only after an explicit refresh, with no automatic migration. Release-derived label IDs must likewise come from a trusted release claim before the labels pass can promote them into an identifier lookup.

An ordinary label visit or batch skips an exact rejected Discogs profile even when no cached copy exists or the copy has expired. `label --online` and `fetch --discogs --full` can retry the transfer while preserving that review. A profile containing a link to its own label uses the name already validated in the profile response and needs no second lookup for that name.
