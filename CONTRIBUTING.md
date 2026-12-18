# Contributing

Start with an issue, keep the change focused and show how you verified it.

## Before you write code

1. **Open or link an issue** using the [proposal](.github/ISSUE_TEMPLATE/proposal.yml) or [bug](.github/ISSUE_TEMPLATE/bug.yml) template. Blank issues are disabled.
2. **Discuss features before implementing** — a short issue beats a large surprise PR.
3. **Read** [AGENTS.md](AGENTS.md) / [CLAUDE.md](CLAUDE.md) and the relevant guidance under `.agents/skills/` or the package README for the area you touch.

## PR requirements

| Requirement | Detail |
| --- | --- |
| **One focused change** | One concern per PR. No drive-by refactors. |
| **Linked issue** | `Fixes #N` / `Refs #N` in the description. |
| **Testing evidence** | Commands run and results (or why not). |
| **Screenshots** | For UI changes: each affected platform you claim (iOS / Android). |
| **Green local gates** | `cargo xtask gate --profile local` while iterating; `--profile pr` before you push is the entrypoint CI runs. A site change under `scripts/docs-site/` should pass `bun install --frozen-lockfile && bun run docs:bundle && bun run docs:smoke`. A change under `mobile/` should also pass `cargo xtask gate --profile mobile-jvm`. |

Low-effort, fully generated PRs with no issue link, no tests, and no evidence the author ran the app will be closed.

## AI assistance policy

- Using agents is fine and expected in this repo's own workflow.
- **Your agents must read repository guidance** (`AGENTS.md`, the relevant `.agents/skills/` guide, and package README where applicable).
- **You must understand and be able to defend** every line you submit.
- **You must test** what you submit — "the model said it passed" is not enough without command output.
- Do not submit secrets, signing material, or production vault data.

## What the tree refuses

The product is one Rust core under `crates/`, with `contracts/`, `mobile/`, `design/`, `copy/` and `deploy/` around it. Two rules bite hardest on a first change:

- **The gate is one command.** `cargo xtask gate --profile <local|pr|nightly|mobile-jvm>`. The [gate definitions](crates/xtask/src/gate.rs) specify which checks run in each profile. Query-plan exceptions live in `contracts/query-plan-allowlist.json`; fix the index rather than add an exception. No gate step or test holds a wall-clock budget (owner ruling 2026-11-04). Give every worktree its own `CARGO_TARGET_DIR` (`.agents/skills/stack/rust/centraid.md`, Pitfalls).
- **`sql-confinement`.** SQL string literals appear only under `crates/{ontology,vault,search}` and `crates/domain` — an app declaration holds no SQL and never sees a `Connection`. The rule has moved real APIs rather than being widened for them, and widening it to go green is weakening a gate.

Every user-facing gate lands with a **demonstrated red** recorded in the PR description, and a claim of absence names the grep that establishes it.

## House rules pointers

- Conventional Commits + issue suffix: `type(scope): subject (#123)`, checked by `.githooks/commit-msg` on each commit and on the PR title (enable the hooks once with `git config core.hooksPath .githooks`)
- Guidance write-back: if you learn a gotcha, update the relevant `.agents/skills/` guide or package README ([AGENTS.md](AGENTS.md)) — and keep implementation details in the code and tests
- Tools via repo entrypoints only — `cargo xtask` for Rust gates and `bun run docs:bundle && bun run docs:smoke` for the documentation site. Bun is not a TypeScript lint, format, or typecheck toolchain here; never use raw `npx <tool>`.

## Security

Report vulnerabilities privately — not as public issues.
