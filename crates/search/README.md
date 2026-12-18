# `centraid-search`

The [vault indexer](../vault/src/index.rs) maintains a rebuildable search database. This crate queries it locally. Keep the writer and reader aligned on [text folding](../ontology/src/text.rs), visibility and how deleted entries leave the index.

## Following a search

1. Choose the [principal and request](src/lib.rs). The principal determines whose records are visible. Requests can span kinds, match any word or find mention targets.
2. [Matching](src/matching.rs) turns literal input into an FTS expression. [SQLite](src/sqlite.rs) applies scope filters and gathers bounded candidates.
3. [Ranking](src/ranking.rs), [snippets](src/snippet.rs) and [pagination](src/page.rs) turn candidates into a page of results. The [runner](src/runner.rs) handles searches off the room thread and supersedes stale requests per channel.

Run `cargo test --locked -p centraid-search` from the repository root. Use the [relevance cases](tests/suite/relevance.rs) to judge changes to ordering and the [scale tests](tests/suite/scale.rs) to check work limits.
