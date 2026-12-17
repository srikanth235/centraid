# Chat and Locker

Use Locker to add, view or change a secret. Chat can guide the member there. A value typed into a chat message does not become a masked Locker proposal. Never ask for a real secret in Chat.

## What the code does

| Path | Result |
| --- | --- |
| Recognized text request without OCR or an image | The [turn engine](../../../crates/assist/src/turn.rs) returns a guide before grounding or model generation. Creation requests get `locker.create`. Other matches get `locker.wall`. Both return an open-route chip, no item cards and no pending write. The [routing test](../../../crates/assist/tests/suite/injection.rs) checks the guide and zero model calls. |
| Model-generated action or query | [AstGuard](../../../crates/assist/src/ir.rs) rejects Locker reads and writes. The [core door](../../../crates/core/src/assist/door.rs) independently refuses Locker changes. A direct declaration in the [census](../../../contracts/assist/catalog-census.csv) grants no runtime permission. |
| Existing stored card with a reveal qualifier | The [card renderer](../../../crates/screens/src/room/chat_stored.rs) can offer Reveal. A tap triggers the [OS owner check](../../../crates/screens/src/room/chat.rs). On success the screen reads through core. Keep the revealed value out of model input, tools and persisted conversation. Drop it on relock or leaving Chat. |

## Guide routing

The [guide catalogue](../../../crates/assist/catalogue_build.rs) emits `@screen.locker` and `@screen.locker.create`. The [room resolver](../../../crates/screens/src/room/chat.rs) accepts an [app ID](../../../crates/vault/src/roster.rs) with an optional slash path. It resolves the first route to Locker. The dotted creation route has no matching app ID. [Live Chat](../../../crates/screens/src/room/chat_live.rs) falls back to a chip tap. Do not promise that this opens the [new-item editor](../../../crates/screens/src/room/locker.rs). Direct the member to add the item inside Locker.

Use synthetic fixtures to check the guide, chip, native owner check, cancellation, relock and stale cards separately. The text classifier does not guarantee redaction of arbitrary messages or images. See [safety](safety.md) and the [original owner decision](../product/rulings/locker.md).
