---
name: land
description: >-
  Use to verify a change, select gate profiles, diagnose CI, gather device evidence or prepare a release, commit, push or completion report.
---

# Land

Start with [verification by layer](verification.md). Prove each changed path where it runs. A skipped check, an emulator result and physical-device evidence have distinct meanings. Keep them separate.

| Task | Read |
| --- | --- |
| Choose a profile, interpret findings or rerun a step | [Gate](gate.md) |
| Write a test, fixture, fault case or count bound | [Tests](tests.md) |
| Investigate a failed or cancelled run | [CI](ci.md) |
| Verify a binding or native feature | [Mobile](mobile.md), [commands](mobile-commands.md), [pitfalls](mobile-pitfalls.md) |
| Prepare a commit, rebase or push | [Git](git.md) |
| Check candidate promotion or release evidence | [Release](release.md) |
| Report what changed, what ran and what remains | [Report](report.md) |

Fix the code when a check exposes a defect. Preserve every lint, test, allowlist and budget. Assert bounded work in counts and sizes. Keep durations as observations. Verify on the final revision, especially after integration. Batch ready changes into one push when shipping is in scope.
