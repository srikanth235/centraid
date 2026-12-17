# CI

[gate.yml](../../../.github/workflows/gate.yml) owns job selection, timeout values, actions and artifact names. The required aggregator is `ci-pass`. Branch protection changes require the owner.

- On PRs, `changes` selects Android and iOS by path. Pushes to main and manual runs enable both. The JVM job runs independently.
- `gate` installs [the gate tools](../../../.github/actions/gate-tools/action.yml), runs `sh .githooks/pre-commit --all` and `cargo xtask gate --profile pr`. The separate `mobile-jvm` job runs the JVM profile.
- Android compiles debug Kotlin and runs debug unit tests. iOS runs the unit suite with `CENTRAID_IOS_UNIT_ONLY=1`. See [nightly](release.md) for additional builds, accessibility and emulator coverage.
- PRs also run dependency review and a title check (Dependabot skips the latter). `ci-pass` aggregates the results even when a native job was skipped.

## The cargo cache

[Setup](../../../.github/actions/setup/action.yml) restores Rust caches under the job key. Only the main gate opts into PR saves. Other jobs retain the default to limit eviction (#637). A PR may read the main fallback and writes its own ref.

## One push cancels the run in flight

The workflow has `concurrency: group: gate-<PR number, or the ref>` with `cancel-in-progress: true`. A new push to a PR cancels that PR's running jobs and starts again. Pushes to `main` share the group for the ref, so a later push cancels an earlier one. A cancelled run is not a failure to investigate. Push once the change is ready and do not stack small pushes.

## `crates/xtask/src/ci.rs`

- It implements the gate's `ci-policy` step.
- `action_pins` reads every `.yml` under `.github/`. Every `uses:` that is not a local `./` path must end in a 40-hex commit SHA. A tag or branch is a finding with the file and line. Keep the trailing `# vX.Y.Z` comment.
- `ci-policy` then runs `actionlint`. It is a `SKIP` locally if the binary is missing, and a `FAIL` in CI.

## Where the failure detail lives

1. The job log shows the one line per step and, for a failed step, the last line of stderr and the artifact directory. A step that runs a command buffers its output and prints none of it. The `rules`, `doc-links` and `design` steps, and the pin check of `ci-policy`, do print their findings.
2. When the `gate` job fails it uploads the artifact **`gate-pr-artifacts`** (`target/xtask/**`, kept 7 days). Inside, the paths start at the profile: `pr/test/stderr.log` for the test step, and `pr/<step>/command.txt`, `stdout.log` and `stderr.log` for any command step. `findings.txt` is the evidence for the internal steps. If xtask itself fails to compile there is no artifact: read the job log.
3. Download it with `gh run download <run-id> -n gate-pr-artifacts`.
4. On failure, look for `android-test-results-<run-id>` or `ios-pr-verification-<run-id>`. Room review capture is [opt-in](mobile-commands.md#maestro). The nightly engine job reports in its log.
5. To reproduce a failed step, run `cargo xtask gate --profile pr --lane <step>`.
