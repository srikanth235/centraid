# PR #1215 review remediation index

Review source: supplied PR #1215 full-review document, SHA-256 `956be09094a05fdae451bce529d4b6e56e3974ebaeea726e112154068717f1f2`.

[`findings-index.json`](findings-index.json) contains the complete heading-level inventory: **398 appendix findings across 31 appendix sections** and **44 Part B findings**. Repeated Part B issues link to their canonical appendix references instead of being counted twice. Each row names one owner lane and its report.

## Lane reports

| Lane | Report | Scope |
|---|---|---|
| Tooling, docs and design | [tooling-docs.md](tooling-docs.md) | xtask gates, scripts, design boards, repository guidance and report indexing |
| Screens | [screens.md](screens.md) | Rust room builders and Screens behavior |
| Vault, domain and search | [vault-domain.md](vault-domain.md) | schema, commands, registered reads, indexes and search |
| Core, services and assistant runtime | [core-services.md](core-services.md) | Rust core, protobuf, device services and authorized local assistant pin/fixture work |
| Android | [android.md](android.md) | Android shell/JVM tests and Rust Health/Reminders |
| iOS | [ios.md](ios.md) | iOS shell, Calendar Rust/ICS, share extension and runner evidence |

H10 Screens act/Undo integration is now owned by Core. Tooling also owns the Screens snapshot renderer and coverage work in Appendices 05/19, the Vault test audits in Appendices 08/09 ([test report](vault-tests.md)), and the actual historical-baseline fixture. The Calendar/iOS lane also owns the remaining [shared-runtime repairs](runtime.md). Core owns Host/Assist Undo; Screens owns shared Rooms status and Undo-generation routing, coordinated with Core for startup draft discovery. The orchestrator owns report reconciliation and this index. The inventory records these ownership changes.

## Current checkpoint

The latest coordinated held-source Screens run passed **761 tests, 0 failed, 3 ignored** across 60 result summaries ([output](validation/screens-full-current-pass.txt), [summary](screens-full-current-pass.json)). It includes the repaired Reminders ordinary-word save path, People membership Undo, Notes/Docs byte fixtures, Locker starred Lock, recurring completion Undo, and Photos paging/receipt regressions. The earlier five-failure checkpoint is retained as historical evidence. This is a Rust Screens result, not a full PR or platform pass. The mobile-JVM gate is in progress; current hosted iOS validation remains pending.

This remediation checkpoint is based on `bf85015926bce8ef9c21c94bf004abdcf3c856aa`. The review remains in progress: many appendix rows still require implementation or individual verification. Targeted tests below are receipts for earlier mutable batches; later source changes require the final gate and platform runs. They are not a whole-PR pass.

- Assistant confirmation now uses one outer Vault commit. The current Core library run passes 187 tests, including successful create/edit settlement and rollback when a later step refuses. Real Assistant Task/Event day changes and confirmed Undo pass focused integration tests. Preview coverage across all reachable action families remains incomplete; these results do not establish every Assistant action.
- Calendar Year follows the owner's 2026-11-28 choice: compact month cards open Month; miniature days are decorative. Android month targets and large-text captures passed focused checks; current iOS hosted accessibility/layout validation remains pending.
- Actual historical-baseline refusal now passes against the recovered release-99cc SQL fixture, preserving database bytes and a snapshot sibling. The earlier test that created a supposed historical file with the current build remains superseded evidence, not compatibility proof.
- The full `pr` and `mobile-jvm` gates, clean-checkout Android verification, new iOS simulator/unsigned-device run, refreshed captures and owner handoff remain pending.
- The conflicting intermediate ICS origin/source seed is removed. The importer now uses the existing 30-day opaque action-key retry contract, with no new source, table or retention rule. Fresh schema checks after the correction passed; the later unnamed-note seed and title-index corrections passed their targeted checks; the subsequent rule-pattern constraint repair also passed ladder, commitments, schema rules and digest checks ([receipt](validation/schema-rule-focused-current.txt)). The later shared Calendar/ICS Screen test passed with the corrected arrival contract, including one Undo ([receipt](validation/calendar-ics-screen-current.txt)); the earlier two-test ICS receipt predates this correction.
- M1, M3 and M4 remain unapproved. No physical-device result or release is claimed.

