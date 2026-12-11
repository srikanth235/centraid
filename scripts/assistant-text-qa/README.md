# Everyday text diagnostics

This local harness runs 279 synthetic routing scenarios across 54 categories and 30 adapter-off answer probes with paired prompts. It captures primary and low-confidence alternate candidates, audits the selected IR through the production parser and guards, and repeats routing in a fixed shuffled order. It performs no vault queries or commits, training, downloads, or uploads.

The corpus covers ordinary chat, drafts versus saves, summaries, extraction, arithmetic, reminders, dates and corrections, pending proposals, undo, set/ordinal/exclusion scope, money, notes, people, health records, stale context, multi-action requests, guides and colloquial wording. These authored diagnostics are not held out and do not estimate representative accuracy.

## Run

Build the local engine and provide already downloaded, digest-named assets matching `crates/assist/model.json`:

```sh
cargo build -p centraid-assist-llama --features engine --bin assist-step
python3 scripts/assistant-text-qa/run.py --assets-dir /path/to/verified/assets --out /tmp/assistant-text-run
```

The output directory must not already exist. The runner verifies asset sizes and SHA-256 digests, uses CPU with four threads, and records the engine's context and repository revision. `--binary` selects an existing engine binary, `--threads` changes the thread count, `--cases` selects another corpus, and `--phase routing` or `--phase chat` runs one part. The router limit is 144 tokens and the answer limit is 256; timings are observations, never assertions.

Routing inputs come from the existing `audit_and_export_real_member_benchmark` test, with its original checks intact. The fixture is copied into the output directory before export so generated inputs and references never modify tracked files. The answer prefix is read from the current turn implementation. `control-prefix.txt` is an experimental prompt and is never installed in the app.

## Read the output

Start with `report.html`: one searchable view of route outputs, candidate errors and answer pairs. The runner also creates a sibling `.zip` containing run evidence. Neither structural matches nor repeat agreement establish semantic correctness.

- `manifest.json`: exact bundle, revision, corpus digest and engine configuration.
- `candidates.jsonl`: case, full request, primary reply, optional alternate and errors.
- `audited-routes.jsonl`: normalized reference and selected IR, original candidate indices, parse/guard errors and grounding handles.
- `repeated-candidates.jsonl`, `repeated-audited-routes.jsonl`, `repeat-summary.json`: shuffled-order reproduction. Identical failures still count as identical; check `cases_without_selected_ir` and candidate errors before interpreting agreement.
- `chat-answers.jsonl`, `chat-controls.jsonl`: paired adapter-off answers for semantic review.
- `*.log`: export and engine diagnostics, including native failures.

One `target_ir` is an acceptable reference, not the only valid answer. Structural differences are not automatically model failures or fine-tuning labels. Review wrong routing separately from base-chat answers, prompt sensitivity, unavailable grounding, schema contracts and product choices. In particular, review relative-date normalization, recurring-rule encoding, subjectless reminders and appending without the current note body. `expected_normalized_date` records the intended date independently of the extracted handle; a reference may still use a handle whose normalized value is wrong.

The audit does not dispatch IR or reproduce domain execution, result rendering or confirmation. AST/provenance checks are recorded per candidate; selected IR alone does not establish that a turn would succeed. Model or alternate-generation errors leave selection empty. It hydrates the state accepted by the benchmark exporter, including prior money, pending proposals and undo state, and unescapes model text before parsing.

## Check the harness

```sh
python3 -m unittest discover -s scripts/assistant-text-qa -p 'test_*.py'
cargo test -p centraid-assist --example audit_text_routes
cargo test -p centraid-assist-llama --features engine --bin assist-step
cargo xtask gate --profile pr
```

The unit checks need no weights. Real inference requires the matching local assets. Runtime checkpoint and app fixes are separate changes; this harness records their errors rather than concealing them. No model weights or historical generated run outputs are committed here.
