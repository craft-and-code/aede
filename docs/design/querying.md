# Querying

**A query language is an interface, not a storage engine.** The grammar evaluates against the in-memory catalog independently of persistence. SQLite remains a measured M2 decision; changing storage must preserve query meaning.

The [`aede-query` library](../../crates/aede-query/README.md) owns tokenization, the boolean expression tree, depth and part limits, comparisons and text folding. Aède resolves terms as it parses them and maps this tree into its existing public `Query` type. The `aede_core::query` entry points retain the collection document formats and music-specific fields, including exact identifiers and duration units. Zénodote uses the same parser with its own book fields. Neither catalogue depends on the other's application core.

Where things actually stand:

| Capability                       | Today                                                                                                                               |
| -------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------- |
| Several criteria at once         | Yes; nested brackets/negation are bounded to 128 levels                                                                                                          |
| Filters                          | Yes, per command, each refused where it means nothing                                                                               |
| Numeric and date ranges          | Yes: `year:1990..1999`, `duration:..3:30`, `rating:>=4`                                                                             |
| Sorting                          | Yes on `query`, `collection` and command listings; supported keys depend on the result                                                               |
| Pagination                       | Yes: `--limit`, `--offset`, `--all`, through one `Window`                                                                           |
| Aggregation and statistics       | Yes: `stats`, `years`, and counts, durations and sizes on every listing                                                             |
| Search on user tags              | Yes: `tag:`, `rating:`, `loved`, `note:`, and their `album.`/`artist.` forms; `aede search <text> --notes` reads the notes as prose |
| Search on relations              | Yes: `artist:` is any credit, and `composer:`, `producer:`, `performer:`… ask who did what                                          |
| `AND` / `OR` / `NOT`             | Yes                                                                                                                                 |
| Saved queries, smart collections | Yes: `aede collection <name> --query "…"`                                                                                           |

**The options are shorthand for the grammar, not a second implementation.**
`aede albums --genre metal` builds `genre:metal` and hands it to the one
evaluator; a test walks both doors to the same room and demands the same
answer.

One mapping there is a decision rather than a transcription, and it is the kind
that would have gone unnoticed: **`--artist` on an album listing means the
album artist**, so it becomes `albumartist:` and not `artist:`. Mapping it the
obvious way would quietly have started listing every album an artist guests on
as one of their own. No end-to-end test could have caught it either — the
reference library holds nobody who guests on somebody else's record — so the
decision is tested where it is taken, on the expression the options build.

`aede track` went the same way, and its mapping needed the grammar to be
expressible at all: `--artist` there matches **either** a credit **or** the
album's own artist — a track "by Miles Davis" should be found on a Miles Davis
album whether or not he is credited on that particular piece. That is an `OR`,
which is exactly what no pile of options could ever say.

Two things stay outside the grammar, on purpose rather than for want of time.
**`artists --role`** answers about _artists_, and the grammar answers about
tracks; folding one into the other would lose the question, since "who is
credited as a producer" is not "who appears on the tracks that have a
producer". A second domain would need its own fields, and inventing it for one
option would be the wrong trade. **`artist --with`** already goes through a
single model function rather than a filter loop of its own, so routing it
through a query string would add indirection without removing duplication —
and `performing:` now lets anyone ask the same question in the grammar.

Ranges and boolean composition are implemented by the shared grammar:

```
genre:metal year:1990..1999 rating:>=4 -label:earache
(artist:ozzy OR artist:dio) played:0
```

The rule that keeps it from becoming a second implementation: **every existing
option is sugar for one term of the grammar.** `aede albums --genre metal`
parses to the same query as `genre:metal`, and there is one evaluator. Options
stay for the common cases, because `--genre metal` is nicer to type than a
quoted expression, and nothing is duplicated.

A **saved query is a smart collection**, and a smart collection is a selection —
which is already the thing `--csv` and `--m3u` render and the thing M3's queue
consumes. "Every 5-star metal album I have never played" becomes a playable
collection with no new machinery at all. That closure is the reason to define
the grammar early rather than bolt filters on for another year.

Numeric bounds must be finite and nonnegative; ranges need an ordered bound. Duration seconds in `minutes:seconds` stay below 60. Operators require an expression on both sides. Empty JSON selections produce `[]`; empty CSV selections preserve their column header.

Quoted-empty conditions are explicit `All` predicates, including under parentheses and boolean operators. Keeping their token preserves the visual editor’s existing `all` node in groups, negations and browse criteria, without simplifying away conditions. Empty groups and fields lacking a value, such as `title:""`, keep their existing validation; nesting, unknown-field and collection-size budgets remain unchanged.

## Exact selected entities

`member:="release:…"`, `member:="artist:…"` and `member:="track:…"` select exact canonical catalogue identities. Release membership follows placements; artist membership includes local release/track credits and resolved enriched credits. This field accepts exact references only and does not normalize their case or match display names. Boolean composition, personal scopes, numeric comparisons and collection evaluation retain the same engine. The visual schema advertises only the exact comparison for this field.
