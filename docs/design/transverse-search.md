# Transverse search

Status: implemented in source for one local and one remote engine. The `global_search_v1` capability advertises the authenticated endpoint; deployment requires updated engines and a compatible client. Additional remote engines and streaming catalogues remain in the separate source-namespace design.

## User contract

The application header should submit a global search into a dedicated results workspace, independently of the view from which it was opened. Preserve the origin view, filters and scroll position for Back. Existing view filters remain available and explicitly labelled as filters.

Show a bounded All preview grouped as Artists, Albums, Tracks, Collections/playlists, Radio and Podcasts. Each group has a count or an explicit unknown count and its own More action/page. Type and source selectors narrow the results without changing the query. Results keep their artwork, exact edition/track identity and source through navigation, Play, queue additions and personal actions. Credit/name aliases and diacritics belong to the existing Aède matching semantics, not a second client matcher.

## Shared ownership

1. `aede_core::search::catalogue` reuses the graph/query evaluator for literal, case/accent-insensitive matching, including credits, labels, genres and current-owner annotations. It never parses the submitted text as query syntax. Artist names, sort names and aliases and private collection names share the normalized matcher. Administrator display overrides add searchable names without hiding the original local sort names or aliases. Exact normalized titles precede other matches; normalized title and stable identity break ties. The API in [personal resources](../server/personal.md#global-search) returns bounded groups, rather than all tracks for client-side matching.
2. Phémios submits the header into `#/search?q=…`. Its grouped overview shows up to eight hits per kind and source, with separate type/source filters and fifty-item music pages per origin. Completed origins are presented immediately, independently of a slower origin. Failures are labelled; replaced account/catalogue/query scopes cannot dispatch subsequent private stages or publish late results. Duplicate editions retain distinct source identities. Result caches are bounded, memory-only and partitioned by account/catalogue generation. Extend beyond the current local-plus-one-remote topology only with [streaming and federation](streaming-and-federation.md).
3. M3U search reuses the existing private/shared-file inventory and playback-selection readers. Explicit Internet scope reuses the existing radio and Apple podcast gateways without a second provider implementation. Radio pages retain provider offsets; podcast search admits up to 200 shows. Selecting a podcast opens its existing RSS preview, never subscribes automatically. Submitting local-only text sends no provider requests; selecting Radio or Podcasts enables the visibly checked external scope. Public results remain separate from actual playback availability. No Qobuz/TIDAL search is advertised before approved adapters exist.

The provider gateway may remain a client-native boundary for radio/podcasts already owned there. Catalogue semantics, music source identity and future streaming account/playback rules belong to Aède and must not be reimplemented in each App. No provider credentials, search tokens or private result bodies belong in exported diagnostics.

Canonical work/recording/release-group matching and local track expansion share `aede-core::search::musical`. Individual musical searches return an opaque collection rule for their complete result set, not just the current page. Phémios offers the existing intelligent/frozen creation dialog beside Refresh in its search header. Each connected origin retains its own account-bound action and rule; a collection never silently mixes private accounts. Radio, podcast and M3U provider searches do not acquire a catalogue-rule conversion through this change.

A query consisting only of symbols, such as `?`, matches the literal spelling in catalogue titles, collection names and supported text fields. Exact titles rank first. A collection created from those results reevaluates the same literal search.

## Spelling fallback

Inspired by [Dominik Powirski (@Szpieg0), Aède #5](https://github.com/craft-and-code/aede/pull/5) and [Phémios #9](https://github.com/craft-and-code/phemios/pull/9). Phémios requests the optional fallback only for submitted text. Aède first checks all requested groups in the current library before pagination. If empty, it compares visible artist names, sort names and aliases, album titles and track titles with [the shared spelling matcher](../../crates/aede-query/README.md). Each kind retains its best 50 names, ordered by edits, extra words, title and ID. Suggestions preserve normal references and cannot create an unrelated collection. No automatic action opts in.

## Acceptance

Core and real-HTTP regressions cover literal punctuation, aliases, graph fields, private annotation/collection isolation, authentication, pagination and malformed requests. Client tests cover per-origin offsets, source identities, partial progress, retired scopes, bounded routes and private cache replacement. Storybook exercises the actual global header and grouped renderer, duplicate titles across sources and exact Play callbacks. Provider live availability, installed native wiring and physical sound remain separate from source/fixture checks; no App rebuild is implied.
