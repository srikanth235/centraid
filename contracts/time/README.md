# Civil-time corpus provenance

These goldens were captured from the independent TypeScript implementation before its removal in [#1020](https://github.com/srikanth235/centraid/issues/1020). Regenerating them from the Rust code under test would destroy that independence.

[time_corpus.rs](../../crates/vault/tests/suite/time_corpus.rs) owns comparisons and the explicit departures from that capture. RFC 5545 gap-forward and unclamped-month cases were checked independently with `python-dateutil` over `zoneinfo`; their `flipped` notes preserve the original answers. The occurrence key remains the original local wall time because converting it to an instant would make exceptions move across DST changes.
