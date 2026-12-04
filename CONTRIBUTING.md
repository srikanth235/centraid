# Contributing

Centraid is a **solo-maintained** project. Review bandwidth is the bottleneck. This document is a pre-filter (issue [#468](https://github.com/srikanth235/centraid/issues/468) B4): please meet it before opening a PR.

## Before you write code

1. **Open or link an issue** using the [proposal](.github/ISSUE_TEMPLATE/proposal.yml) or [bug](.github/ISSUE_TEMPLATE/bug.yml) template. Blank issues are disabled.
2. **Discuss features before implementing** — a short issue beats a large surprise PR.
3. **Read** [AGENTS.md](AGENTS.md) / [CLAUDE.md](CLAUDE.md) and the relevant guidance under `.claude/skills/` or the package README for the area you touch.

## PR requirements

| Requirement | Detail |
| --- | --- |
| **One focused change** | One concern per PR. No drive-by refactors. |
| **Linked issue** | `Fixes #N` / `Refs #N` in the description. |
| **Testing evidence** | Commands run and results (or why not). |
| **Screenshots** | For UI changes: each affected platform you claim (iOS / Android). |
| **Green local gates** | `cargo xtask gate --profile local` while iterating; `--profile pr` before you push is the entrypoint CI runs. A site change under `scripts/docs-site/` should pass `bun install --frozen-lockfile && bun run docs:build && bun run docs:smoke`. A change under `mobile/` should also pass `cargo xtask gate --profile mobile-jvm`. |

Low-effort, fully generated PRs with no issue link, no tests, and no evidence the author ran the app will be closed.

## AI assistance policy

- Using agents is fine and expected in this repo's own workflow.
- **Your agents must read repository guidance** (`AGENTS.md`, the relevant `.claude/skills/` guide, and package README where applicable).
- **You must understand and be able to defend** every line you submit.
- **You must test** what you submit — "the model said it passed" is not enough without command output.
- Do not submit secrets, signing material, or production vault data.

## Path to maintainer trust

Rough ladder (not a bureaucracy — signal only):

1. **Good citizen** — small, linked, tested PRs that follow the language skills in `.claude/skills/`.
2. **Area regular** — repeated solid work in one area; reviews get lighter.
3. **Delegate** — maintainer may ask you to drive a follow-up issue; still solo-merge by default.

There is no guaranteed commit bit. Response cadence: see [README.md](README.md).

## What the tree refuses

The product is one Rust core under `crates/`, with `contracts/`, `mobile/`, `design/`, `copy/` and `deploy/` around it. Two rules bite hardest on a first change:

- **The gate is one command.** `cargo xtask gate --profile <local|pr|nightly|mobile-jvm>`. `pr` runs the whole workspace; `local` narrows tests to affected crates and adds named focused suites. Query-plan exceptions live in `contracts/query-plan-allowlist.json`; fix the index rather than add an exception. No gate step or test holds a wall-clock budget (owner ruling 2026-11-04). Give every worktree its own `CARGO_TARGET_DIR` (`.claude/skills/stack/rust/centraid.md`, Pitfalls).
- **`sql-confinement`.** SQL string literals appear only under `crates/{ontology,vault,search}` and `crates/domain` — an app declaration holds no SQL and never sees a `Connection`. The rule has moved real APIs rather than being widened for them, and widening it to go green is weakening a gate.

Every user-facing gate lands with a **demonstrated red** recorded in the PR description, and a claim of absence names the grep that establishes it.

## House rules pointers

- Conventional Commits + issue suffix: `type(scope): subject (#123)`, checked by `.githooks/commit-msg` on each commit and on the PR title (enable the hooks once with `git config core.hooksPath .githooks`)
- Guidance write-back: if you learn a gotcha, update the relevant `.claude/skills/` guide or package README ([AGENTS.md](AGENTS.md)) — and a footgun that cost you an hour earns a Pitfalls entry in the skill for that area
- Tools via repo entrypoints only — `cargo xtask` for Rust gates and `bun run docs:build && bun run docs:smoke` for the documentation site. Bun is not a TypeScript lint, format, or typecheck toolchain here; never use raw `npx <tool>`.

## Security

Report vulnerabilities privately — not as public issues.
