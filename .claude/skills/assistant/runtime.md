# The assistant: runtime & screens (v0)

## End-to-End Turn Flow

1. **Pre-Grounder** ([`crates/assist/src/ground/mod.rs`](../../../crates/assist/src/ground/mod.rs)): extracts `VALUES` (`@d*`, `@m*`, `@n*`, `@p*`, `@em*`, `@reply` over verbatim user text and OS OCR `ocr_lines` with 2-turn image retention), `ENTITIES` (`CEIX`, screen focus, 8-item salience ring `[#1..#6]`, `[EXACT]`, `@?*`, `[LAST_COMMITTED]`, revalidated against SQLite with `[DELETED]` guard), and `STATE` (active `Proposal`, `@s*`, `@d0`, last 2 turns).
2. **Warm Engine Decode** ([`crates/assist-llama`](../../../crates/assist-llama/src/lib.rs)): keeps one warm `LlamaContext` with dual in-RAM static-prefix snapshots (`prefix_lora_on` / `prefix_lora_off`, disk KV-Cartridge on cold load), single-encode `ImageCache`, and mid-stream decision `beam=2` over Provenance GBNF (`max_tokens = 144`), polling cancel across `mtmd`, prefill, and decode.
3. **Vault Execution** ([`crates/core/src/assist/mod.rs`](../../../crates/core/src/assist/mod.rs)):
   - **`do(...)`**: runs real [`crates/domain`](../../../crates/domain/src/lib.rs) handlers through unified `CoreDoor::execute_steps` (`SAVEPOINT assist_preview` dry-run + commit), supporting inline `find(...)`/`@s*` bulk expansion, pre-image digests, and `ActInverse` undo. Emits a unified `AssistPending` Proposal Card (`ready = true` when complete, or `ready = false` with tappable field pills and quick-tap choices).
   - **`find(...)` / `more(@s*)` / `calc(...)`**: runs indexed SQLite queries, creating/advancing an `@s*` working set, returning up to 6 `AssistCard`s, data-rich summaries, and a 0-ms `[Show more]` chip when more rows remain.
   - **`open(...)`**: emits a guide card whose title, copy, and `@screen.*` route are owned by Rust.
   - **`chat(...)`**: fetches grounded vault rows when scoped, then streams stock `Qwen3.5-0.8B` at `lora_scale = 0.0`.
   - **`undo()` / `cancel()`**: 1-token session control.
4. **0-ms Chip & Proposal Pill Handling** (`AssistChipTapRequest`): updates Proposal fields (`field_name`/`value`) in place (immediately promoting complete proposals via `SAVEPOINT` preview) or advances `@s*` pagination cursors directly in Rust without re-invoking the model.
5. **Persistence**: commits the turn and serialized `turn_context BLOB` (`SESSION_STATE`) in the vault chat tables (`001_baseline.sql`).

## Screens & Native Shells

- Wire contract: [`crates/api-proto/proto/centraid/core/v1/assist.proto`](../../../crates/api-proto/proto/centraid/core/v1/assist.proto) and [`crates/api-proto/proto/centraid/core/v1/chat_screens.proto`](../../../crates/api-proto/proto/centraid/core/v1/chat_screens.proto).
- Rust screen controller: [`crates/screens/src/room/chat.rs`](../../../crates/screens/src/room/chat.rs) (the rooms) and [`chat_live.rs`](../../../crates/screens/src/room/chat_live.rs) (the live half):
  - The phase comes from the phone's facts. The shell pushes `RoomRequest.facts` (network, free space, memory, models directory) whenever one changes and `RoomRequest.progress` while a transfer runs.
  - The phases are checking, offer, mobile data, waiting for Wi-Fi, downloading with Pause, low storage, update needed, unsupported and loading. No composer is drawn until Chat can send.
  - A model already on disk is loaded with a detached `AssistLoadRequest`. Files the plan retires are deleted through `delete_model_file`.
  - A question goes out as a detached `AssistSendRequest`. The core hands each `AssistEvent` to the rooms (`RoomHost::assist` → `RoomScreen::on_assist`), so tokens, the activity line and Stop draw live.
  - Change cards confirm, dismiss and undo by tap. Refusals keep their reason with Try again. Edit and Try again on a saved ordinary answer preserve the original chat. The new answer starts a separate vault chat with the preceding transcript. Branch here copies through a chosen answer. Neither operation replays writes or inherits Undo controls. Change cards keep their own controls.
  - An empty composer offers optional examples. Choosing an example fills an editable draft. The live header adopts the vault title on save. A live reply shows the current activity and an expandable list of lookups and previews reported for that turn. These descriptions stay in the open room.
  - Voice chat starts only on request. The on-device recognizer sends a final transcript as a question and listens again after playback. A proposed change, an error, backgrounding or End voice chat ends the session. Confirming a change always requires a tap.
  - History starts at the latest 50 messages. Earlier messages, cards and attachments use keyset pagination. Private search highlights matching exchanges across the thread. Find checks at most three older pages per query or Search earlier messages tap. Partial counts say “so far”. Only match boundaries and the selected text are kept for those pages. Pin and Archive use the thread’s starred and archived flags.
  - Unsent chat text stays in memory for the lifetime of the open room. Quoting or editing a message in a new chat seeds a separate composer. A retry sends the original question and available attachments again.
  - The member renames a chat with `thread.rename`.
