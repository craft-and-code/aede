# aede-query

A dependency-free Rust library shared by Aède and Zénodote. It parses catalogue expressions into `Expression<T>`. Each consumer implements `FromCondition` for its own term type, so unsupported fields fail during parsing. The library does no file, database or network I/O.

- Adjacent terms and `AND` form a conjunction. `OR`, `|` and `||` join alternatives. Parentheses group expressions. `NOT` or a leading `-` negates a condition.
- A quoted token is literal text, even when it resembles syntax. Apostrophes inside words survive tokenization. `title:="A B"` asks for equality, while `title:"=A B"` includes a literal equals sign in the search term.
- Use `text_test`, `flag` and `numeric_test` in the field resolver. Numeric ranges are inclusive with optional endpoints. `ByteBound` preserves exact byte comparisons. `SearchText` handles accent and article folding and preserves punctuation-only terms.
- Nesting is limited to 128 levels. The optional part budget in `parse` counts parentheses, terms and individual negations. Empty input matches every record. Query consumers decide on any tighter request limits.

Aède keeps its public query types, saved collection documents and music-specific operands in `aede-core`. Zénodote resolves book metadata in `zenodote-core` and evaluates the expression for each file before grouping the matching files by edition. See [the parser tests](src/lib_tests.rs) for a minimal resolver and examples.

Run `cargo test --locked --offline -p aede-query` from the Aède workspace. The crate has its own version. The local development path used by Zénodote should be replaced with a pinned Git revision once the extraction is available upstream.
