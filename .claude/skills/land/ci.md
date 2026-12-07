# CI

`.github/workflows/gate.yml` is the pull request gate, with `ci-pass` as its required aggregator check. It also runs on every push to `main` and on `workflow_dispatch`. Native mobile jobs (`android`, `ios`) and `mobile-jvm` are path-filtered by the `changes` job; `ci-pass` always runs and fails if any non-skipped upstream job failed, so branch protection only needs `ci-pass`. For the profiles themselves see [gate](gate.md).

## The jobs

- **`changes`**: inspects changed paths on pull requests so non-mobile edits skip Android and iOS builds. On `main` and `workflow_dispatch`, mobile jobs run unconditionally.
- **`gate`**: ubuntu, 120 minutes. It installs the gate's tools, runs `sh .githooks/pre-commit --all`, then runs `cargo xtask gate --profile pr`. The pins (nextest with a SHA-256 check, actionlint, buf, and `cargo-deny` if absent) are in `.github/actions/gate-tools` only; `nightly.yml`'s `gate` job uses the same action. The cargo cache (key `gate`) is saved from pull requests as well as `main`; see below.
- **`mobile-jvm`**: ubuntu, runs `cargo xtask gate --profile mobile-jvm` when mobile/core/contract inputs change.
- **`android`**: ubuntu, 45 minutes, path-gated. Runs `compileDebugKotlin` and `testDebugUnitTest` (including `BackupCheckControlsTest`), and saves JUnit results and `RustRoomReviewCaptureTest` review artifacts (`android-room-review-<run-id>`).
- **`ios`**: macOS, 90 minutes, path-gated. On pull requests, sets `CENTRAID_IOS_UNIT_ONLY=1` for fast unit verification without launching the UI accessibility suite or generic device archive; full UI/accessibility tests and generic device archive build run in `nightly.yml`.
- **`dependency-review`**: pull requests only. Reads the PR's dependency diff and fails on high severity or an AGPL or GPL-3.0 licence in a new dependency.
- **`pr-title`**: pull requests, except Dependabot. Runs `.githooks/commit-msg` over the title (`type(scope): subject (#N)`).
- **`ci-pass`**: `if: always()`, aggregates `gate`, `mobile-jvm`, `android`, `ios`, `dependency-review` and `pr-title` into one required status check.

`crates/xtask/README.md` names `ci-pass` as the required branch-protection check. Branch protection is set outside the repository, so renaming a required check is an owner change.

## The cargo cache

`.github/actions/setup` restores `Swatinem/rust-cache` under the `cargo-cache` key everywhere. It saved only from `main` so that PR branches would not fill the repository's 10 GB cache pool (#637); the cost was that a PR far from `main` compiled cold on every push (50 to 70 minutes against about 24 warm). The `cargo-cache-save-pr` input (default false) lets a job save from a pull request too, and only the `gate` job sets it. GitHub scopes a PR's cache to its own ref, so a PR can read `main`'s as the fallback and can never replace it. The pool still evicts least recently used first, and `main`'s `gate` cache is read on every PR run, so it stays fresh. `engine`, `ios` and `android` stay main-only: they would gain a warm second push too, but each PR would add a cache of its own to the pool.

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
4. `ios` uploads `ios-review` (readable logs and exported screenshots) and `ios-verification` (the full evidence, including `.xcresult` bundles) every time. The separate review archive keeps screenshots accessible without downloading the raw result bundles. `engine` uploads nothing, so its detail is the job log. `android` uploads `android-room-review-<run-id>` every time with Core Room fixtures, review renderings, capture provenance, and the preserved unit-test JUnit results.
5. To reproduce a failed step, run `cargo xtask gate --profile pr --lane <step>`.

## Other workflows

`nightly.yml` runs at 05:30 UTC: `gate --profile nightly` (`CENTRAID_SIM_SEEDS=24`, including `design-render`, `backup-volume`, `nightly-drills`), `mobile-jvm`, `engine` (the `llama`-enabled check over `centraid-assist-llama` and `centraid-core-ffi`), `ios` (the XCTest unit suite and the generic-device build on `macos-26`), `ios-a11y` (the accessibility UI tour on the seeded demo vault), `android-emulator` (every instrumented Android test on an API 34 emulator, such as the MediaStore deletion and platform PDF checks), and `prebuilt-core`. Its artifacts are `nightly-gate-artifacts`, `nightly-mobile-jvm-artifacts`, `ios-nightly-verification`, `ios-a11y-nightly-verification` and `nightly-android-emulator-log`. When every job but `ios-a11y` passes, `promote-candidate` moves `refs/candidates/latest`, which `release.yml` requires a tag to point at. `ios-a11y` does not hold it back: its findings are a nightly backlog, not a v0 blocker (owner, 2026-12-06). `codeql.yml`, `trainer.yml` and the `lane-*.yml` and `release.yml` files are separate and are not part of the PR gate.

`lane-prebuilt-core.yml` builds six CLI binary triples and gateway binaries on Linux and macOS, with required triples and identity/checksum verification. The mobile release lane is an explicitly dispatched, unsigned iOS device archive. It uploads `release-ios-archive`, receives no signing secrets, and does not submit to a store.
