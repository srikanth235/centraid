# The gate

Run `cargo xtask gate --profile <local|pr|nightly|mobile-jvm>` before calling a change done. CI and test guidance are in [ci](ci.md) and [tests](tests.md).

## The profiles

- `local`: `fmt`, `clippy`, `test`, `rules`, `doc-links`. Runs the workspace test suite (`cargo nextest run --workspace --no-fail-fast` plus doctests when nextest is installed, else `cargo test --workspace`) and skips slow external tools.
- `pr`: `local` steps plus `buf` (`buf lint`; `buf breaking` runs once a `v*` release tag exists), `deny`, `ci-policy`, `release-build`, `sites`, `design`, `fault-door`. `release-build` builds `centraid-core-ffi` and checks linked release outputs for debug-only loaders.
- `nightly`: `pr` plus `design-render` (Chrome light-board audit), `backup-volume` (ignored volume tests) and `nightly-drills` (full-scale restore drill, then the ignored `backup_sim` sweep: 24 seeds with `CENTRAID_SIM_SEEDS=24` and every planted bug over 60 seeds). A pull request runs `backup_sim` on three fixed seeds (0, 4, 8).
- `mobile-jvm`: builds `centraid-core-ffi`, runs `./gradlew mobileJvm`, then checks design drift. It does not compile Compose or run on a device; see [mobile](mobile.md).
- `--lane <name>` selects one step; an unknown name fails.

`sites` runs in `pr` when its build inputs change, always in `nightly`, or when selected explicitly. `cargo xtask design` generates native design tables, site styles and dark boards; `design-render` checks light boards in Chrome on `nightly`.

## Reading output

Each step prints `ok`, `SKIP` or `FAIL`, then the final profile verdict. All steps run even after a failure. A skip names what is missing. Missing external tools (`cargo-deny`, `buf`, `actionlint`) skip locally and fail under CI. Evidence lives in `target/xtask/<profile>/<step>/`: commands, stdout/stderr or internal findings.

## Structural rules

`cargo xtask rules` prints every rule and every finding. `PENDING` means the subject is absent, not that it passed. The full 16-rule table is in `crates/xtask/README.md`. Query-plan exceptions remain in `contracts/query-plan-allowlist.json`, read by domain tests.

## Counts, not seconds

Never assert on seconds. Bound work by construction (keyset pages and limits), and assert statements, calls, rows and sizes. Step timings are information; CI job timeouts catch hangs. The backup streaming pipeline retains its 16 MiB memory limit.

Fix code rather than weaken a test, lint, budget or allowlist. Preserve the query-plan checks and streaming memory limit.
