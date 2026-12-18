# `centraid-assist-eval` (v0)

Evaluation harness for Centraid Assist v0 across slices `S1`–`S12`, with paired statistical comparison (`z >= 2.0`) and zero-regression sensitive-action gates.

## Modules

- [`src/score.rs`](src/score.rs) — loads evaluation cases and prediction JSONL records, parses and scores exact-match and canonical statement-equivalence outcomes across slices `S1`–`S12` (SQL `SELECT`, scalar helpers, `do(...)` writes, schema mutations, V2A/VQA OCR turns, multi-turn `PREV`/`FOCUS` follow-ups, `more(...)`, `undo()`, `cancel()`, and Locker `open(...)` confinement), and classifies sensitive domains.
- [`src/compare.rs`](src/compare.rs) — paired McNemar/z-score comparison (`DEFAULT_MIN_Z = 2.0`) between baseline and candidate reports, plus `SensitiveRegression` checks that block regressions on destructive or security-sensitive actions.
- [`src/bin/assist-eval.rs`](src/bin/assist-eval.rs) — CLI entrypoint for scoring and comparing reports.

## Evaluation Rules

- Counts and exact-match rates only — no wall-clock duration budgets.
- Frozen, world-disjoint held-out sets (`assist-heldout@vN`) evaluated under deterministic decoding.
- Candidate adapters must clear both overall paired significance (`z >= 2.0`) and sensitive-action gates before pinning in [`crates/assist/model.json`](../assist/model.json) via `cargo xtask model-pin`.

Build with `--features engine` to generate predictions from the same GGUF decoder as the phone. Supply the independent evaluator's feature-only JSONL with one `id`, `prompt`, `grammar` and optional base64 `image_png` per row. Datagen emits the same format as `*.inputs.jsonl` for smoke tests. The blind reader rejects gold fields.

```sh
assist-eval predict --inputs heldout.inputs.jsonl --model base.gguf --mmproj projector.gguf --out base.jsonl
assist-eval predict --inputs heldout.inputs.jsonl --model base.gguf --mmproj projector.gguf --adapter candidate.gguf --out candidate.jsonl
assist-eval score --gold heldout.gold.jsonl --pred base.jsonl --out base-report.json
assist-eval score --gold heldout.gold.jsonl --pred candidate.jsonl --out candidate-report.json
assist-eval compare --base base-report.json --cand candidate-report.json --promotion
```

## Offline chat experiments

Run the diagnostics from the repository root with Python 3.11 or newer and the
pinned base file already on disk. The script checks the file digest and uses a
local worker with three CPU threads. It uses synthetic text and has no vault,
adapter, tool router, image input or network dependency at runtime.

```sh
python -B -m unittest discover -s crates/assist-eval -p test_chat_diagnostics.py
cargo build -p centraid-assist-llama --features engine --bin assist-step
python crates/assist-eval/chat_diagnostics.py --model /path/to/base.gguf > chat-results.jsonl
```

The default run compares a single corrected trip budget across 4,096, 8,192,
16,384 and 32,768 token windows. The recent-only comparison applies the phone's
two-exchange and 120-character limits to the same diagnostic prompt. It does
not reproduce the full phone pipeline. The larger contexts use the same
4,778-token input. Use `--stress` to extend the conversation up to each
window's boundary, or `--contexts 4096` for just the smallest configuration.
Diagnostic windows apply only to the evaluation worker.

The worker counts the complete templated prompt using the base tokenizer before
each generation, reserving the requested output and 16 extra tokens. When the
conversation no longer fits, the script summarizes the oldest complete exchanges
and any previous summary, keeping the two most recent exchanges verbatim when
possible. It measures the result again. An oversized single exchange or question
fails explicitly. Neither summaries nor quoted text can authorize actions.

For the smallest window the script also requests a short title and checks two
document questions. A citation must point to an included passage and quote
its original text verbatim. The output records separately whether the quote
answers the question and whether the model abstained on missing evidence.
A literal match alone cannot establish relevance.

These are development diagnostics. Record the JSONL and worker log together.
KV buffer allocation in the log is only one component of memory use. Shared
host timings do not predict phone performance. Keep the production defaults
until independent held-out scoring, multilingual and multimodal coverage,
and representative phone latency and peak memory measurements are available.

### Diagnostic observations for #1292

The pinned base on a shared CPU returned 0 for the recent-only prompt. With the
same question it returned the corrected 42,500 rupees in each run below. This
measures recall of one fact in repetitive synthetic text.

| Context | Summary input tokens | Recall input tokens | CPU KV buffer |
| ---: | ---: | ---: | ---: |
| 4,096 | 3,388 | 1,516 | 25.5 MiB |
| 8,192 | none | 4,778 | 51 MiB |
| 16,384 | none | 4,778 | 102 MiB |
| 32,768 | none | 4,778 | 204 MiB |

The summary retained both budget amounts. The generated title “Plan a train trip”
omitted Kochi and April. Both document probes failed. For a lease expiry question
the model quoted a distracting instruction from the first passage. For a missing
deposit it quoted an unrelated line instead of abstaining. No action ran.
These examples provide no S1–S12 scores or evidence for enabling a new feature.
