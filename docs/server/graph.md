# Genres, labels, works and editions

These graph-navigation routes use the [common page and selector rules](http.md). GET returns HTTP 200 on success; HEAD validates the same parameters and returns the same status/headers with no body. Detail relationships are complete arrays, not paginated lists. Data comes from the local catalog, never an automatic web lookup.

## GET /api/v1/genres

Parameters: `q` or `name` (normalized name substring), `sort=catalog|name`, `order=asc|desc`, `offset`, `limit`.

```sh
curl --get 'http://127.0.0.1:8787/api/v1/genres' --data-urlencode 'q=jazz'
```

Each page item contains `kind:"genre",reference,name,release_count,track_count`. The counts describe graph links, not whether every file has an explicit genre tag. A direct genre link to an empty edition contributes to `release_count` and the genre detail’s `releases`, with zero tracks. No match is an empty page. Passing both text selectors, duplicate parameters or an unsupported sort gives 400.

### HEAD /api/v1/genres

Same filters, without page JSON; `curl -I 'http://127.0.0.1:8787/api/v1/genres?limit=1'`.

## GET /api/v1/genre

Exactly one `ref` or `name`; no pagination.

```sh
curl --get 'http://127.0.0.1:8787/api/v1/genre' --data-urlencode 'name=Jazz'
```

Returns `kind:"genre",reference,name,releases,tracks`. Track links include inherited album genres, so a track can appear without its own genre tag. Follow references with `/album` and `/track`. Ambiguous names return 409/candidates; absent genres return 404.

### HEAD /api/v1/genre

Same selection/status, with no detail body.

## GET /api/v1/labels

Parameters: `q` or `name`, exact case-sensitive `mbid`, `sort=catalog|name`, `order`, `offset`, `limit`.

```sh
curl --get 'http://127.0.0.1:8787/api/v1/labels' --data-urlencode 'q=Blue Note'
```

Each item is `kind:"label",reference,name,mbid,release_count`; `mbid` can be null. This is the catalog's labels, not a label biography or an automatic Discogs request. No matches gives an empty page; unsupported/duplicate parameters give 400.

### HEAD /api/v1/labels

Same list validation with no body; `curl -I 'http://127.0.0.1:8787/api/v1/labels?limit=1'`.

## GET /api/v1/label

Exactly one `ref` or `name`; no pagination.

```sh
curl --get 'http://127.0.0.1:8787/api/v1/label' --data-urlencode 'name=Blue Note'
```

Returns `kind:"label",reference,name,mbid,releases`. Follow each album reference for its local edition. Missing labels return 404; ambiguous labels return 409 with candidates. This endpoint does not return every prose panel shown by the CLI.

### HEAD /api/v1/label

Validates the same label selection and omits its JSON body.

## GET /api/v1/works

A work is a composition, distinct from a recorded interpretation. Parameters: `q` or `name` (title substring), exact `mbid`, `sort=catalog|name|title`, `order`, `offset`, `limit`. `name`/`title` sorts are aliases.

```sh
curl --get 'http://127.0.0.1:8787/api/v1/works' --data-urlencode 'q=Concerto'
```

Items contain `kind:"work",reference,title,mbid,recording_count`. Only works represented in the local graph appear. A fetched work claim alone does not create a local work. No result means an empty page, not proof that the composer never wrote it. Invalid parameters return 400.

### HEAD /api/v1/works

Same parameters/status without JSON; `curl -I 'http://127.0.0.1:8787/api/v1/works?limit=1'`.

## GET /api/v1/work

Exactly one `ref` or `name`; a MusicBrainz work identifier may be passed through `name`. No pagination.

```sh
curl --get 'http://127.0.0.1:8787/api/v1/work' --data-urlencode 'name=Concerto'
```

Returns `kind:"work",reference,title,mbid,recordings`. The array links local interpretations of that work; follow `/recording` and then `/track` to reach files. 409 means several compositions matched; 404 means none is represented locally. No missing work is fetched by this request.

