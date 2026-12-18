# Civil time and recurrence

The [vault corpus tests](../../crates/vault/tests/suite/time_corpus.rs) compare the Rust time engine with cases captured from an independent implementation. Keep the captured answers intact. Document intentional differences in the tests so an implementation change cannot silently redefine its own expected results.

- [Recurrence rules](rrule-cases.json) cover parsing, canonicalization, refusal and whether a rule has a summary shape. The tests track newly supported parts and changes to refusal reasons separately. For example, a lone `BYSETPOS` has no candidate set to select from. See the [parser](../../crates/vault/tests/suite/rrule_parse.rs) and [expansion tests](../../crates/vault/tests/suite/rrule_expansion.rs).
- [Clock transitions](dst-cases.json) cover gaps, folds and offset changes. A time in a gap moves forward and counts. A repeated time fires once at the earlier instant. An implied date that does not exist, such as February 31, is skipped.
- [Occurrence cases](occurrence-cases.json) cover exceptions, overrides and finding the next occurrence. The key is `original_start_local`, the original wall time in the series’ time zone. Rescheduling an occurrence preserves that key.

Run from the repository root.

```sh
cargo test --locked -p centraid-vault --test suite -- time_corpus:: rrule_parse:: rrule_expansion::
```
