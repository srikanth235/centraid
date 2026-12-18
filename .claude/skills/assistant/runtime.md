# The assistant: runtime & screens (v0)

## End-to-End Turn Flow

1. **Dynamic Context & Prompt** ([`crates/assist/src/prompt.rs`](../../../crates/assist/src/prompt.rs), [`crates/assist/src/lex.rs`](../../../crates/assist/src/lex.rs)): renders bounded turn context (`TODAY`, `PREV` statement, `FOCUS` entity, `PENDING` card, `UNDO`, bounded `CEIX` hints, `EXTRA_ACTIONS`, `OCR` lines with 2-turn image retention) and extracts verbatim numbers/phones/emails (`LexedTurn`) for post-decode provenance checking. Every compiled turn records an in-memory `TurnTrace` on `SessionState.last_trace` (`CENTRAID_ASSIST_TRACE`).
2. **Warm Engine Decode** ([`crates/assist-llama`](../../../crates/assist-llama/src/lib.rs)): keeps one warm `LlamaContext` with dual in-RAM static-prefix snapshots (`prefix_lora_on` / `prefix_lora_off`, disk KV-Cartridge on cold load), single-encode `ImageCache`, and mid-stream alternate branching (`prob < 0.85`) over schema-locked GBNF ([`crates/assist/src/gbnf.rs`](../../../crates/assist/src/gbnf.rs), `max_tokens = 144`), polling cancel across `mtmd`, prefill, and decode. The retained prefix sequence is released before restoring a checkpoint or prefix snapshot.
3. **Parse, Evaluate & Vault Execution** ([`crates/assist/src/turn.rs`](../../../crates/assist/src/turn.rs), [`crates/core/src/assist/mod.rs`](../../../crates/core/src/assist/mod.rs)):
   - **`do(...)`**: parses and validates action calls, collapses exact duplicates, expands `(SELECT id FROM ...)` bulk subqueries, resolves `ref(...)` mentions inside the target table, converts `shift=interval` relative moves via `VaultDoor::read_scalar_time`, lowers checklist patches to `note.edit`, checks duplicate-title creates, and executes real [`crates/domain`](../../../crates/domain/src/lib.rs) handlers through `CoreDoor::execute_steps` inside `SAVEPOINT assist_preview`. Emits a unified `AssistPending` Proposal Card (`ready = true` when complete, or `ready = false` with tappable field pills and quick-tap choices).
   - **`SELECT ...` / `more(N)`**: evaluates temporal expressions (`TemporalSpec::eval` against `VaultDoor::vault_now_iso`), resolves `about(...)`/`ref(...)` mentions per table, executes index-served SQLite queries compiled in [`crates/domain/src/chat_query.rs`](../../../crates/domain/src/chat_query.rs) (applying the empty-result relaxation ladder on time-bounded reads, evaluating `percent`/`weekday`/`free_at`/`math` scalar queries cleanly, and honoring `GROUP BY`/`ORDER BY`/`LIMIT`), creates/advances `@s*` working sets, updates single-record `FOCUS`, and renders an explicit header plus up to 6 `AssistCard`s and `[Show more]` when truncated.
   - **`open(...)`**: emits a guide card whose title, copy, and `@screen.*` route are owned by Rust (including all Locker operations via `open("locker.wall")`).
   - **`chat()`**: fetches grounded vault context if present, or streams base weights at `lora_scale = 0.0` with a lossless 4-gram repeat blocker over a 512-token window and native ChatML recent turns.
   - **`undo()` / `cancel()`**: 1-token session control.
4. **0-ms Chip & Proposal Pill Handling** (`AssistChipTapRequest`): updates Proposal fields (`field_name`/`value`) in place (immediately promoting complete proposals via `SAVEPOINT` preview) or advances `@s*` pagination cursors directly in Rust without re-invoking the model. Reference choices are filtered by the field's record type and re-resolved from the vault.
5. **Persistence**: commits the turn and serialized `turn_context BLOB` (`SessionState` including `prev_stmt`, `focus_entity`, and `@s*` cursors; `last_trace` stays in memory only) in the vault chat tables (`001_baseline.sql`).

