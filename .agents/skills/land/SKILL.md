---
name: land
description: Use to choose checks, assess CI and release evidence, verify native behaviour, commit, push or report a change.
---

# Land

Choose independent evidence that could disprove the result. For example, compare indexed positions with a plain full sort. Enforce a durable property once at the cheapest reliable layer, using a type, constraint or shared contract check when possible. Leave judgment calls to review.

Follow the [repository checks](../../../AGENTS.md#checks) and read [gate definitions](../../../crates/xtask/src/gate.rs) for current profile membership. Select the local gate for iteration and the full PR profile before review. Fix the cause of a failure. Never weaken a check, budget or allowlist.

## What would prove the change?

- **Records and actions.** Test acceptance and refusal, direct database constraints, Undo, reopen and [restore](../../../contracts/backup/tests.md). Check generated contracts and all affected callers. For queries, prove bounded work and full coverage at realistic volume.
- **Member experience.** Check [boards](../design/mockups.md), shared states and [both phones](mobile.md). Separate compilation, behaviour and physical-device evidence.
- **Assistant.** Check the tool, actual handoff and final action. Separate [compatibility and quality](../assistant/model.md).
- **Skills.** Resolve documentation links and review [decision cases](../../../scripts/skill-evals/README.md). A link cannot prove behaviour.

## What did CI actually run?

Read the [workflow for this revision](../../../.github/workflows/gate.yml). Report evidence for the exact revision. Distinguish a failed assertion, a job that never ran and a device check still needed. Inspect skipped paths and artifacts. Keep PR cache writes limited to the main gate to avoid eviction (#637). Branch protection is an owner decision.

For release, verify the exact [nightly candidate](../../../.github/workflows/nightly.yml) before [tagging](../../../.github/workflows/release.yml). The owner classified iOS accessibility as non-blocking backlog on 2026-12-06. Report gaps. Distinguish building an archive from signing, installing and publishing it.

## Deliver and report

Keep one branch per issue. Open a PR only when requested. Keep the configured author, verify commits and use the [repository subject convention](../../../AGENTS.md#checks) for commits and PRs. Limit subjects to 100 characters. No trailers or model names. Before pushing, run formatting, relevant lint, structural rules and affected tests. Fetch and rebase on the remote branch, rerun affected checks if it changed and batch fixes. Never force-push or rewrite another person’s work. Run one Cargo job at a time in a constrained workspace. Keep sandboxes enabled.

Report the member impact, commands run and results. Quote the failing line where relevant. Identify unfinished checks, the command and platform they need and any evidence only CI or a device can supply. Distinguish implemented behaviour from targets.