- Without weights: a debug build run with `CENTRAID_MOCK_MODEL=1` (and every test that calls `Hub::use_mock_model`) answers through a deterministic stand-in ([`crates/core/src/assist/mock.rs`](../../../crates/core/src/assist/mock.rs)). It streams a reply, proposes a reminder for "remind me to …", finds nothing for "plumber", and refuses "weather". Release builds carry no mock.
- Native shells (`mobile/iosApp`, `mobile/androidApp`): extract on-device Vision / ML Kit `ocr_lines` on image attach, send `AssistUnloadRequest` on OS background memory warning.

## Query compiler

The SQL a `query` turn runs is built in `crates/domain/src/chat_query.rs`, not in `crates/core`. `crates/core/src/assist/query.rs` keeps the session half: the `centraid_assist` IR, working sets, handles, the salience ring, cursors as JSON, and the cards it returns. It calls the builder with plain values and runs what comes back.

The interface is neutral. It names no `centraid_assist` type and no `rusqlite` type:

```rust
pub enum Bind { Text(String), Int(i64), Real(f64), Blob(Vec<u8>) }
pub struct Filter { pub name: String, pub value: String, pub zone: String }
pub struct Predicate { pub kind: String, pub fields: Vec<Filter>, pub only: Option<Vec<u8>>, pub omitted: Vec<Vec<u8>>, pub except: Vec<Predicate> }
pub struct Boundary { pub stamp: i64, pub key: Vec<u8> }
pub enum Sort { NewestFirst, OldestFirst }
pub enum Aggregate { Count, Sum(String), Avg(String) }
pub struct Compiled { pub sql: String, pub binds: Vec<Bind> }
pub fn kind(name: &str) -> Result<&'static ChatKind, QueryError>;
pub fn matched(p: &Predicate) -> Result<Matched, QueryError>;                       // FROM … WHERE …, binds
pub fn count(m: &Matched) -> Compiled;
pub fn ids(m: &Matched, cap: usize) -> Compiled;                                      // key, newest first
pub fn page(m: &Matched, after: Option<&Boundary>, sort: Sort, limit: usize) -> Compiled; // key, stamp, title, facts
pub fn aggregate(m: &Matched, op: &Aggregate) -> Result<AggregateQuery, QueryError>;  // sql + how to read the row
pub fn card(kind: &str, key: Vec<u8>) -> Result<(&'static ChatKind, Compiled), QueryError>; // one row by key
```

`QueryError` carries the member-facing sentence the compiler returns today. `card` is builder output, not a declared read, because its columns differ per kind; it goes through the same plan test as every other shape. Entity kinds drive from `entity e INDEXED BY entity_by_updated CROSS JOIN <kind table>`, because the planner otherwise starts from the kind table and sorts in a temp b-tree. A total whose question names no date is bounded and says so: a budget for this month, transactions and event durations for this month, workouts for the last 30 days. Rules have no total. Money totals for accounts are summed per currency by the caller from one row per account. Every shape the catalogue can produce (each kind, with and without a date or money filter, `except`, `only`, `omitted`, each page direction, each aggregate) has a test that prepares it and checks its plan against the query-plan allowlist (no new allowlist entry).