## Screens & Native Shells

- Wire contract: [`crates/api-proto/proto/centraid/core/v1/assist.proto`](../../../crates/api-proto/proto/centraid/core/v1/assist.proto) and [`crates/api-proto/proto/centraid/core/v1/chat_screens.proto`](../../../crates/api-proto/proto/centraid/core/v1/chat_screens.proto).
- Rust screen controller: [`crates/screens/src/room/chat.rs`](../../../crates/screens/src/room/chat.rs) (the rooms) and [`chat_live.rs`](../../../crates/screens/src/room/chat_live.rs) (the live half):
  - The phase comes from the phone's facts. The shell pushes `RoomRequest.facts` (network, free space, memory, models directory) whenever one changes and `RoomRequest.progress` while a transfer runs.
  - The phases are checking, offer, mobile data, waiting for Wi-Fi, downloading with Pause, low storage, update needed, unsupported and loading. No composer is drawn until Chat can send.
  - A model already on disk is loaded with a detached `AssistLoadRequest`. Files the plan retires are deleted through `delete_model_file`.
  - A question goes out as a detached `AssistSendRequest`. The core hands each `AssistEvent` to the rooms (`RoomHost::assist` → `RoomScreen::on_assist`), so tokens, the activity line and Stop draw live.
  - Change cards confirm, dismiss and undo by tap (with earlier waiting proposals retired when a newer proposal arrives); a settled card is one receipt line per step. A question the model could not turn into a call gets the plain answer "I didn’t understand that. Try asking another way."; a lookup or model that failed says "Didn’t finish." with Try again. Edit (in place, on the last question) and Try again save the new exchange as a new version of that question in the same chat: `thread.save_turn` with `revise_last` keeps the old exchange, names the first version's question in `message.revises` and settles a waiting proposal as dismissed in the same commit. An answer whose change was made (`applied`) offers neither. Chip taps that re-answer the last turn save the same way. The model's context is the newest version only, and a retry sees what came before the whole group.
  - An empty chat opens with up to four starters from [`assist/starters.rs`](../../../crates/core/src/assist/starters.rs): fixed bounded reads (reminders due today or overdue, the next event today, sleep over the last 7 nights when the phone has sleep data, this month's category spending), an app with nothing skipped and the gaps filled from the general questions. Never the model, never a write, never Locker. A tap sends the starter's question. The live header adopts the vault title on save. A live reply shows what it is doing ("Looking in Money…") and, once it stops, "Looked in Calendar and People" with the lookups it reported inline; the apps it read are saved with the answer (`message_part` `app`) and drawn on a reopened chat, without the steps.
  - Voice chat starts only on request. The on-device recognizer sends a final transcript as a question and listens again after playback. A proposed change, an error, backgrounding or End voice chat ends the session. Confirming a change always requires a tap.
  - History starts at the latest 50 messages, one exchange per question as first asked (`chat.messages` returns group heads and counts, never an earlier version as a turn of its own); Load earlier pages by ordinal and never splits a group. A group of versions shows its newest version, or the one the member stepped to (view state in the room, never stored; sending anything returns to the newest), and fetches that version's exchange (`chat.exchange`, `chat.versions`) on step. Search and backup keep every version; deleting the chat deletes them all. Pin uses the thread's starred flag; chats that were archived show in the list again.
  - Unsent chat text stays in memory for the lifetime of the open room. A question edited in place has its own field, and the composer is absent while it is open. A retry sends the original question and available attachments again.
  - The member renames a chat with `thread.rename`.
- Without weights: a debug build run with `CENTRAID_MOCK_MODEL=1` (and every test that calls `Hub::use_mock_model`) answers through a deterministic stand-in ([`crates/core/src/assist/mock.rs`](../../../crates/core/src/assist/mock.rs)). It streams a reply, proposes a reminder for "remind me to …", finds nothing for "plumber", does not understand "weather", and fails on "break the model". Release builds carry no mock.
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
