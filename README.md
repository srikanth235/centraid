# Centraid

Personal software. Your data. Your devices.

Centraid is solo-maintained; support is best-effort, with no SLA. Discuss [contributions](CONTRIBUTING.md) before sending large changes. Report security vulnerabilities privately. [MIT](LICENSE).

The [agent router](AGENTS.md) names the executable checks. Read these only when the named boundary is relevant:

| Trigger | Boundary or decision |
| --- | --- |
| C allocator ownership, timeout outputs, dangling handles | [C caller traps](crates/core-ffi/CONTRACT.md) |
| Comparing independent goldens or captured DST answers | [Fixture provenance](contracts/README.md) |
| Records/blob separation, young-object GC, catalog continuity | [Backup decisions](contracts/backup/spec.md) |
| GitHub required-check rename, cross-worktree gate roots, Cargo feature rebuilds | [Gate boundaries](crates/xtask/README.md) |
| A gateway behind Docker/NAT or surviving logout | [Gateway operation](deploy/gateway/README.md) |
| Native core appears stale, JNA loads on desktop but fails on Android, Xcode source missing | [Mobile toolchains](mobile/README.md) |
| Paid training, AWS quotas, secrets or independent gold | [Training boundary](experiments/adapter-train/README.md) and [AWS operations](experiments/adapter-train/RUNBOOK.md) |
| Redistributing Qwen tokenizer assets | [Tokenizer provenance](crates/datagen/README.md) |
| Replacing Instrument Sans Book or matching a native font name | [Font provenance](design/fonts/README.md) |
| Changing the static-site build entrypoint used by Cloudflare | [Public deployment](scripts/docs-site/README.md) |
| Scope reversals, sole phone writer, blind gateway privacy | [Product decisions](.claude/skills/product/SKILL.md) |
| Board taste, empty-state copy and native gesture defaults | [Design decisions](.claude/skills/design/SKILL.md) |
| SQLite REPLACE accounting, JSON map ordering, macOS executable assessment | [Implementation traps](.claude/skills/stack/SKILL.md) |
