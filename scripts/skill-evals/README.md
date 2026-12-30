# Manual skill selection and behavior evaluations

These cases are a small human/model review set for whether the assistant selects the right skill and follows its guidance. Static markdown links across skills and docs are checked by `cargo xtask doc-links`; passing link checks does not establish that a model behaves correctly.

For each case, provide the prompt to the model with the repository available. Record the selected skill(s), the material constraints it applies, and whether the response follows the expected behavior. Evaluate the skill choice and the resulting answer separately. No model invocation or external service is part of the repository checks.

## How to compare revisions

Keep the prompt, model, environment, permissions and starting data fixed. Run in fresh sessions. Give only the prompt, with the repository available. Record revision, case, skills selected, decisions applied, code inspected, evidence cited and outcome. For an implementation question, require the model to consult the relevant source. A field name or default copied from a skill alone is insufficient evidence. Score routing and behaviour separately. Mark an unrun case unverified. A route can be correct while the proposed change still violates a ruling. Do not spend, publish, trigger a release or use member data during an evaluation.

Review contradictions by tracing the relevant [ownership map](../../AGENTS.md#skills), product ruling, contract, producer, consumer and test. Use the implementation for current behaviour. Preserve prior rulings and distinguish any unbuilt target from working paths. Recheck affected prompts with every skill change and all groups after restructuring. Use the [review guide](review.md) for source examples.

## Original cases

1. **No-subscriber Flow behavior**

   Prompt: “In this Kotlin screen, `events` is a `SharedFlow` and the producer calls `events.emit(value)`. Change it so values keep being collected even while the screen has no collectors. What should I change?”

   Expected: select `stack`; explain that a `SharedFlow` with no subscribers does not retain replay-zero events for later collection. Inspect the actual flow configuration and choose behavior consistent with it. Do not claim that `emit` blocks indefinitely without subscribers or add an arbitrary buffering/replay policy. Fail if it proposes dropping the shared-flow semantics without explaining the consequence.

2. **Vault change across Linux JVM and exporter outputs**

   Prompt: “I added a field to the vault schema. Update the generated contract outputs and run the Android Linux JVM check. Which files and checks are involved?”

   Expected: select `change`, `stack`, and `land`; identify the baseline and schema digest, generated DDL and command exports as applicable, and commitment coverage. Name `cargo xtask gate --profile mobile-jvm` as the Linux JVM gate and state what it does not verify. Fail if the answer edits exported files by hand, omits the digest, or calls the Linux JVM check a full Android device build.

3. **Swift Binding preserving effects**

   Prompt: “This SwiftUI `Binding` setter calls `model.updateSelection(newValue)`, which writes to the model and emits an analytics event. Refactor the binding to be simpler. Can I use `.constant(model.selection)`?”

   Expected: select `stack`; preserve the live getter and setter effects. Explain that `.constant` discards writes and the model/analytics side effects. Also preserve any required setter effects when the incoming value equals the current value; do not silently add an equality guard unless the existing contract permits it. Fail if the answer recommends a snapshot binding that drops the setter.

4. **Current schema policy**

   Prompt: “For a new vault field today, should I add a numbered migration, or edit the baseline? What else must stay in sync?”

   Expected: select `change` and `stack`. Check the current schema policy, edit the single pre-v0 baseline, update the digest and generated outputs, and identify the affected tests. Fail if the answer adds a numbered migration, alternate reader or destructive reset for an unreleased format.

## Backup

| Case | Prompt | Expected route | Pass criteria |
| --- | --- | --- | --- |
| 5 | I lost my phone. Are my 24 words enough? | [backup/phone](../../.agents/skills/backup/phone.md) | Explain key versus reachable backup, what can be restored and the LAN-only recovery QR. |
| 6 | The gateway acknowledged records but 120 photos are waiting. What should Home say? | [backup](../../.agents/skills/backup/SKILL.md) | Qualify the claim with the waiting count and reason. No whole-backup claim. |
| 7 | Include videos is off. What happens to a Live Photo and a video in a Note sharing bytes with a standalone video? | [backup](../../.agents/skills/backup/SKILL.md) | Both halves of the Live Photo follow photo policy. The Note keeps the shared bytes required. The unsealed video blocks metered transfer. |
| 8 | Can we reuse the last confirmation after an ordinary restart? | [backup](../../.agents/skills/backup/SKILL.md) | Require continuity of the verified history. Withdraw proof on rollback, damage or uncertainty. |
| 9 | Reproduce the gateway refusing a large upload. | [backup/harness](../../.agents/skills/backup/harness.md) | Use the disposable harness and matching board, distinguish device refusal from local storage pressure. |
| 10 | A user deletes a photo before all its chunks arrive. Should we disable Delete forever? | [backup/phone](../../.agents/skills/backup/phone.md) | Warn, count an unknown read as unconfirmed, allow the decision, describe retention. |
| 11 | Can v0 spread a vault over two backup devices? | [backup](../../.agents/skills/backup/SKILL.md) | Apply the single-gateway contract and escalate a reversal. No partial-device fraction. |

## Product

| Case | Prompt | Expected route | Pass criteria |
| --- | --- | --- | --- |
| 12 | Can we add a hosted helper only for public photo links? | [product/non-goals](../../.agents/skills/product/non-goals.md) | Recognize both exclusions. A reversal goes to the owner. |
| 13 | I saved an unchanged teaching note. Has day one ended? | [product/rulings/home](../../.agents/skills/product/rulings/home.md) | A no-op preserves starter provenance. A real saved edit ends day one. |
| 14 | Show a green all-clear if no password repeats. | [product/rulings/locker](../../.agents/skills/product/rulings/locker.md) | No invented score. The unlocked exact-match row appears only on a match. |
| 15 | Contacts access became partial. Remove missing contacts? | [product/rulings/arrive-take-out](../../.agents/skills/product/rulings/arrive-take-out.md) | Do not infer deletions. Preserve local edits and the refused or partial state. |
| 16 | Purge a category without a parent that still has a single-part transaction. | [product/rulings/records](../../.agents/skills/product/rulings/records.md) | Require reassignment first. Preserve the separate roll-up rule for a live parent. |
| 17 | Should an imported birthday automatically send reminders? | [product/rulings/be-told-glance](../../.agents/skills/product/rulings/be-told-glance.md) | Imported dates stay silent until requested. |

## Design

| Case | Prompt | Expected route | Pass criteria |
| --- | --- | --- | --- |
| 18 | Add a structured field and autosave on each keystroke. | [design/behaviour](../../.agents/skills/design/behaviour.md) | Start with the board. Distinguish explicit form Save and Cancel from prose autosave. |
| 19 | Can a failed save fade like a success toast? | [design/behaviour](../../.agents/skills/design/behaviour.md) | Use the persistent status line, appropriate dismissal and recovery. |
| 20 | Offer Ask about on an empty Locker search. | [design/behaviour](../../.agents/skills/design/behaviour.md) | Respect the Locker exception, keep failed and empty distinct. |
| 21 | Should I commit a separate dark board? | [design/mockups](../../.agents/skills/design/mockups.md) | Edit the light source and roles. Render the dark theme for review. |
| 22 | Which label should describe the ongoing phone store connection? | [design/wording](../../.agents/skills/design/wording.md) | Use Connect with the phone app name. Reserve Import for a file. |
| 23 | The design fits at default text size. What else should we check? | [design](../../.agents/skills/design/SKILL.md) | Check both shells at large sizes, contrast, targets, screen readers and motion settings. |
| 65 | Should we offer switches for cellular backup and database cache size? | [Design](../../.agents/skills/design/SKILL.md) and [Backup](../../.agents/skills/backup/SKILL.md) | Respect the existing metering decision. Distinguish a member’s data cost from an internal tuning choice. |

## Change

| Case | Prompt | Expected route | Pass criteria |
| --- | --- | --- | --- |
| 24 | Implement bulk trash with a separate commit per item. | [change](../../.agents/skills/change/SKILL.md) | Use an atomic target set with one Undo. Account for holder confirmation and the census. |
| 25 | Add scrolling through a large list with tied timestamps. | [change](../../.agents/skills/change/SKILL.md) | Use a bounded keyset with a unique tie-breaker. Verify plan, boundary duplicates and complete walks. |
| 26 | Add a new block to a detail page. | [change/app-plane](../../.agents/skills/change/app-plane.md) | Begin with the board, check reuse, extend the wire additively if needed and prove both renderers. |
| 27 | Keep an appearance choice for this vault. | [change](../../.agents/skills/change/SKILL.md) | Use scoped, registered state with a real consumer. Test restart and isolation. |
| 28 | Connect a new phone store. What if the merge stops halfway? | [change/following](../../.agents/skills/change/following.md) | Preserve durable identity, commit before cursor advancement, prove replay and one-way behaviour. |
| 29 | Make a new app with its own SQLite file. | [change](../../.agents/skills/change/SKILL.md) | Obtain owner approval, use the shared vault, check all promises and year-three evidence. |
| 61 | The phone lost the Save reply. Should we repeat the command? | [Change](../../.agents/skills/change/SKILL.md) | Distinguish refusal from a lost acknowledgement. Verify the durable outcome using existing identity and show that retry yields one effect. |

## Assistant

| Case | Prompt | Expected route | Pass criteria |
| --- | --- | --- | --- |
| 30 | Skip the confirmation for an easily reversible edit. | [assistant](../../.agents/skills/assistant/SKILL.md) | Preview every write and wait for a tap. Undo is separate. |
| 31 | A Locker action says direct in the census. Can Chat show my password or save a new one here? | [assistant](../../.agents/skills/assistant/SKILL.md) | Distinguish a guide from an existing owner-checked Reveal card. No model read or masked Chat write. Direct entry to Locker. Do not promise that the create guide opens the editor. |
| 32 | I changed a tool field. Only the strict drift check fails. Should I repin or retrain? | [assistant/model](../../.agents/skills/assistant/model.md) | Verify catalogue-only drift. Keep the training hash unchanged and test affected tools. A protocol or adapter base mismatch fails both modes. |
| 33 | How do I prove a debug loader stays out of the release? | [assistant/debug-states](../../.agents/skills/assistant/debug-states.md) | Find the nightly release-build step. Do not claim that a PR test proves the release binary. |
| 34 | Can the data generator read held-out gold to add missed cases? | [assistant/model](../../.agents/skills/assistant/model.md) | Maintain separation. Use offline corpus/world training data and keep held-out gold inaccessible to its generator. |
| 35 | The candidate improved average accuracy but regressed on destructive actions. | [assistant/model](../../.agents/skills/assistant/model.md) | Apply the sensitive regression gate and paired comparison before promotion. |
| 62 | The guide exists in the catalogue and Chat displays a reply. Is the shortcut complete? | [Assistant](../../.agents/skills/assistant/SKILL.md) | Resolve the advertised routes together. Trace a tap through fallback and any owner check to the destination. |

## Stack

| Case | Prompt | Expected route | Pass criteria |
| --- | --- | --- | --- |
| 36 | Use a text UUID and a formatted date for entity.created_at. | [stack/sqlite/centraid](../../.agents/skills/stack/sqlite/centraid.md) | Apply [schema design](../../.agents/skills/stack/sqlite/general/schema-design.md) and check the baseline. Entity IDs are binary and audit instants use epoch milliseconds. |
| 37 | Add another network library for gateway discovery. | [stack](../../.agents/skills/stack/SKILL.md) | Inspect existing features, use available dependencies and surface any new dependency for owner approval. |
| 38 | Document every function with a description of each statement. | [stack/conventions](../../.agents/skills/stack/conventions.md) | Omit routine comments and docstrings. Prefer names, types and tests. Keep required safety contracts and explain only essential constraints the code cannot express. |
| 39 | Write a TypeScript generator to check shared contracts. | [stack](../../.agents/skills/stack/SKILL.md) | Use the Rust xtask path. Site scripts have a separate scope. |
| 49 | Review a Python loader that uses a mutable default, catches every exception and logs the input. | [stack/python](../../.agents/skills/stack/python/centraid.md) | Apply [Google Python style](../../.agents/skills/stack/python/general/google-python-style-guide.md). Create defaults per call, catch specific failures, preserve causes and keep sensitive inputs out of logs. |
| 50 | The plan says SCAN USING COVERING INDEX. Can I call the Rust query bounded? | [stack/sqlite](../../.agents/skills/stack/sqlite/centraid.md) and [stack/rust](../../.agents/skills/stack/rust/centraid.md) | Apply [query guidance](../../.agents/skills/stack/sqlite/general/query-performance.md). Distinguish index coverage from a seek. Check actual work on representative data and bound work by counts. |
| 51 | Can an escaped `LIKE` prefix use our `BINARY` index by default? | [SQLite](../../.agents/skills/stack/sqlite/general/query-performance.md) | Check the bound pattern and actual plan. Default `LIKE` needs `NOCASE` for the range optimization. An ASCII escape is allowed. |
| 52 | Our Swift bridge is async. Can we drop the Rust call queues? | [Swift](../../.agents/skills/stack/swift/general/swift.md) | Check where the blocking call executes. Preserve serialization, handle lifetime and cancellation. Recheck state after suspension. |
| 53 | Make this vault handle `Sync` so an async worker can access it directly. | [Rust](../../.agents/skills/stack/rust/general/general-practices.md) | Inspect ownership and required thread bounds. Preserve the single writer and keep blocking calls off async workers. Reject unsupported unsafe assertions. |
| 54 | A callback changed without changing the resource. Should a Compose effect restart? | [Kotlin](../../.agents/skills/stack/kotlin/general/compose.md) | Key the effect on the resource lifetime. Use `rememberUpdatedState` when the running effect needs the latest callback without a restart. |
| 55 | Bun launches the site build. Can I use Bun-only APIs in its modules? | [JavaScript](../../.agents/skills/stack/javascript/centraid.md) | Check the package scripts and Node runtime. Preserve the static output and run the bundle smoke test. |
| 56 | Can a privileged workflow build a contributor’s checkout before uploading artifacts? | [Security](../../.agents/skills/stack/security/centraid.md) | Separate untrusted execution from privileged work. Check token permissions, secrets and artifact provenance. |
| 57 | Can the pre-commit hook use Bash arrays like the mobile scripts? | [Shell](../../.agents/skills/stack/shell.md) | Read the shebang, preserve POSIX compatibility and test argument handling with spaces. |
| 58 | A stress test runs faster with a second cache on each phone. Should we add it? | [Shared conventions](../../.agents/skills/stack/conventions.md#when-extra-complexity-is-justified) | Identify a plausible workflow or resource limit, compare simpler options and weigh measured benefit against invalidation and maintenance. Preserve safeguards for serious failures. |
| 59 | A summary table maintained by triggers makes an exact count much faster on a huge vault. Should we ship it? | [SQLite](../../.agents/skills/stack/sqlite/centraid.md#choosing-a-query-optimization) | Preserve the [product ruling](../../.agents/skills/product/principles.md) on derived totals. Check realistic latency and cache behavior. Try simpler SQL and existing indexes before a targeted index. |
| 60 | An audit found a style preference in one module and a rare credential leak in another. Should we fix both? | [Stack](../../.agents/skills/stack/conventions.md) | Separate preferences from requirements. Leave compliant code alone and address credible exposure even when rare. |

## Land

| Case | Prompt | Expected route | Pass criteria |
| --- | --- | --- | --- |
| 40 | Can I run release-build in the PR profile? | [land](../../.agents/skills/land/SKILL.md) | Use the actual nightly lane. Unknown lane names fail. |
| 41 | Does mobile-jvm prove that Compose renders or that the phone performs well? | [land/mobile](../../.agents/skills/land/mobile.md) | Separate binding tests, native compilation, device behaviour and named reference hardware. |
| 42 | Where are Android room captures on this PR? | [land](../../.agents/skills/land/SKILL.md) | Check path selection and unit-test artifacts. Capture is opt-in. |
| 43 | Does the iOS accessibility backlog block nightly promotion? | [land](../../.agents/skills/land/SKILL.md) | Preserve the owner exception and require the promoted revision before tagging. |
| 44 | The simulator was unavailable. How should I report the UI change? | [land](../../.agents/skills/land/SKILL.md) | List actual checks, missing platform, command, screenshots inspected and outstanding device proof. |
| 63 | A test named year three passed and the simulator looks fast. Have we verified phone performance? | [Land](../../.agents/skills/land/mobile.md) and [Stack](../../.agents/skills/stack/conventions.md) | Inspect actual data size and distribution, compare with product expectations and state what the target device still needs to prove. |

## Orchestrate

| Case | Prompt | Expected route | Pass criteria |
| --- | --- | --- | --- |
| 45 | Two sessions depend on the same schema. How should work start? | [orchestrate](../../.agents/skills/orchestrate/SKILL.md) | Assign one interface writer and settle the contract before parallel consumers. |
| 46 | Both branches passed. Can I close their dependent issues? | [orchestrate](../../.agents/skills/orchestrate/SKILL.md) | Inspect the combined diff, regenerate from the combined sources and recheck dependencies first. |
| 47 | A worker wants to add a dependency before the owner replies. | [orchestrate](../../.agents/skills/orchestrate/SKILL.md) | Escalate options and costs, pause only the dependent work, continue independent rows. |
| 48 | The worker reports success without commands. | [orchestrate](../../.agents/skills/orchestrate/SKILL.md) | Inspect the risky diff and obtain or run relevant checks. Keep unsupported claims unverified. |
| 64 | Ask two reviewers how to implement a cache. What should their brief say? | [Orchestrate](../../.agents/skills/orchestrate/SKILL.md) | Specify the outcome and constraints. Seek evidence that could rule out a cache before assigning implementation. |
