# The gate

Run `cargo xtask gate --profile <local|pr|nightly|mobile-jvm>` before calling a change done. CI and test guidance are in [ci](ci.md) and [tests](tests.md).

## The profiles

- `local`: `fmt`, `clippy`, `test`, `rules`, `doc-links`, then focused `restore-drill`, `registry`, `prompt-injection` and `model-record` suites. `test` narrows to affected crates and dependents; `cargo xtask test-plan` explains the selection. `CENTRAID_GATE_TESTS=all` widens it; `CENTRAID_GATE_BASE` names another base. Without nextest, the whole workspace runs.
- `pr`: `fmt`, `clippy`, the whole workspace's tests and doctests, `rules`, `doc-links`, `buf`, `deny`, `ci-policy`, `sites`, `design`, `design-render`, `fault-door`. The workspace test already contains the focused local suites. Adapter bytes are verified before tests.
- `nightly`: `pr` plus `release-build` (builds `centraid-core-ffi` and checks linked release outputs for debug-only loaders; also run on `main` pushes by `gate.yml` as `--profile nightly --lane release-build`) and `backup-volume`, which runs the ignored volume tests and asserts counts and data, and `backup-sim`, which runs `backup_sim`'s ignored full seed sweep (PRs run four fixed seeds).
- `mobile-jvm`: builds `centraid-core-ffi`, runs `./gradlew mobileJvm`, then checks design drift. It does not compile Compose or run on a device; see [mobile](mobile.md).
- `--lane <name>` selects one step; an unknown name fails.

`sites` runs in `pr` when its build inputs change, always in `nightly`, or when selected explicitly. `cargo xtask design` generates native design tables, site styles and dark boards; `design-render` checks light boards in Chrome.

## Reading output

Each step prints `ok`, `SKIP` or `FAIL`, then the final profile verdict. All steps run even after a failure. A skip names what is missing. Missing external tools (`cargo-deny`, `buf`, `actionlint`) skip locally and fail under CI. Evidence lives in `target/xtask/<profile>/<step>/`: commands, stdout/stderr or internal findings.

## Structural rules

`cargo xtask rules` prints every rule and every finding. `PENDING` means the subject is absent, not that it passed. The full rule table is in `crates/xtask/README.md`. `cargo xtask rules copy` rejects every copy finding; `--list` names keys and `--print` reports counts. It has no debt allowance. Query-plan exceptions remain in `contracts/query-plan-allowlist.json`, read by domain tests.

## Counts, not seconds

Never assert on seconds. Bound work by construction (keyset pages and limits), and assert statements, calls, rows and sizes. Step timings are information; CI job timeouts catch hangs. The backup streaming pipeline retains its 16 MiB memory limit.

Fix code rather than weaken a test, lint, budget or allowlist. Preserve the query-plan checks and streaming memory limit.