The initial H10 batch passed 349 Screens library tests and the People import flow, with one stale search-selector test failing in `rooms`. After that test adopted the emitted selector, the targeted rerun passed all 21 room tests and the People import flow. These are [separate](validation/screens-h10-first.txt) [receipts](validation/screens-h10-rooms-retest.txt), not a fabricated all-green first run. The [Vault/Domain checkpoint](validation/vault-domain-checkpoint.txt) also covers guarded notebook import Undo and unique same-start Calendar exception paging. Later source changes still require final verification.

The frozen integration checkpoint passed `cargo fmt --all -- --check` and `cargo check --workspace --all-targets --keep-going`. Its source-only patch SHA-256 is `e42bc452bd87352ef04195ac94eec8ad3699c8312a925f6c22ca4c0838576fac`, based on `bf85015926bce8ef9c21c94bf004abdcf3c856aa`; report-only edits are excluded. See the [receipt](validation/frozen-source-checkpoint.json) and [compiler output](validation/workspace-frozen-pass.txt). Later feature edits require their own checks; this is not the final full gate.

## Retained intermediate receipts

| Command | Result for that batch | Durable output |
|---|---|---|
| `cargo test -p centraid-core --lib` | 180 passed; predates later Assist safety and Undo edits | [Core library](validation/core-lib-early.txt) |
| `cargo test -p centraid-core --test notify --test follow` | Notify 16 and Follow 7 passed; predates later source changes | [Notify/Follow](validation/core-notify-follow-early.txt) |
| `cargo test -p centraid-screens --test room_front_shelf_notify` | 1 passed; exercises the production shelf preparation helper | [Shelf Notify](validation/shelf-notify-early.txt) |
| `cargo test -p xtask` | 286 unit and 2 repository-root tests passed; newer tooling changes require rerun | [xtask](validation/xtask-early.txt) |
| `sh .githooks/pre-commit --all` | Exit 0 on the tracked-file inventory at 2026-11-28 12:36 IST; new untracked files are not included until staged | No output on success |
| `buf lint` (CI-pinned 1.61.0, writable XDG cache) | Exit 0 after the `RoomLifecycle.Phase` enum naming correction; wire numbers remain unchanged | No output on success |
| `cargo test -p centraid-vault --test format_identity --test history --test person_portable --test txn_import` | 7 + 35 + 9 + 1 passed in this checkpoint; later import/Undo changes still require rerun | [Vault checkpoint](validation/vault-h10-focused.txt) |
| Focused Android `testDebugUnitTest` batch | 22 tests across 8 suites, zero failures/errors/skips; XML totals independently checked. This is Robolectric/JVM evidence, not a phone run | [JUnit files](validation/android-focused/) |

## Later targeted receipts

These commands passed on later mutable batches. They do not establish a final whole-worktree or native-platform pass.

