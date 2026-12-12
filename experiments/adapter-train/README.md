# Training boundary

[RUNBOOK.md](RUNBOOK.md) covers external AWS accounts, quotas, secrets and paid execution. The job schema is [config.py](adapter_train/config.py); CPU verification is `python3 experiments/adapter-train/run_tests.py`.

Training-data authors must not inspect validation/test gold or evaluation outputs. Gold inspection contaminates an independent comparison even when the model code remains unchanged. Keep generation and evaluation credentials/artifacts separate; [the evaluator](../../crates/assist-eval/src/score.rs) owns scoring and [comparison](../../crates/assist-eval/src/compare.rs) owns promotion decisions.

The trainer writes its own checkpoints to object storage. Adding SageMaker CheckpointConfig would create a second asynchronous writer over those same files; [checkpoint tests](test_checkpoints.py) and [launcher tests](test_launchers.py) pin the implemented boundary.
