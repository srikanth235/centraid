# Chat surfaces

[behaviour](../../design/behaviour.md) and the [assistant skill](../../assistant/SKILL.md) own the conversation. This page owns how chat reaches actions. **Chat reaches every action** (owner): no screen-only action exists.

[The generated census](../../../../contracts/assist/catalog-census.csv) owns the mapping per action, including qualifiers. Inspect its `chat` column before changing an intent.

| Declaration | Path |
| --- | --- |
| Direct | A supported model action can be proposed. Preview, confirm by tap, commit as assistant, then offer Undo where available. Direct never grants permission to write silently. |
| Card with handoff | A named intent can open a protected control. For a reveal follow the [Locker boundary](../../assistant/locker.md). |
| PickFile or Open | Transfer to the owning screen, filling inputs where available. The member supplies files or finishes an unsupported step. |
| Destructive or OwnerCheck | Hand off to confirmation or the OS owner check. Every export follows the owner-check path. The model cannot complete either. |

Registry coverage proves a declaration exists. Check runtime support separately, especially for Locker. For an intent change use [the action recipe](../recipes/add-action.md).

The **census** ([`catalog-census.csv`](../../../../contracts/assist/catalog-census.csv), held by [`census.rs`](../../../../crates/domain/tests/suite/census.rs), regenerated with `cargo run -p centraid-domain --bin export-census`) lists every action with how chat reaches it, and fails a build that adds an action neither surface covers. The assistant's micro-cards and `CATALOG_HASH` are generated directly from `ACTIONS` and the model's kinds ([`chat.rs`](../../../../crates/domain/src/chat.rs), [`manifest.rs`](../../../../crates/assist/src/manifest.rs)). Run `cargo xtask assist-drift` to check live `CATALOG_HASH` against [`model.json`](../../../../crates/assist/model.json), and `cargo xtask model-pin` when pinning a new unified bundle ([contract](../../assistant/contract.md)).

A chat card holds no words of the item: it names an entity id and a short `qualifier` code (`due`, `balance`); a thread resolves titles when it opens, and a purged item draws "An item you deleted" (S1, S2).
