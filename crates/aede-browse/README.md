# aede-browse

Shared, offline list behaviour for Aède and Zénodote. Both products supply their own fields, trusted evidence, membership rules, counts and output formats.

- `sort_rows` caches each row’s measure and keeps the secondary key ascending when the primary order is reversed. Sort the complete selection before pagination.
- `edition_navigation` counts distinct IDs and returns links in ID order. A group page links to every member. A detail page omits its own link. Callers supply the release group or work membership, visibility and preference policy.
- `GenreWeights` counts genre keys once per visible person and compares two profiles by weighted cosine similarity. Callers choose broad categories to discount. The result includes a display name for the strongest common genre. `nearby_years` tests whether any two years are at most five years apart. Each host supplies its own credits, ranking rules, examples and explanations.
- `areas` groups reported names by case, keeps distinct codes separate and offers collision-free initials. Code comparison ignores ASCII case. Initials are checked in their displayed form. Supply a deterministic input order. The group retains every association so callers can deduplicate their own tracks, editions or files. Codes and names come from the host. This library includes no geographic dictionary.

The only dependency is [aede-query](../aede-query/README.md) for the matching keys.
