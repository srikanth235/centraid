# CI

`.github/workflows/gate.yml` is the required PR gate. `android-photo-delete.yml` also runs on pull requests, with path filters for its instrumented Android test. The gate also runs on every push to `main` and on `workflow_dispatch`. Nothing in it is path-filtered, because a filtered-out job reports no status and a required check that never reports blocks the PR. For the profiles themselves see [gate](gate.md).

## The jobs

- **`gate`**: ubuntu, 120 minutes. Full history is fetched, because `buf breaking` compares against `main` and the released tags. It installs the gate's tools, runs `sh .githooks/pre-commit --all`, then runs `cargo xtask gate --profile pr`. The pins (nextest with a SHA-256 check, actionlint, buf, and `cargo-deny` if absent) are in `.github/actions/gate-tools` only; `nightly.yml`'s `gate` job uses the same action. The cargo cache (key `gate`) is saved from pull requests as well as `main`; see below.
- **`engine`**: the on-device chat's llama.cpp build is too slow for the `pr` profile, so this job runs `clippy` and `cargo test` over `centraid-assist-llama` and `centraid-core-ffi` with the `llama` feature on. The real-model tests are `#[ignore]`d because they need a GGUF file the repo does not carry.
- **`ios`**: macOS, 90 minutes. It builds the simulator and device cores with llama, compiles the Swift app, runs the XCTest unit tests (`verify-ios.sh unit`) and builds the generic iPhone app without signing. The generic-device build runs when the Rust core step succeeded, including after simulator verification fails; simulator failures retain their failed job outcome. On a pull request it does not run the accessibility audit UI tests (`mobile/iosApp/UITests`) or the Reduce Motion pass: `verify-ios.sh ui` runs them on the seeded demo vault, exports the light/dark screenshot attachments, and is the **`ios-ui`** job of `nightly.yml` and of `gate.yml` on `main` pushes (not a required check).
- **`android`**: ubuntu, 45 minutes. It runs `compileDebugKotlin` on the runner's SDK, which type-checks the Compose shell without packaging the native libraries, then runs the whole `testDebugUnitTest` suite, including the shared-fixture `BackupCheckControlsTest`. It saves those JUnit results before a filtered, opt-in `RustRoomReviewCaptureTest` run records full-room Robolectric/Compose previews from real Rust Room fixtures. The latter are uploaded as review artifacts with a provenance receipt; they are not committed goldens or device screenshots.
- **release build**: not on pull requests. `gate` runs `cargo xtask gate --profile nightly --lane release-build` as a step on `main` pushes only; the `nightly` profile carries it too.
- **`dependency-review`**: pull requests only. It reads the PR's dependency diff and fails on high severity or an AGPL or GPL-3.0 licence in a new dependency.
- **`pr-title`**: pull requests, except Dependabot. It runs `.githooks/commit-msg` over the title, because a squash merge's subject is the PR title. The form is `type(scope): subject (#N)`.
- `crates/xtask/README.md` names `gate`, `engine`, `dependency-review` and `pr-title` as the required checks. Branch protection is set outside the repository, so renaming a job is an owner change.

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

`nightly.yml` runs at 05:30 UTC: `gate --profile nightly`, `gate --profile mobile-jvm`, the `ios-ui` job and the prebuilt-core lane. Its artifacts are `nightly-gate-artifacts`, `nightly-mobile-jvm-artifacts` and `nightly-ios-ui-verification`. When `gate`, `mobile-jvm` and prebuilt-core pass it moves `refs/candidates/latest`, which `release.yml` requires a tag to point at. `ios-ui` does not hold the candidate back: its accessibility findings are a nightly backlog, not a v0 blocker (owner, 2026-12-06, #1257). `codeql.yml`, `trainer.yml` and the `lane-*.yml` and `release.yml` files are separate and are not part of the PR gate.

`lane-prebuilt-core.yml` builds six CLI binary triples and gateway binaries on Linux and macOS, with required triples and identity/checksum verification. The mobile release lane is an explicitly dispatched, unsigned iOS device archive. It uploads `release-ios-archive`, receives no signing secrets, and does not submit to a store.
