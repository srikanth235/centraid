# The assistant: runtime & screens (v0)

## End-to-End Turn Flow

1. **Pre-Grounder** ([`crates/assist/src/ground.rs`](../../../crates/assist/src/ground.rs)): extracts `VALUES` (`@d*`, `@m*`, `@n*`, `@p*`, `@em*` from user text, OS OCR `ocr_lines` with 2-turn image retention, and `@m_prev*`/`@reply1`), `ENTITIES` (`CEIX`, screen focus, 8-item salience ring `[#1..#6]`, `[EXACT]`, `@?*`, `[LAST_COMMITTED]`, revalidated against SQLite with `[DELETED]` guard), and `STATE` (`@p0`, `@u0`, `@s*`, `@d_focus`, last 2 turns).
2. **Engine Decode** ([`crates/assist-llama`](../../../crates/assist-llama/src/lib.rs)): evaluates over a disk-backed KV-Cartridge static prefix (`0` prefill tokens per turn) with `lora_scale = 1.0` and Provenance GBNF (~14 output tokens), polling cancel across `mtmd`, prefill, and decode.
3. **Vault Execution** ([`crates/core/src/assist/mod.rs`](../../../crates/core/src/assist/mod.rs)):
   - **`act`**: executes real [`crates/domain`](../../../crates/domain/src/lib.rs) handlers inside SQLite `SAVEPOINT assist_preview` (no shadow-world simulator), captures validation errors, row diffs, pre-image digests, and `ActInverse` undo, then rolls back. Emits `AssistPending` (confirm card) or `PendingDraft` + Quick-Tap `AssistChip`s. On `AssistConfirmRequest`, re-checks pre-images and commits atomically, promoting touched rows to `[LAST_COMMITTED]` and `@u0`.
   - **`query`**: runs indexed SQLite queries (<2 ms), creating/advancing an `@s*` working set (SQL predicate + sort + count + keyset cursor + up to 1,000 16-byte IDs), returning up to 6 `AssistCard`s and a 0-ms `[Show more]` chip when more rows remain.
   - **`guide`**: emits a guide card with `@screen.*` deep-link route.
   - **`chat`**: streams stock `Qwen3.5-0.8B` at `lora_scale = 0.0`.
4. **0-ms Chip Handling** (`AssistChipTapRequest`): merges `PendingDraft` slot selections or advances `@s*` pagination cursors directly in Rust without re-invoking the model.
5. **Persistence**: commits the turn and serialized `turn_context BLOB` (`SESSION_STATE`) in the vault chat tables (`001_baseline.sql`).

## Screens & Native Shells

- Wire contract: [`crates/api-proto/proto/centraid/core/v1/assist.proto`](../../../crates/api-proto/proto/centraid/core/v1/assist.proto) and [`crates/api-proto/proto/centraid/core/v1/chat_screens.proto`](../../../crates/api-proto/proto/centraid/core/v1/chat_screens.proto).
- Rust screen controller: [`crates/screens/src/room/chat.rs`](../../../crates/screens/src/room/chat.rs) (the rooms) and [`chat_live.rs`](../../../crates/screens/src/room/chat_live.rs) (the live half):
  - The phase comes from the phone's facts. The shell pushes `RoomRequest.facts` (network, free space, memory, models directory) whenever one changes and `RoomRequest.progress` while a transfer runs.
  - The phases are checking, offer, mobile data, waiting for Wi-Fi, downloading with Pause, low storage, update needed, unsupported and loading. No composer is drawn until Chat can send.
  - A model already on disk is loaded with a detached `AssistLoadRequest`. Files the plan retires are deleted through `delete_model_file`.
  - A question goes out as a detached `AssistSendRequest`. The core hands each `AssistEvent` to the rooms (`RoomHost::assist` → `RoomScreen::on_assist`), so tokens, the activity line and Stop draw live.
  - Change cards confirm, dismiss and undo by tap. Refusals keep their reason with Try again. Edit and Try again on an answered turn regenerate it.
  - The member renames a chat with `thread.rename`.
- Without weights: a debug build run with `CENTRAID_MOCK_MODEL=1` (and every test that calls `Hub::use_mock_model`) answers through a deterministic stand-in ([`crates/core/src/assist/mock.rs`](../../../crates/core/src/assist/mock.rs)). It streams a reply, proposes a reminder for "remind me to …", finds nothing for "plumber", and refuses "weather". Release builds carry no mock.
- Native shells (`mobile/iosApp`, `mobile/androidApp`): extract on-device Vision / ML Kit `ocr_lines` on image attach, send `AssistUnloadRequest` on OS background memory warning, and stay in parity via `cargo xtask rules` (`native-shell-parity`).

## Query compiler (target)

The SQL a `query` turn runs is built in `crates/domain/src/chat_query.rs` (target), not in `crates/core`. `crates/core/src/assist/query.rs` keeps the session half: the `centraid_assist` IR, working sets, handles, the salience ring, cursors as JSON, and the cards it returns. It calls the builder with plain values and runs what comes back.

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
