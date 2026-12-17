# The gate

Run `cargo xtask gate --profile <local|pr|nightly|mobile-jvm>` before calling a change done. CI and test guidance are in [ci](ci.md) and [tests](tests.md).

## The profiles

- `local`: `fmt`, `clippy`, `test`, `rules`, `doc-links`. Verifies [recorded adapters](../assistant/model.md) and runs the workspace test suite (`cargo nextest run --workspace --no-fail-fast` plus doctests when nextest is installed, else `cargo test --workspace`) and skips slow external tools.
- `pr`: `local` steps plus `buf` (`buf lint`; `buf breaking` runs once a `v*` release tag exists), `deny`, `ci-policy`, `sites`, `design`, `fault-door`.
- `nightly`: `pr` plus `release-build` (builds `centraid-core-ffi --release` and checks linked release outputs for debug-only loaders), `design-render` (Chrome light-board audit), `backup-volume` (ignored volume tests) and `nightly-drills` (full-scale restore drill, with `CENTRAID_SIM_SEEDS=24`).
- `mobile-jvm`: builds `centraid-core-ffi`, runs `./gradlew mobileJvm`, then checks design drift. It does not compile Compose or run on a device; see [mobile](mobile.md).
- `--lane <name>` selects one step; an unknown name fails.

`sites` runs in `pr` when its build inputs change, always in `nightly`, or when selected explicitly. [The step registry](../../../crates/xtask/src/gate.rs) owns profile membership. `cargo xtask design` generates native design tables, site styles, the boards' `tokens.css` and their part regions; `design-render` checks light boards in Chrome on `nightly`.

## Reading output

Each step prints `ok`, `SKIP` or `FAIL`, then the final profile verdict. All steps run even after a failure. A skip names what is missing. Missing external tools (`cargo-deny`, `buf`, `actionlint`) skip locally and fail under CI. Evidence lives in `target/xtask/<profile>/<step>/`: commands, stdout/stderr or internal findings.

## Structural rules

`cargo xtask rules` prints every rule and every finding. `PENDING` means the subject is absent, not that it passed. Read [the rule implementations](../../../crates/xtask/src/rules.rs) for current coverage. Query-plan exceptions remain in `contracts/query-plan-allowlist.json`, read by domain tests.

## Counts, not seconds

Never assert on seconds. Bound work by construction (keyset pages and limits), and assert statements, calls, rows and sizes. Step timings are information; CI job timeouts catch hangs. The backup streaming pipeline retains its 16 MiB memory limit.

Fix code rather than weaken a test, lint, budget or allowlist. Preserve the query-plan checks and streaming memory limit.
