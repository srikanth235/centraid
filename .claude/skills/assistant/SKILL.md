---
name: assistant
description: >-
  How does the on-device assistant work, and how do I change it? Use for Chat, reaching its model states on a debug build, the SQL SELECT + do(op) hybrid contract and dynamic GBNF grammar, SQLite SAVEPOINT previews, the unified (base, mmproj, adapter) bundle pin, datagen, Q4_0 Meta-LoRA training, S1-S12 evaluation, and safety rules.
---

# Assistant

It runs on the phone (`Qwen3.5-0.8B` via `crates/assist-llama`), parses single-table SQL `SELECT` reads and `do(op)` writes, previews every write inside a real SQLite `SAVEPOINT`, writes only on the member's tap, and confines Locker behind `open("locker.wall")`. The rules that never bend: [safety.md](safety.md); the product rules: [product.md](product.md); the registry test (`crates/domain/tests`) proves that chat reaches every action and that none is screen-only.

| If you are doing | Read |
| --- | --- |
| Deciding what the assistant may do or say | [product.md](product.md) |
| Following a turn, `SAVEPOINT` previews, `@s*` working sets, or chat screens | [runtime.md](runtime.md) |
| Changing the SQL `SELECT` + `do(op)` dialect, GBNF, schema, or `PROTOCOL_HASH` | [contract.md](contract.md) |
| The unified bundle pin (`model.json`), embedded GGUF lineage, `assist-drift`, or debug loaders | [model.md](model.md) |
| Reaching a board's state on a debug build (model update, checking, chats error, reminders paused) | [debug-states.md](debug-states.md) |
| Training data (`crates/datagen`), contrastive/meta-schema diversity, or OCR fixtures | [data.md](data.md) |
| The `Q4_0` Meta-LoRA trainer (`experiments/adapter-train`) | [training.md](training.md) |
| `S1`–`S12` scoring, paired `z >= 2.0` comparison, and sensitive-action gates | [eval.md](eval.md) |
| Any cloud job, credential, or held-out set | [safety.md](safety.md) |
