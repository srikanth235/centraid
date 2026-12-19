# Chat action catalogue

[`catalog-census.csv`](catalog-census.csv) is generated from the [domain catalogue](../../crates/domain/src/catalogue.rs). Each row describes an action, the command it invokes, its target, inverse and confirmation metadata, and how Chat reaches it. A direct action maps to a verb. A handoff directs the member to an app.

Change the declarations first. From the repository root, regenerate the file and inspect the changes to Chat coverage.

```sh
cargo run --locked -p centraid-domain --bin export-census > contracts/assist/catalog-census.csv
cargo test --locked -p centraid-domain --test suite -- census::
git diff -- contracts/assist/catalog-census.csv
```

The [census tests](../../crates/domain/tests/suite/census.rs) check the committed rows against the registry. The [assistant](../../crates/assist/README.md) applies Chat’s own consent rules to proposed changes.
