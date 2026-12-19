# Python

Follow the [Google Python Style Guide](general/google-python-style-guide.md) and the [Python practices](general/general-practices.md) when writing or reviewing Python. Keep imports explicit, avoid mutable defaults, annotate interfaces and let callers handle meaningful exceptions. Use lazy logging with safe arguments. Apply the [shared rule on comments](../conventions.md#comments) to docstrings.

- For signatures and data structures, apply [code style](general/code-style.md). Keep syntax compatible with the trainer’s Python 3.11 tests, including postponed annotations where needed.
- For inputs and failures, apply [error handling](general/error-handling.md). Validate at the boundary, catch specific errors and preserve the cause.
- For dates and time zones, apply [datetime guidance](general/datetime.md). Distinguish a calendar date from an instant.

Check the [trainer workflow](../../../../.github/workflows/trainer.yml) for the supported interpreter. Use the project’s [trainer and test runner](../../../../experiments/adapter-train/README.md) and pinned dependencies. Keep runs reproducible and tests offline. Follow [data and evaluation rules](../../assistant/model.md) for held-out answers, scoring and uploads. Repository automation belongs in Rust.

Adapted from [Google](https://github.com/google/styleguide/blob/c0dac57f2c52b7ddd228d5ffdf4040436f4d8880/pyguide.md) ([CC BY 3.0](../licenses/google-styleguide-LICENSE)) and [Owen Lamont’s skills](https://github.com/owenlamont/skills/tree/28e65a0ad298a69078d32460feb849209e1f95d8/skills) ([MIT](../licenses/owenlamont-skills-LICENSE)). The traceback table and profiling workflow adapt [Bama](https://github.com/daveebbelaar/bama/tree/22dc792ea040a35270c219c669f626594267aa1f/skills/code) ([MIT](../licenses/Bama-LICENSE)).