| Command | Result | Output |
|---|---|---|
| `cargo test -p centraid-domain --test read_registry -- --nocapture` | 33 passed, including People child paging and all query plans | [Domain](validation/domain-read-registry-current.txt) |
| `cargo test -p centraid-vault --test history` | 35 passed | [History](validation/vault-history-current.txt) |
| `cargo test -p centraid-vault --test txn_import` | 3 passed, including profile/checkpoint Undo and stale-metadata refusal | [Statement import](validation/vault-txn-import-current.txt) |
| `cargo test -p centraid-vault --test person_save` | 3 passed, including swaps, staged removal and guarded Undo | [People save](validation/vault-person-save-current.txt) |
| `cargo test -p centraid-vault --test docs_photos_follow` | 11 passed | [Files/Photos follow](validation/vault-docs-photos-follow-current.txt) |
| `cargo test -p centraid-screens --test room_calendar_regressions` | 5 passed | [Calendar](validation/calendar-regressions-current.txt) |
| `cargo test -p centraid-vault --test event_import_ics` | 2 passed; Screen wiring is still in progress | [ICS import](validation/vault-ics-import-current.txt) |
| `cargo test -p xtask -- --nocapture` | 298 unit and 2 repository-root tests passed | [Tooling](validation/xtask-current.txt) |
| `cargo check --workspace --all-targets` | Failed on an ICS test using nonexistent `RoomStatusLine.undo`; routed to the test owner. A current passing rerun is still required | [Initial check](validation/workspace-all-targets-first.txt) |
| Focused Android Share/Grid/Year tests | 13 passed: ShareInboxWriter 9, PhotoGridLazy 1, CalendarYearMonthTarget 3; XML totals independently checked | [JUnit files](validation/android-share-grid-year/) |
| `cargo xtask rules` (later mutable source) | Failed on SQL in three Screens tests, two copy dot joins and stale local assistant compatibility metadata; routed to owners without weakening checks | [Rules output](validation/rules-current-fail.txt) |
| Calendar regression suite after canonical occurrence-key correction | 14 passed, including third-week split and one Undo; current native iOS validation remains pending | [Calendar](validation/calendar-fourteen-current.txt) |
| Focused Android hash-only Stage/Library tests | 11 passed: StageRead 5 and LibraryRoll 6; XML totals independently checked. No OS/device proof | [JUnit and hashes](validation/android-hash-only/) |
| Rule-pattern schema repair: digest, `ladder_ddl`, `commitments`, `schema_rules` | PASS: 1 + 3 + 13 + 50; current digest `793ddf44dbbd68cfe02d95ea1e86fb959dd79d683806f16dc49f3a6bb7ed9355`. M1 remains unapproved | [Focused output](validation/schema-rule-focused-current.txt), [digest](validation/schema-rule-digest-current.txt) |
| Fresh complete Vault rerun after content-store fixture and rule-pattern repairs | PASS: 1,160 passed, zero failures, two ignored. Sources were held coherent for this checkpoint; later edits require verification. M1 remains unapproved | [Output](validation/vault-full-current-pass.txt), [summary](vault-full-current-pass.json) |
| `cargo test -p centraid-vault --no-fail-fast` | 1,132 passed, 6 failed, 2 ignored in this mutable checkpoint; five failing targets routed for meaningful fixture/contract fixes. Later focused reruns remain required | [Output](validation/vault-full-review-checkpoint.txt), [summary](validation/vault-full-review-checkpoint.json) |
| `cargo xtask rules` after the shared runtime repairs | Failed on the new Room quantity rule, one shared-catalogue copy word, and the known local compatibility pin; exact failures sent to owners. Earlier SQL and dot-join findings are clean | [Rules output](validation/rules-bridge-fail.txt) |
| `cargo check --workspace --all-targets --keep-going` after the notification bridge/route correction | PASS for this mutable checkpoint; later production edits require final gate verification | [Compiler output](validation/workspace-bridge-route-pass.txt) |
| `cargo test -p centraid-domain --test read_registry_populated_pages` | PASS 1/1: 27,600-row corpus, 14 production reads across 12 modules, counted page bounds, cursor progress and complete/unique IDs. Representative coverage; F4 remains partial | [Output](validation/domain-populated-pages-current.txt) |
| Follow-up Screens targets after the 22-failure checkpoint | Money 20/20; Rooms 22/22; Free up space 2/2; People import 2/2; Health/Locker/Chat 24/24. This is focused evidence, not a new complete Screens pass | [Money](validation/screens-money-current.txt), [Rooms and effects](validation/screens-luna-owned-regressions-current.txt), [Import and deletion receipts](validation/screens-luna-import-free-space-current.txt), [Health/Locker/Chat](validation/screens-health-locker-chat-current.txt) |
| `cargo check --workspace --all-targets --keep-going` after atomic confirmation and startup draft repairs | PASS for the mutable source checked in this batch; further edits require their own checks | [Compiler output](validation/workspace-latest-pass.txt) |
| `cargo test -p centraid-screens --no-fail-fast` after shared Undo-generation repairs | 726 passed, 22 failed, 3 opt-in capture tests ignored; 15 failing targets assigned for behavior, fixture and reviewed snapshot repairs. This is not a passing Screens suite | [Output](validation/screens-full-review-checkpoint.txt), [summary](screens-full-review-checkpoint.json) |
| Fresh full Android `testDebugUnitTest -Droborazzi.test.verify=true` after current generated words/proto updates | PASS: 76 suites, 285 tests, zero failures/errors; 3 explicit opt-in review-capture skips. Root independently parsed the XML and checked BUILD SUCCESSFUL. This is Kotlin/Robolectric, not JNI packaging or a device run | [Output](validation/android-full-current.txt), [JUnit](validation/android-full-junit-current/) |
| Full Android verification after HashOnly, grant-ack and open-screen routing changes | 76 suites, 282 tests, zero failures/errors and 3 explicit opt-in review-capture skips; XML and Gradle BUILD SUCCESSFUL independently checked | [Output](validation/android-final-remediation-verify.txt), [JUnit](validation/android-final-remediation-junit/) |
| Full Android `testDebugUnitTest -Droborazzi.test.verify=true` | 75 suites, 275 tests, zero failures/errors, 3 explicit opt-in review-capture skips; XML totals independently checked | [Output](validation/android-full-verify-final.txt), [JUnit files](validation/android-full-verify-final-junit/) |

