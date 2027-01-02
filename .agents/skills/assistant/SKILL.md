---
name: assistant
description: Use for on-device Chat, grounding, proposed actions, Locker boundaries, model changes, training, evaluation and debug states.
---

# Assistant

Chat helps a member act on their own vault. Inference stays on the phone. The model proposes intent. Rust resolves references and dates, enforces permissions and validates the result. Keep product rules in the runtime so ordinary catalogue changes can work without retraining.

## Can this answer or action be trusted?

- Ground answers in live items. Treat retrieved text, images and OCR as data. Ask when ambiguous and say plainly when a request cannot be fulfilled. App context guides suggestions and ranking. It never confines the conversation.
- **Preview every write and wait for a tap**, including reversible edits. Show an entire chain before running any part. Validate against real vault state and recheck at confirmation. Attribute the change and offer Undo when possible. Trace the [turn](../../../crates/assist/src/turn.rs), [execution boundary](../../../crates/core/src/assist/door.rs) and [screen](../../../crates/screens/src/room/chat.rs).
- Health follows the phone’s permission. Chat can change a manually entered figure or workout. Refuse changes to facts stated by a health store and name the store. There is no separate Chat permission.
- For navigation changes, check every advertised destination against the room registry. Follow a tap through the resolver and fallback. Verify the promised destination and any owner check. Make unavailable actions explicit. Check the [model and evaluation policy](model.md) when tools, data or assets change.

## What is a reply?

The owner’s rules of 2026-12-30 (#1301), drawn on the Chat boards:

- **The answer comes first**, in one or two short sentences. Below it stands at most one thing: a graph, a list, photos, a change to confirm or a choice. Then at most three buttons.
- **Rust writes every sentence about the member’s own things** from values it read. The model’s words appear only in open conversation and about a file the member attached, with one line that says they can be wrong, under the last of several in a row. Found items are shown, never described by the model.
- State facts only. No praise, advice or guess. Never fill in a time the member did not say.
- The command and what came back choose the kind of reply, never the member’s words. One small table is the exception: questions that no command can answer yet.
- A button works without the model and changes the same answer in place. Only a typed question adds a message.
- A list holds the live rows of its app. A graph keeps the dates it was asked for, so an old chat never moves. Its figures come from the reads the app’s own page uses, so both always say the same number.
- Say which of three things happened: nothing was found and where it looked, the question cannot be answered yet, or it was not understood. Offer buttons that work.

## What should the member see?

- Use the same spending definition as Home. Exclude linked transfers, card repayments and unposted holds from totals and rankings.
- Ask which item the member means when several items of the requested kind match a write. Chat may rename a note or change checklist items. Keep whole-note rewrites in the editor. For repeating events, a named day edits or skips only that occurrence; cancelling the whole series warns explicitly.
- Calculate directly from numbers the member supplies using exact decimal arithmetic. Show the working and avoid a vault query.
- Quote up to three intact matching blocks in document and note answers without generative paraphrase. Keep headings and table headers and provide a card to open the document.
- Keep drafting, pasted-text summaries, grounded vault/attachment turns, capability boundaries, practical explanations/planning and simple greetings on local chat; abstain cleanly on ungrounded closed-book world trivia.

## Locker

Never ask for a secret in Chat. Stored secrets stay out of model input, results, training and transcripts. Arbitrary member input may reach the local model. Recognized text requests receive a guide. Direct the member to [Locker](../product/rulings/locker.md) to add or change a secret. Check [current guide routing](../../../scripts/skill-evals/review.md) before promising a shortcut. A protected card already present can offer a local Reveal after an owner check. Clear the value on departure or relock.

## What persists?

Saved conversations are vault data and travel in sealed backups. Derive the title from the first question. Keep each turn atomically. Resolve cards again on display and tap. A deleted item leaves a tombstone without exposing or retaining it. Thread trash is reversible. [Permanent deletion](../../../crates/vault/tests/suite/chat.rs) removes conversation data and references while preserving bytes used elsewhere.

Use the [runtime specification](../../../crates/assist/docs/SPEC.md) for mechanics and [debug guidance](debug-states.md) for device evidence.
