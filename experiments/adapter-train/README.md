# Training a Centraid adapter

This directory trains a LoRA adapter for the [pinned Chat model](../../crates/assist/model.json). The base stays fixed. Keep the embeddings, language model head and vocabulary unchanged. Compare candidates with the [independent evaluator](../../crates/assist-eval/README.md).

## Before a run

- Get explicit owner approval for each training launch, GPU scoring run, cloud job, resource creation or upload. Review the [runbook](RUNBOOK.md) and the selected [launcher](launchers) before submitting anything.
- Use environment variables or a platform secret store for credentials. Keep tokens out of job files, logs and artifacts.
- Training-data authors must never inspect validation or test answers, run outputs or audit reports. The [trainer’s data reader](adapter_train/hf.py) requests training and validation data only. Keep the held-out test split separate.

## Local checks

The [CI workflow](../../.github/workflows/trainer.yml) uses Python 3.11. From the repository root, in an isolated environment, install the pinned CPU test dependencies and run the suite.

```sh
python3 -m pip install --require-hashes --only-binary=:all: --no-deps -r experiments/adapter-train/requirements-ci.txt
python3 experiments/adapter-train/run_tests.py
```

The [runner](run_tests.py) rejects skips, empty test modules and text-encoding warnings in the trainer. CI also checks for changes to tracked files after the tests. The tests run offline with synthetic inputs. They do not establish GPU, cloud or device parity.

The [tiny CPU model](test_trainer.py) uses FP64 for the absolute gradient comparison between sequential and batched records. Different CPU matrix shapes can change FP32 accumulation order. The shared-prefix gradient and evaluation checks run in FP32 and require the cache to fork. This choice leaves production model precision unchanged.

To validate a local job without loading data or a model, run the following with your own job file.

```sh
(cd experiments/adapter-train && python3 -m adapter_train check --config /path/to/job.json)
```

## Dataset verification

The [publisher](../../scripts/publish_dataset.py) and trainer use the same [manifest checks](adapter_train/dataset.py). Both requirements files pin the BLAKE3 verifier. Follow the [local build and packaging steps](../../crates/datagen/README.md) first. Run the publisher from the repository root with the output of `datagen package`. Its dry run checks both directories offline.

Publication requires distinct private repositories. It tags the exact upload commits. The trainer resolves a dataset tag to one commit before downloading the manifest and training or validation files. A missing digest, unavailable verifier or mismatch stops the run.

## v38 preflight

[The job](job-v38.json) pins the compressed training and validation files generated at `cf6baa2da`. The two private `v38` tags point to verified commits for [training and validation](https://huggingface.co/datasets/srikanth235/centraid-assist-data/tree/2da034207344d991932dbd80c9f6b144067d32ff) and [held-out evaluation](https://huggingface.co/datasets/srikanth235/centraid-assist-heldout/tree/b78ee7afb1f0ebb4929953c6c1cd698f8a5e582a). The local preflight used 868 distinct exclusions from the fixed blind inputs and the checked-in regression fixtures. The external v20 exclusion file was unavailable. If that file becomes available, repeat verification with the additional exclusions. Any change to the published bytes requires a new version.

```sh
python3 scripts/publish_dataset.py --in "$payload" --tag v38 --dry-run
(cd experiments/adapter-train && python3 -m adapter_train check --config job-v38.json)
```

The canonical job SHA-256 is `fa102d683d83b90269f717a8ee09755cd32e2157c9e8c216491e4119c96cadb4`. The schedule fixes 2,800 steps from the first update and keeps the last two checkpoints, at 2,400 and 2,800. Use the same job when resuming. A different step count changes the cosine schedule. Compare both checkpoints against both [reference runs](../../crates/assist-eval/README.md#router-stability) before considering a change to the model pin.

## Training and export

The [configuration](adapter_train/config.py) selects a pinned base, data revision and storage locations. For `q4_0_dequantised`, provide the phone GGUF in `base.gguf`. The [reader](adapter_train/q4_0.py) reconstructs those weights for training. The [dataset reader](adapter_train/datagen.py) uses the token IDs and loss weights from [datagen](../../crates/datagen/README.md).

An approved job runs `python3 -m adapter_train train --config job.json` from this directory. On interruption, the [trainer](adapter_train/trainer.py) can checkpoint at a step boundary. Resume with the same job and checkpoint location. The [checkpoint loader](adapter_train/checkpoints.py) ignores partial uploads. The trainer checks the newest complete checkpoint against the job and input digests, including the GGUF for dequantised training.

The trainer counts expanded image tokens against `train.max_len`. Positive `train.eval_every` values request validation at that step interval and at completion. Zero requests only final validation.

The [Colab launcher](launchers/colab.py) uses the GPU image requirements and checks CUDA availability. Use a local or mounted `outputs` directory. Export reads `<outputs>/adapter` from the job. The launcher's `--out` directory holds the plan, script and exported GGUF.

Keep the [run record](adapter_train/record.py) and [lineage](adapter_train/lineage.py) with the output. [Export](adapter_train/export.py) uses the [llama.cpp revision](adapter_train/llama_pin.py) matched to the phone engine. Check [parity](adapter_train/parity.py) and paired evaluation against the baseline before [promotion](../../.agents/skills/assistant/model.md).