### HEAD /api/v1/work

Same selection and errors, no detail body.

## GET /api/v1/release-groups

A release group describes an album identity shared by its editions, while a release is a particular local edition. Parameters: `q` or `name`, exact `mbid`, `sort=catalog|name|title`, `order`, `offset`, `limit`.

```sh
curl --get 'http://127.0.0.1:8787/api/v1/release-groups' --data-urlencode 'q=Back in Black'
```

Items contain `kind:"release_group",reference,title,mbid,release_count`. `release_count` counts the local editions linked to this identity, not all editions worldwide. No result is an empty page; conflicting/unsupported parameters give 400.

### HEAD /api/v1/release-groups

Same validation and headers/status only; `curl -I 'http://127.0.0.1:8787/api/v1/release-groups?limit=1'`.

## GET /api/v1/release-group

Exactly one `ref` or `name`; MusicBrainz identifiers can be supplied as `name`. No pagination.

```sh
curl --get 'http://127.0.0.1:8787/api/v1/release-group' --data-urlencode 'name=Back in Black'
```

Returns `kind:"release_group",reference,title,mbid,releases`. Follow each reference through `/album` to compare local editions. Ambiguity returns 409/candidates, absence 404. This is neither the external full discography nor a missing-album calculation.

### HEAD /api/v1/release-group

Same entity resolution and status without JSON.

Next: [Inspection and compatibility routes](inspection.md).

## GET /api/v1/music

Supply an exact `ref` of kind `recording`, `work`, `release_group`, or `artist:mbid:<UUID>` for a contributor retained only through trusted credits. The card contains a title, optional MBID, and bounded groups of linked tracks, recordings, works, parents, ordered movements or editions. Recordings may expose ISRC; work and recording cards expose eligible enriched credits. A parent known only through a trusted part-of-work relationship can be opened by its exact work MBID. No request fetches new provider data or adds an entity to the catalogue.

Linked works, parents and movements use the same readable title as their detail card. A unique local title takes priority, followed by the newest readable direct source title, then a readable title from a trusted parent relationship. Excluded credits cannot supply contributor groups or track participations. A contributor known through an independent trusted membership still has a card.

The `music_group_pages_v1` capability adds independent pages of 100 rows to every musical card group. Supply `group=tracks|recordings|works|parents|movements|editions` and the desired `offset`. An offset greater than zero requires the previous group `revision`, a 16-character hexadecimal string. Each group returns `total,items,offset,limit,revision`. A changed group returns 409 and can be reopened from offset zero without a revision. The legacy artist participation `offset` query without a group keeps its original contract.

The revision accepts either case for hexadecimal letters.

A recording or release-group reference that matches several retained local identities returns `409 ambiguous_entity` on both the musical card and relations routes. An exact `recording:local:…` reference remains usable when recordings share a MusicBrainz identifier.

## GET /api/v1/relations

The `music_relations_v1` capability accepts one exact artist, album edition, track, recording, work, release-group or label reference. It returns `{reference,title,items,truncated}`. Each item carries a typed `reason`, its target `reference` and `title`, a short `detail`, nullable `source`, and a bounded `evidence` list. A collaboration carries up to three local tracks on which both artists have a performing credit. A work credit can point back to the work that supports it. Memberships retain periods and attributes from trusted claims. The catalogue and source policy used by the detail routes also applies here. Results are a neighbourhood preview; the largest groups and the visible graph need not include every neighbour. Opening a view performs no enrichment.

The membership limit counts only rows with a navigable destination. The artist detail can also show memberships whose retained identifiers have no destination.

Matching periods reported by different providers retain both attributions. Reciprocal views from the same provider can still collapse to one row.

A contributor identified only through MusicBrainz can follow a trusted membership back to its local band. Direct edition credits link to the exact edition and retain their source and role. The track participation page continues to group editions based on credited tracks.

Label and release-group neighbourhoods use only catalogue relationships and remain readable when the separate source store is unavailable.
