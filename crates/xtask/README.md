# `cargo xtask` — the cross-cutting gate

`cargo xtask gate --profile <local|pr|nightly|mobile-jvm>` is the **only** gate entrypoint CI runs ([#1020](https://github.com/srikanth235/centraid/issues/1020)). Rule two of this repository is "never compromise on tooling". Cross-cutting rules for the Rust core and the Kotlin and Swift shells live here; the static site bundle uses Bun only for its build and smoke scripts.

```bash
cargo xtask gate --profile local     # the edit-run loop
cargo xtask gate --profile pr        # what every pull request satisfies
cargo xtask gate --profile nightly   # pr + backup volume tests
cargo xtask gate --profile nightly --lane <name>   # one step
cargo xtask gate --profile mobile-jvm  # the Kotlin half, on its own
cargo xtask rules                    # the 16 structural rules
cargo xtask release <subcommand>     # classify, matrix, prepare, publish, restamp, sync-versions, verify-secrets, notes
cargo xtask design [--check]         # every design artifact from design/tokens.toml (shells, sites, tokens.css, parts, dark mockups); --check fails on any stale file, board finding or site-lint finding
cargo xtask doc-links                # every relative markdown link and in-repo anchor resolves
cargo xtask repo-root                # which tree the path-based rules will scan
cargo xtask backup-fake <condition>  # the real gateway answering one named condition, to pair a phone with (test tooling; .claude/skills/backup/harness.md)
cargo xtask artifact-key --triple <t>  # the prebuilt core's cache key
```

## The tree a run scans is **the current directory's**

Every path-based rule — `sql-confinement`, `no-listening-socket`, `commonmain-no-platform-import` — reads files under one root, and that root is resolved when the binary RUNS: `git rev-parse --show-toplevel` from the current directory, then a walk up for the `rust-toolchain.toml` + `Cargo.toml` pair only the root carries, then the compile-time manifest path with a warning on stderr. The `sites` step selects changes by its declared build inputs; it is not one of these root-scanning rules.

A root baked in at compile time (`env!("CARGO_MANIFEST_DIR")`) would be wrong under a shared `CARGO_TARGET_DIR`: the cached binary belongs to whichever worktree built it last, the gate scans **that** worktree, and the failure direction is _reports clean_ ([#1020](https://github.com/srikanth235/centraid/issues/1020)). `cargo xtask repo-root` prints the answer in one line, and `crates/xtask/tests/repo_root.rs` runs the compiled binary from a second checkout and asserts it reports that checkout.

## The profiles

Profiles share the common checks in four beats (`local`, `pr`, `nightly`, `mobile-jvm`). The source is `src/gate.rs`.

| Profile | Steps | Where it runs |
| --- | --- | --- |
| `local` | `fmt`, `clippy`, workspace `test` (and doctests with nextest), `rules`, `doc-links` | edit loop |
| `pr` | `local` plus `buf`, `deny`, `ci-policy`, `sites`, `design`, `fault-door` | every PR and push to `main` |
| `nightly` | `pr` plus `release-build`, `design-render`, `backup-volume`, `nightly-drills` | nightly workflow |
| `mobile-jvm` | builds FFI, shared Kotlin JVM tests, design drift | PR (when mobile/core changes), nightly and on demand |

Adapter bytes are verified before the test step. `release-build` builds `centraid-core-ffi` and checks linked outputs for debug-only loaders. Most crates collapse integration tests into a single `tests/suite/main.rs` harness (`single-test-harness`), keeping only a short allowlist (`crates/vault/tests/durability.rs`, `crates/core-ffi/tests/contract.rs`, `crates/centraid/tests/restore_drill.rs`) as standalone binaries so test link times stay low without sacrificing coverage. `buf breaking` stays deferred until a `v*` git tag exists; `buf lint` runs on every `pr` run.

`centraid-vault` and `centraid` keep their restore drills tested in `test`: `centraid-vault`'s snapshot-plane drill runs under `suite::restore_drill` against the in-memory store, and `crates/centraid/tests/restore_drill.rs` runs the phone core against the real gateway harness (with heavy night-scale cases marked `#[ignore]` and run by `nightly`'s `nightly-drills` step, [#1080](https://github.com/srikanth235/centraid/issues/1080)). `crates/domain`'s `kind_action_registry`, `census`, and `read_registry` tests run in `centraid-domain`'s `suite` binary.

**No profile fails for taking long** (owner ruling 2026-11-04). The wall-clock budgets that used to be enforced here — a per-profile ceiling in `gate-budgets.json`, the warm/cold `local` scoring against `coldLocalProfileSeconds`, the compile-time ceilings (`releaseBuildSeconds` and the rest of `compile-time.json`), the `call-budget` and `search-budget` p95 steps and `cargo xtask measure` — are removed: they flaked on a shared or loaded machine (a `search-budget` p95, a `write_costs` call ceiling and the `pr` profile's 1500 s all failed in one afternoon while several gates ran at once) and blocked unrelated changes. `cargo xtask gate` still prints each step's seconds and a total, as information. What stays is a hang backstop, not a budget: each CI job's `timeout-minutes`. Work that must stay bounded is bounded by construction (keyset pages, `LIMIT`s) and by tests that **count** work — statements, calls, rows — never seconds.

`mobile-jvm` is the Kotlin half, and it is **not** a superset of anything. Its one step builds `centraid-core-ffi` (without the `llama` feature: no Kotlin spec loads a model, and llama.cpp's cold build is too slow for this profile), runs `./gradlew -p mobile mobileJvm` (`:core:jvmTest` — a real ABI round trip against the real cdylib), then runs the design drift check (`cargo xtask design --check`, in process) and fails on drift. On PRs, `gate.yml` runs it when mobile, core, or contract paths change; `nightly.yml` runs it unconditionally.

**A missing mobile tree fails.** This profile does not compile Compose or run simulators or devices. The PR workflow runs Android and fast unit iOS checks when their paths change (and full iOS verification in nightly); physical-device verification is described in [mobile/README.md](../../mobile/README.md).

### The `design` step

`cargo xtask design` generates every design artifact from `design/tokens.toml` ([#1173](https://github.com/srikanth235/centraid/issues/1173)): `mobile/iosApp/Design/{Theme,Catalog,Words,DesignScale}.swift`, the `Assets.xcassets/Colors` colour sets (light and dark built in), the font copies, the Android `Tokens.kt`, `Catalog.kt`, `Words.kt`, `res/values/{colors,dimens}.xml`, `res/values-night/colors.xml`, the home site's `centraid-tokens.css` and `fonts/`, and, for the boards, `design/mockups/tokens.css`, and the part regions of every board, and the board checks (`design_boards.rs`: raw colours, parts, links, retired words, the rules board's swatches, `boards.json` against the files). Dark is no file: the viewer and `cargo xtask design render --dark` set `data-theme="dark"` on a board as they load it, and the generator deletes a `XDark.dc.html` it finds beside `X.dc.html`. The home site's sheet is `design_site.rs`: the colour roles, spacing, radii and touch type scale are the shells' own `[native.*]`, and the rest (desktop overrides, page-scale values, font subsets) is `[site]`. The kit's words are read from the text of `crates/screens/src/strings/{shared,home}.rs` (a row it cannot parse, an unknown escape or a missing key is an error), so this tool does not depend on the screens crate. Output is generated already formatted: nothing runs after it.

`cargo xtask design --check` regenerates into memory and fails listing every file that differs (changed, missing, or stray in a directory the generator owns), and lints what the home site authors on top of the sheet (`scripts/home-site`): a font CDN, a literal `font-family`, a retired `paper`/`night` theme name, or a `var(--x)` that names nothing the sheet or the file declares. It replaced the retired site-token script. The gate's `design` step (`pr` and up; also the last part of `mobile-jvm`) runs the same comparison in process, and also fails on a generated file that is not tracked by git. It replaced the `emitters` step, which ran two bun scripts and `bun run format`. `crates/xtask/src/design_checks.rs` carries the guarantees formerly covered by the removed TypeScript design package's tests that the generator does not give by construction (see its header).

### The `fault-door` step

The one step that compiles the tree with a feature on: `cargo test --workspace --features centraid-core-ffi/debug-fault --test contract a_real_panic_inside_call_poisons_the_handle_through_the_abi`. It is `--workspace` rather than `-p centraid-core-ffi` for the reason in the last paragraph of this file: under the workspace's feature resolution the feature rebuilds four units (`centraid-core`, `centraid-core-ffi`, their build scripts, the `contract` binary), where `-p` re-resolved the graph and rebuilt 164. `restore-drill` names its target across `--workspace` for the same reason. `debug-fault` makes an `act` on `debug`/`panic` panic inside `Handle::call`, which is how clause 9 of the C ABI gets proved against the real library rather than against a shell's fake. It exports no symbol (the FFI contract tests still count five) and is off in every other step and every release profile; a default build answers that act as one on an unknown app, and `the_fault_door_is_absent_from_a_default_build` asserts that. Its first run found `centraid_next_event` answering `TIMEOUT` on a poisoned handle instead of `PANICKED`.

## What every step prints

Three verdicts, no fourth:

```
  ok    clippy              3.1s  cargo clippy --workspace --all-targets -- -D warnings
  SKIP  deny                0.0s  cargo-deny is not on PATH — … `cargo install cargo-deny --locked`
  FAIL  test                1.4s  `cargo test --workspace` exited 101 — … · artifact: target/xtask/pr/test
```

Output is buffered and printed only on failure; **every step prints one line whatever it does**, because a silent gate is not a gate. Every step runs even when an earlier one failed, so one pass tells you everything that is wrong.

### Failure artifacts

A failing step writes its whole output under `target/xtask/<profile>/<step>/` — `command.txt`, `stdout.log`, `stderr.log`, or `findings.txt` for the two internal steps — and the step's one line names the directory. `gate.yml` and `nightly.yml` upload `target/xtask/**` on failure.

### The `deny` step's posture

`cargo-deny` is a separate binary. When it is absent the step **loud-skips with the install command locally** and **fails in CI**, where the workflow installs it and a missing binary is therefore an infrastructure failure. The contract exists because a guarded skip that could be mistaken for a pass is worse than no lane at all. The policy is the repo's one shared [`deny.toml`](../../deny.toml); there is no per-crate copy to drift.

`cargo nextest` gets the same treatment in the other direction: `test` uses `cargo nextest run --workspace --no-fail-fast` when the binary is on PATH and `cargo test --workspace --no-fail-fast` when it is not, and the step's line says which one ran. nextest never runs doctests, so its branch is followed by `cargo test --workspace --doc` over the libraries it just built: the two branches run the same tests, and a doctest written tomorrow is not silently skipped because the runner changed. `.github/actions/gate-tools` (used by `gate.yml` and `nightly.yml`) installs a pinned, checksum-verified nextest release binary ([#1047](https://github.com/srikanth235/centraid/issues/1047)).

### The `ci-policy` step

Standing checks over `.github/**`, run on every pull request. Cargo dependency sources are checked by `cargo-deny`.

| Step | What it runs | Verdict today |
| --- | --- | --- |
| `ci-policy` | every third-party `uses:` under `.github/` pinned to a 40-hex commit SHA (`ci::action_pins`), then `actionlint` | green, under a second |

**Inherited red is named, never hidden** (D-1020-B1): a step whose target is red today stays on the gate and red, rather than leaving it.

`engine` runs in `nightly.yml` because a cold llama.cpp build (about five minutes) is too slow for the PR profile, so `centraid-core-ffi`'s `llama` feature is off in `gate` and `mobile-jvm`. `nightly.yml`'s `engine` job checks the engine with it on: `cargo clippy -p centraid-assist-llama -p centraid-core-ffi --all-targets --features centraid-core-ffi/llama -- -D warnings` and `cargo test` over the same.

`dependency-review` is its own job in `gate.yml`: it is a GitHub Action reading the PR's dependency diff through the API rather than a command over the tree, so it cannot be a step of `cargo xtask gate`.

### The `doc-links` step

Every relative link, in-repo anchor, and backticked repository path in the repository's markdown resolves — the statute for "broken internal links are bugs" (Q-1005-1). The `local`, `pr` and `nightly` profiles run this offline check. URLs with `http:`, `https:`, `mailto:` and every other scheme are skipped. It checks inline links and images, reference definitions, and `href`/`src` in embedded HTML, outside fenced code, inline code and HTML comments. Backticked repo-rooted and crate-relative paths are checked too, with optional trailing line-number citations; a path marked `(target)` is permitted until built, and the first lines of a historical snapshot can identify stale path citations. Globs and angle-bracket placeholders are examples, not paths. The verbatim security skills copied under `security/general/` use the generated [`security/general/INDEX.md`](../../.claude/skills/stack/security/general/INDEX.md) source commits to distinguish upstream code-path examples from Centraid paths; their Markdown links are still checked. The file part must be a file or directory **git knows about** (a file git ignores resolves here and 404s everywhere else, and a case difference resolves on macOS and breaks on Linux), and a `#fragment` into a markdown file must be a heading's GitHub slug or an explicit `id`/`name`. Line anchors (`#L10`) and fragments into other file types are skipped.

In first-party [skills](../../AGENTS.md#skills), [the command check](src/doc_links/skills.rs) also reads inline code and lines beginning with `cargo xtask`, including shell examples. It checks concrete arguments against the CLI and gate lanes against the selected profile, without executing anything. Bare names and usage templates get a command-name check. It does not interpret shell syntax, arguments forwarded to another program or other commands. Skill pages above 500 words for an entry point or 2,000 for a reference get an advisory warning. See the [manual cases](../../scripts/skill-evals/README.md) for behaviour checks.

What it does not inspect is the append-only record, where a finding could never be fixed, plus inline path examples in provenance-indexed security copies. Links _into_ a frozen section remain checked, and all excluded coverage is named in the step's line. There is no allowlist of findings and no narration tripwire: "history is cited, never narrated" is a judgement a scanner cannot make, and one that tried would teach authors to phrase around it. The rule is the module doc of [`src/doc_links.rs`](src/doc_links.rs); `cargo xtask doc-links` runs it alone.

### The `sites` step

`bun run docs:build && bun run docs:smoke`. Runs unconditionally in `nightly`, and in `pr` only when `scripts/*-site/**`, `contracts/schema/**`, package metadata or site workflow inputs changed (otherwise loud-skipped unless forced with `--lane sites`).

## Required checks

Branch protection's single required check is **`ci-pass`**, the aggregator job in [`gate.yml`](../../.github/workflows/gate.yml) (`if: always()`), which fails if any non-skipped upstream job (`gate`, `mobile-jvm`, `android`, `ios`, `dependency-review`, `pr-title`) fails. Branch protection is configured outside the repository, the same way the code-owner review requirement is; renaming `ci-pass` is an owner change to branch protection in the same breath. (`native-python`, the trainer's CPU suite, was removed from this list when the Python data tooling was retired, #1171; the suite now runs from `.github/workflows/trainer.yml`, not on pull requests.)

## `cargo xtask artifact-key` (#1020, D-1020-G2)

The prebuilt core's cache key. `--triple` is required; `--features`, `--profile` and `--explain` are optional. The exact rule — what is in the key, what is deliberately not, and both halves of the `Cargo.lock` case — is the module doc of [`src/artifact.rs`](src/artifact.rs).

## Debuginfo, and the one-command escape hatch (#1020, D-1020-G7)

`[profile.dev]` and `[profile.test]` carry `debug = "line-tables-only"` with `split-debuginfo = "unpacked"`, and dependencies carry `debug = false`. A backtrace still names the file and the line. The measurement that decided it is in the root `Cargo.toml`'s comment: 7.7 GB of test executables became 0.50 GB, and the biggest single one went from 387 MB to 43 MB.

**When you need the full type and variable tables for one debugging session:**

```bash
CARGO_PROFILE_DEV_DEBUG=2 cargo test -p centraid-vault
```

One command, one crate, nothing committed. Do not put it in a script — a profile change that is always on is the profile, and this one was measured out on purpose.

## The structural rules

`cargo xtask rules` runs each rule below. Missing subjects report `PENDING`; every finding is printed. The source scanners exempt `crates/xtask` because it contains their patterns.

| Rule | Checks |
| --- | --- |
| `sql-confinement` | SQL stays in the ontology, vault, domain and search crates. |
| `no-listening-socket` | Only the gateway opens a listener. |
| `commonmain-no-platform-import` | Common Kotlin sources import no platform APIs. |
| `gateway-harness-out-of-release` | The gateway test harness stays out of release dependencies. |
| `vault-connections-do-not-checkpoint` | Only the vault owner controls WAL checkpoints. |
| `single-test-harness` | Crates collapse integration tests into `tests/suite/main.rs` outside the explicit allowlist. |
| `sqlite-page-flag` | Every SQLite build enables the page virtual table. |
| `native-spells-no-screen-id` | Native shells draw routes rather than hard-code screen IDs. |
| `native-names-no-command` | Native shells do not name vault commands. |
| `walker-platform-law` | Platform walkers preserve source and permission boundaries. |
| `health-read-only` | Health manifests/entitlements and HealthKit/Health Connect sources request read access only. |
| `status-line-no-close-key` | Neither status message in the protocol, nor either shell's status line, carries a close key. |
| `one-keyboard-toolbar` | The only keyboard toolbar is the kit's capsule (`KitKeyboardToolbar`, `KeyboardToolbar`); no `.keyboard` toolbar placement, input accessory or hand-built keyboard bar. |
| `form-save-gate` | The explicit Save is built only in `room/form.rs`, so Save stays off until a field changes in every structured form. |
| `skeleton-is-neutral` | The kit's loading placeholders fill with the neutral `skel` role and name no accent or hue. |
| `no-host-clock-in-ddl` | DDL uses the vault clock. |
| `every-database-has-an-id-and-a-ladder` | Each database has its own identity and migration ladder. |
| `no-key-value-state-table` | State belongs in typed schema columns. |
| `phone-authority-needs-verify` | Phone authority changes require verification. |
| `generated-lists-are-fresh` | Committed schema-derived lists match their inputs. |

The query-plan allowlist is [contracts/query-plan-allowlist.json](../../contracts/query-plan-allowlist.json), read by domain tests. It has no exceptions today. There are no generic measurement ledgers.

## Why `--workspace --test` and not `-p`

Alternating `cargo test -p <one crate>` with `cargo test --workspace` costs minutes each way (185.8 s and 161.7 s were measured against 2.4 s for either command repeated), because one package's feature resolution is not the workspace's union, so the two commands invalidate each other's artifacts. That is why `restore-drill` and `fault-door` name their targets across `--workspace`, and why `local`'s narrowing is a nextest filter and not `-p`.
