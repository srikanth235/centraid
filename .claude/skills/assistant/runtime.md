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
