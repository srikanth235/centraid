# Python scripts and training

Start with the [Python guide](../centraid.md). Separate parsing, scoring and transformation from I/O. Pass clocks, seeds and data sources in explicitly. Keep stable output order, record input revisions and isolate held-out answers from training.

## Files and processes

- Resolve repository resources relative to their owner. Respect the caller’s base directory for user-supplied paths. Use context managers, explicit UTF-8 for text and temporary directories for scratch files.
- Stream large inputs. Write a complete replacement in the destination directory before publishing it with `os.replace`. Validate inputs and output destinations before overwriting anything.
- Follow [subprocess guidance](https://docs.python.org/3.11/library/subprocess.html#security-considerations). Pass an argument list, check exit status, bound runtime when appropriate and keep untrusted data out of shell commands. Treat captured output and exceptions as sensitive.

## Reproducible tests

Use the [trainer runner](../../../../../experiments/adapter-train/README.md#local-checks), pinned hashes and [unittest](https://docs.python.org/3.11/library/unittest.html). Exercise empty, malformed and boundary inputs with temporary fixtures. Keep tests offline and independent of time, order and tracked files.

| Symptom | First check |
| --- | --- |
| A sibling import fails in isolated mode | Check the entry point and explicit import paths. `-I` excludes the working and script directories from the default search path. |
| Dependency hash mismatch | Check the pinned wheel and supported platform. Keep hash verification enabled. |
| A trainer module skips or runs no tests | Check discovery and required test dependencies. The runner rejects these cases. |
| A job cannot read private data | Verify access and the pinned dataset revision without printing secrets. |

For a measured slowdown, reproduce the same input and seed, profile CPU with `cProfile` or allocations with `tracemalloc`, then repeat on the same interpreter. Keep traces private and separate timing reports from deterministic tests.