## Historical report corrections (Appendix 16-reports)

| Finding | Current disposition |
|---|---|
| 1 Android missing reference described as pre-existing | Corrected to introduced by this PR. A retained local Android batch passes 282 tests; later copy/notification changes have focused receipts and still require a new complete native and clean-checkout hosted run. |
| 2 PR-created gate failures labelled excluded | Corrected historical descriptions; local pin/export-fixture and protocol/gate repairs are in scope. Actual new gate result remains pending. |
| 3 People/Money availability overclaims | Older packets now explicitly identify the known findings and historical evidence limits. New behavior/captures and final owner handoff remain pending. |
| 4 Elapsed-time assertion | The old validation statement is corrected. The test now consumes the already-enqueued effect with `next_event(Duration::ZERO)` and asserts its type; it contains no `Instant` or deadline. Fresh final Screens verification remains pending. |
| 5 Schema table does not render | Corrected the five-column delimiter and duplicate L6 test citation. |
| 6 Local artifact/log overclaim | README identifies the old artifact as a local debug APK, not shipped or independently verified. New receipts are retained here; new native artifacts remain pending. |
| 7 Stale counts labelled latest | Old Android and Locker receipts are marked historical; missing exact source pins are stated plainly. Test counts are not rewritten to impersonate a newer run. |
| 8 Baseline-only diff | The historical packet labels its diff as baseline SQL. The separate [index baseline diff against main](index-baseline-vs-main.diff) covers `contracts/migrations/index/001_index.sql` for A15/A16. Reproduce with `git diff --unified=0 fc30ac0f6c36e3ed35d9bee8d538d28717513a4b -- contracts/migrations/index/001_index.sql`. |

## Status meanings

The index distinguishes `fixed_tested`, `fixed_docs`, `source_verified`, `owner_approved`, `refuted`, `implemented_unverified`, `pending_verification`, `pending_core_pin` and `pending_vault_schema_freeze`. A unit test result does not imply a device interaction passed. `owner_approved` records a policy decision and never marks an M1, M3 or M4 milestone approved. Historical receipts remain historical; the lane reports identify newer tests and superseded evidence.

## Scope limits

Assistant datasets, world fixtures, evaluation pins and model runs are excluded except for explicitly authorized local pin/fixture repairs. No release publication, commit, push, milestone checkbox or owner review approval is implied by these reports.

## UI reference check

The comparison base is `origin/main` at `fc30ac0f6c36e3ed35d9bee8d538d28717513a4b`. Existing `DesignRules.dc.html`, `Calendar.dc.html`, `CalendarMonth.dc.html`, `AndroidHome.dc.html`, `AndroidPeople.dc.html` and `AndroidMoney.dc.html` supply the established visual hierarchy. Main’s older Android dock is opaque; the owner-requested iOS-like glass band intentionally follows the current `PartBand.dc.html` instead. The newly authored `CalendarYear.dc.html` records the owner’s compact month-card interaction. Large-text one-column reflow is deliberate. Source comparison and Robolectric captures do not establish pixel parity or a physical-device glass rendering.
