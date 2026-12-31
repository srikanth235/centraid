# Chat action catalogue

[`catalog-census.csv`](catalog-census.csv) is generated from the [domain catalogue](../../crates/domain/src/catalogue.rs). Each row describes an action, the command it invokes, its target, inverse and confirmation metadata, and how Chat reaches it. The `chat` column describes the route, including a handoff to another screen. The `planner` column records whether the model can propose a write. Only actions declared with `Write` enter the generated prompt, grammar and training targets. `InApp` keeps the write in the app. Confirmation, consent and the vault’s checks still apply.

When adding a command, declare its typed inputs in the [action table](../../crates/domain/src/catalogue.rs). Choose `Write` or `InApp` explicitly. For a write, use the command’s own name and public fields and add an example in the training generator. Never edit the CSV by hand.

Change the declarations first. From the repository root, regenerate the file and inspect the changes to Chat coverage.

```sh
cargo run --locked -p centraid-domain --bin export-census > contracts/assist/catalog-census.csv
cargo test --locked -p centraid-domain --test suite -- census:: kind_action_registry:: chat_catalogue::
cargo test --locked -p centraid-assist --test suite -- compiled_inventory::
cargo test --locked -p centraid-datagen -- covers_all_curated_actions_and_views
git diff -- contracts/assist/catalog-census.csv
```

The [census tests](../../crates/domain/tests/suite/census.rs) check the committed rows against the registry. The [assistant](../../crates/assist/README.md) applies Chat’s own consent rules to proposed changes.
