# Repository tasks

Run `cargo xtask` from the repository root. The [Cargo alias](../../.cargo/config.toml) runs this crate. Use `cargo xtask --help` for the current commands and `cargo xtask gate --help` for selection flags.

## Choosing a gate

| Profile | What it checks |
| --- | --- |
| `local` | Formatting, Clippy, script checks, workspace tests, structural rules and documentation links. |
| `pr` | Adds Buf, dependency and CI policy, site checks, design consistency and a test of the FFI panic boundary. The site step can skip unaffected changes. |
| `nightly` | Adds a release build of the FFI library, board rendering, backup volume checks and recovery drills. |
| `mobile-jvm` | Builds the host FFI library, runs the Gradle `mobileJvm` task and checks generated design artifacts. See [mobile verification](../../mobile/README.md) for platform builds. |

The [profile definitions](src/gate.rs) select the steps. The [PR workflow](../../.github/workflows/gate.yml) and [nightly workflow](../../.github/workflows/nightly.yml) also run jobs outside these profiles.

```sh
cargo xtask gate --profile local
cargo xtask gate --profile pr
cargo xtask gate --profile mobile-jvm
```

## Reproducing a failure

`cargo xtask gate --profile local --lane scripts` checks tracked first-party Python, JavaScript and shell files with their own parsers. Python checks target the trainer’s 3.11 grammar and flag missing public interface annotations, relative imports, literal `shell=True` subprocess calls and missing encodings on recognized `Path` reads and writes. The same lane runs offline evaluator and viewer tests. PR and nightly runs also scan every tracked file with the commit hook. The trainer’s CPU suite uses its own [pinned environment](../../experiments/adapter-train/README.md).

Pass `--lane` to a profile that includes the step. For example, `cargo xtask gate --profile pr --lane sites` forces the site checks. For a failed subprocess, inspect `command.txt`, `stdout.log` and `stderr.log` under `target/xtask/<profile>/<step>/`. A skipped check gives a reason. Missing Buf or cargo-deny can skip a local run of the respective step and fail CI.

The test step runs the whole workspace. When cargo-nextest is available it runs nextest and then doctests. Otherwise it uses `cargo test --workspace`. For a focused check, run the affected package or suite directly.

## Common standalone checks

```sh
cargo xtask rules
cargo xtask doc-links
cargo xtask design --check
cargo xtask lists --check
cargo xtask screens-catalog --check
cargo xtask assist-drift
```

[Link checking](src/doc_links.rs) catches broken Markdown destinations and repository path examples. Verify the commands and behavior in a guide separately. For changes to generated files, review the [design sources](../../design/mockups/README.md), [vault contracts](../../contracts/README.md) or [assistant model](../assist/README.md) first.

For local backup scenarios see the [gateway harness](../../.agents/skills/backup/harness.md). Use `cargo xtask release --help` to inspect the release commands.
