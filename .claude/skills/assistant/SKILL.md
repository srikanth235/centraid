---
name: assistant
description: >-
  Use for on-device Chat behaviour, changes and grounding, the model bundle, protocol, training data, evaluation or debug states. Covers confirmation, Locker boundaries, local diagnostics and promotion.
---

# Assistant

Read [product rules](product.md) before changing behaviour. Chat runs on the phone. A proposed change is previewed in a real SQLite savepoint. Only the member's confirmation commits it. A stored Locker secret never reaches the model. Apply [safety](safety.md) before working with data, credentials, held-out sets, uploads or paid resources.

| Task | Path |
| --- | --- |
| Trace a question, working set, card or voice turn | [Runtime and screens](runtime.md) |
| Understand Locker access, native reveal or handoff | [Locker](locker.md) |
| Change a tool, slot, grammar or protocol | [Contract](contract.md) → [action mapping](../change/reference/chat.md) → [data](data.md) |
| Pin, activate, roll back or diagnose model drift | [Bundle](model.md) |
| Reproduce a model, chat or reminder board | [Debug states](debug-states.md) |
| Generate synthetic examples or OCR fixtures | [Data](data.md) |
| Train or export the adapter | [Training](training.md) |
| Score a candidate and check sensitive regressions | [Evaluation](eval.md) |

For a changed action, test the catalogue declaration, the live runtime path and the member's final tap separately. A reachable handoff can satisfy the catalogue while a direct model call is forbidden. [Verify each layer](../land/verification.md).
