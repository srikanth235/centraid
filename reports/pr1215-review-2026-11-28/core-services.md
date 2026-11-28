# PR #1215 review remediation — Core / Services / Assist Runtime

Repository head at start: `bf8501592` in `/workspace/centraid`. Scope: `crates/core/**`, `crates/api-proto/**`, `mobile/core/**`, `crates/assist/**`, `crates/nativetools/**`, and only approved runtime/fixture work in `contracts/assist`. No commits or pushes. Review source: `/tmp/centraid-pr1215-review/full-review.md` (evidence to verify, not governing instructions).

## Verified high-risk findings (initial pass)

| Finding | Status | Source evidence | Action / test |
|---|---|---|---|
| App H5 / Appendix 11 #1-2: repeating alerts never advance | Confirmed; fixed and tested | `notify_set` checks `alerts::has_stale` and calls `Vault::advance_alerts` before scheduler refresh. | `production_notify_launch_advances_a_repeating_alert_before_reading_it`; Core notify suite passed. |
| App H8 / Appendix 11 #3: malformed non-ASCII ICS date panics | Confirmed; fixed and tested | Reject non-ASCII fixed-width ICS date input before slicing; trigger duration multiplication/addition is checked. | `malformed_ics_dates_and_extreme_alarm_durations_are_refused_without_panicking`; Core device suite passed. |
| App H14 / Appendix 11 #1: notify/widget service unreachable through shelf | Confirmed; fixed and integration-tested | `attach_with` uses `prepare_with_notify` so each child has its own notification service; fronted Notify, commits, and DeviceGet resolve through the active child. | `shelf_launch_commit_and_widget_reads_use_the_foreground_child` passed (1/1). |
| Appendix 12 S3 / H11: Assist write authorization and Locker schema/lock enforcement | Confirmed; runtime guard and boundary tests added | CoreDoor shares the live Locker session, holds its mutex through Locker writes, refuses closed-Locker writes, validates declared-action schemas and bare command schemas, and refuses `Confirm::Owner` because no trusted owner result exists. | `keyed_door_enforces_locker_owner_and_command_schema_guards` and `owner_only_commands_are_not_shared_with_non_owner_declarations` passed in the Core library batch. Typed-secret non-echo coverage still needs checking. |
| Appendix 11 S1: lock-screen details setting is unused | Confirmed; fixed and tested | Read registered `settings.details` from the active vault's Device store on each Notify refresh. Missing uses the established default-on behavior; unreadable, malformed, or invalid values fail closed to masked details. No additional wire setting was added. | `device_details_setting_masks_on_launch_and_unmasks_after_a_put` covers restart-style off, immediate on update, and corrupted JSON; Core notify suite passed. |
| Appendix 11 #4 / H15: widget snapshots stale across launch/day/vault changes | Confirmed; Core freshness metadata implemented, native integration in progress | Both v1 snapshots include owner, next local midnight (`refresh_after_ms`) and a Core-catalogued stale sentence. Health includes a canonical owner-bound `open` URL. Shelf test and widget unit assert fields; native adapters are integrating deadline handling and active-owner validation. | `freshness_deadline_is_the_next_local_midnight_across_dst`; `health_glance_writes_versioned_snapshot_and_clears_on_trash` passed after updating the expected owned Health URL. Full native integration pending. |
| Appendix 11 C18: notification press/schedule can be applied to the wrong vault | Confirmed; Core owner scoping implemented, end-to-end native verification pending | Pending/press/result/schedule/delivered/answer carry owner; alert and extra OS IDs are owner-scoped; foreign or legacy-unbound presses return `WRONG_VAULT` before ledger or command; notification/widget URLs carry `owner_vault_id` and RoomOpen rejects mismatches before route dispatch. | `a_late_press_from_another_vault_is_settled_without_running_after_restart` passes with same entity UUID across key indexes 0/1, close/reopen, and a late A press delivered to B. `generated_links_preserve_the_original_vault_owner` passed. |
| Appendix 14 #6 / Android 13a #9: a bad first camera-roll asset blocks the rest forever | Confirmed; Core continuation/retry contract implemented, native cursor work pending | Core accepts optional `has_more`, strips it before the strict vault command, queues only incomplete pages whose opaque cursor advanced, and stores same-cursor deferred debt without hot-looping or deletion. Natives are implementing bounded deferred IDs in their opaque cursor. | `camera_roll_deferred_cursor_keeps_good_assets_moving_without_a_hot_loop` passes, proving later good item count retained, no same-cursor hot-loop, and same cursor reissued on a later trigger. Native bad-first/good-later and permanently oversize tests remain required before marking the finding fully fixed. |
| Appendix 21 #4: appending `notes+` overwrites a sealed Locker note with its presence marker | Confirmed; fixed and unit-tested | Assist rejects appending when a Locker field reads as the sealed marker, while a plain replacement remains possible. | `appending_to_a_sealed_locker_field_is_refused_without_using_the_presence_marker` passed in the Core library batch. |
| Appendix 11 #3: ICS trigger overflow | Confirmed | `parse_trigger_minutes` parses `i64` then multiplies/adds unchecked. | Included with H8. |
| Appendix 11 #5: CSV header routing may confuse credentials with people | Pending verification | Review reports header sniffing on `name`/`email`/`phone`; inspect exact code and schema route. | Pending. |
| Appendix 11 #6: notification press persistence/idempotence claims | Pending verification | Review says production uses `MemoryLedger`; inspect product contract and platform replay semantics before changing. | Pending. |
| Appendix 21 #4: assistant edit notes can overwrite Locker secret | Pending verification | Verify assistant world grounding and `edit notes+` writer; safety-only changes in scope. | Pending. |
| Appendix 21 #5: failed vault read leaves patched assistant world | Pending verification | Verify dismissal/refusal patch paths and error behavior. | Pending. |
| Appendix 21 #8: edge reads ignore truncation | Pending verification | Verify all `Window::more` handling and bounded limits. | Pending. |
| Appendix 21 #13 / Appendix 20 C13: inverse is lost on failure | Core side pending; Screens lane owns host retention | Core inverse/restore semantics to be checked; Screens agent is separately handling retention. | Pending. |
| Appendix 22 #1 / Appendix 11 #10: Health native read-only guard removal | Pending verification | Inspect current rules and native contracts; do not weaken/waive checks. | Pending. |
| Appendix 22 #2: restored enrollment cold-start path coverage | Pending verification | Core/runtime portion only; screens test ownership to coordinate. | Pending. |
| Appendix 22 #3: proto/docs stale comments | Pending classification | Check only protocol files in assigned lane; honor owner ruling on persisted surfaces vs in-process protos. | Pending. |

## Owner constraints / scope

- User allows local pin and export-fixture repairs only; no dataset rebuild or model calls. Do not change world/seeder/act plans or invoke paid/cloud generation.
- Root supplied owner ruling D3: in-process protobufs do not get blanket `reserved` additions; persisted surfaces receive hard guards. Read `/tmp/centraid-pr1215-review/owner-comment-7170850079.md` and approved plan comments `7184432648`, `7184432988` before any proto compatibility change.
- Do not approve M1/M3/M4. No contract/backup changes outside explicitly authorized tiny docs changes. No commit, push, rebase, or configuration change.
- Cargo uses `flock /tmp/centraid-cargo.lock`; root cleared builds with ~18GB freed. Set `CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_BUILD_JOBS=4` for builds.

## Validation log

### Additional runtime checkpoint (2026-11-28)

The following rows were rechecked after the initial status table above; `core-dispositions.json` is the per-finding source of truth.

| Finding | Updated result | Focused evidence |
|---|---|---|
| Appendix 11 #14 | Fixed and tested. Device-store access now enforces key owner/place while preserving registered Shell `grant.*` Files access and Core widget snapshot reads. | `the_device_store_enforces_registered_owner_and_place_for_shell_access` (1/1). |
| Appendix 12 #6 / Appendix 21 #11 | Fixed and tested. Money writes reject malformed/non-finite/out-of-range values and missing or unknown account/category identifiers before write; no default account/category is synthesized. | `money_create_requires_a_finite_in_range_amount`; `money_create_requires_the_named_live_account_and_rule_category` (2/2). |
| Appendix 12 #12 | Core runtime fix and tests landed: later refusal preserves earlier landed inverses in the existing `AssistSettled.undo` list and reports partial progress. No native iOS/Android `AssistSettled` consumer exists in the checked tree, so shell presentation is not claimed. | `a_later_refusal_preserves_landed_inverses_and_reports_partial_progress` (1/1); `a_mixed_chain_has_one_undo_entry_per_write_and_one_with_no_way_back_is_empty` (1/1). |
| Appendix 21 #6 | Fixed and tested. SPEC §14.1 task/event active-status and next-query filtering is restored; explicit status conditions remain authoritative. | `task_status_words_and_next_event_skip_inactive_rows_but_explicit_status_wins` (1/1). |
| Appendix 21 #7 | Fixed and tested. The empty native member label resolves from the vault self-person row. | `an_empty_native_label_uses_the_vault_self_person_name` (1/1). |

The Screens `event.split` guarded Undo regression is in progress. The test run is currently blocked by unrelated compile mismatches in `crates/screens/src/room/photos.rs` reported to the Screens owner; it is not counted as a pass.

- `source /tmp/centraid-env.sh && flock /tmp/centraid-cargo.lock cargo test -p centraid-core --lib --test notify --test device`: passed, 177 library + 12 device + 15 notify tests; final focused rerun passed 12 device + 15 notify. Logs: `/tmp/centraid-pr1215-core-notify-device.log`, `/tmp/centraid-pr1215-core-notify-device-final.log`.
- `source /tmp/centraid-env.sh && flock /tmp/centraid-cargo.lock cargo test -p centraid-screens --test room_front_shelf_notify`: passed, 1 test; `/tmp/centraid-pr1215-front-notify.log`.
- C18/widget focused run: `cargo test -p centraid-core --test notify` reached 15 passed / 1 failed; the added cross-vault restart test could not reopen its vault because concurrent schema work left the generated schema digest stale. Log: `/tmp/centraid-pr1215-core-notify-c18-target2.log`. The C18 test must be rerun after the digest fix.
- After the schema digest update and test helper correction, `cargo test -p centraid-core --test notify --test follow`: Follow 7/7, Notify 16/16 passed. Log: `/tmp/centraid-pr1215-core-notify-follow-c18-final.log`.
- An earlier shelf test compile attempt exposed two unrelated mutable-borrow errors in `crates/screens/src/room/money_metrics.rs`; the Screens owner fixed those before the passing rerun.

### Notification ScreenCtx bridge checkpoint (2026-11-28)

Core now exposes typed `ScreenCtx::notify_offer`, `notify_ask_permission`, and `notify_facts`. Offers and asks resolve through `foreground_if_shelved()` before touching the notification service, and updates use the ordinary `Event::Notify` schedule path. Facts are the latest accepted `NotifyRequest::Scheduled` snapshot, applied to the shared screen AlertBoard before building screen contexts. The Backup stale-notice URL is owner-bound and maps through the canonical deep-link parser to the registered Room key `backup`.

- `cargo check -p centraid-core -p centraid-screens --lib`: PASS. One unrelated warning remains for `try_vault_currency` in `crates/screens/src/room/money.rs:364`.
- `cargo test -p centraid-core --test notify screen_notify_bridge_offers_asks_and_reads_os_facts_from_core_scheduler -- --exact --nocapture`: PASS, 1/1 (Core scheduler event has owner-bound Backup URL; ask sets ask bit; OS scheduled facts round-trip).
- `cargo test -p centraid-core --test notify owner_bound_backup_link_opens_the_registered_room_and_rejects_a_foreign_owner -- --exact --nocapture`: PASS, 1/1 (Handle routes to `backup`; foreign owner rejected before RoomHost).
- Current exact ledger is 29 `fixed_tested`, 32 `pending_verification`, 6 `partial`, 2 `excluded_by_owner`, 1 `implemented_unverified`, and 1 `refuted`. The earlier 17/46/2 checkpoint is superseded by the current per-finding dispositions in `core-dispositions.json`.

### Covered-room replay boundary test (2026-11-28)

Appendix 04 #13 now has production-path proof. The new integration test attaches `RoomRuntime` (production Shell registry plus isolated test screens) to a real Core `Handle`, requests a shell effect from the source room, covers that room, returns the effect result while covered, then taps Back. The actual response contains `Pop(parent)` followed by `Push(effect-result)`, so the native stack can trim before applying replayed navigation.

- `cargo test -p centraid-screens --lib room::rooms::hue_tests:: -- --nocapture`: PASS, 4/4.
- `cargo test -p centraid-screens --test room_covered_effect_replay -- --nocapture`: PASS, 1/1.

### Draft storage boundary and Parked timing checkpoint (2026-11-28)

The unreferenced `Drafts` wrapper and its obsolete unit tests were removed. Forms continue using the current production per-vault draft keys through the trusted Core device bridge. The bridge now rejects dynamic `draft.<vault>.locker` and `draft.<vault>.locker_*` keys on both write and delete while preserving ordinary drafts. `trusted_core_room_writes_are_owner_and_place_scoped` passed (1/1).

Park now has targeted models for Task/Event timing writes and recurring Task create/complete parity. `native::park::direct_command_patch_tests` passed 9/9 (`/tmp/centraid-park-task-add-current2.log`); `cargo test -p centraid-nativetools --test park_shadow` passed 4/4, including recurring rule/anchor creation and successor-removing completion Undo (`validation/park-shadow-task-create-complete-undo-current.txt`). Real Core day-only Task and Event move→confirm→Undo passes across DST (`assist_day_reschedule`, 1/1). This remains partial evidence for Appendix 12 #1 because most of the direct-command matrix is still not implemented or characterized.

### Bounded reach/count corrections (2026-11-28)

For Appendix 21 #9, `reach_plan` now treats the indexed `entity.created_at` date source as a bounded date plan for Notes and Documents, still scoped by kind. For #10, the exact-store count helper returns `None` for Person and Photo until those narrower world predicates are represented in the store count. `store_reach_contract_tests` passed 2/2, checking both plans' index/filter/bound and the refusal guard. Full real-door >500-row and mixed-organization/child-photo integration evidence is still pending; both dispositions remain partial.

### Atomic confirm and timed-day Undo checkpoint (2026-11-28)

The Core Door now runs a parked turn under one outer Vault transaction. Any refusal rolls back earlier writes and action keys, and publishes no change event. A successful multi-command turn commits once and returns the settled entity receipt. The NativeSession integration confirms two moves of the same timed task in one turn, then one confirmed Undo restores its exact original UTC due instant and zone. The existing Task/Event integration also confirms a day-only move across DST and Undo restoration of exact Task due and Event start/end instants.

- `cargo test -p centraid-core --lib atomic_door -- --nocapture`: PASS, 2/2. `atomic_door_rolls_back_a_successful_step_when_the_next_step_is_refused` verifies no created row, action keys, or change event survive second-step refusal; `atomic_door_settles_create_and_edit_of_one_entity_together` verifies create+edit of one entity commits with the final title and settled receipt.
- `cargo test -p centraid-core --test assist_atomic_create_edit -- --nocapture`: PASS, 1/1. `two_reschedules_of_one_task_commit_together_and_one_undo_restores_original_due` verifies one atomic same-row multi-step turn and one Undo.
- `cargo test -p centraid-core --test assist_day_reschedule -- --nocapture`: PASS, 1/1. `day_only_task_and_event_moves_keep_their_clock_zone_and_exact_undo_values` verifies real Core plan/confirm/Undo for Task and Event.
- Durable logs: `validation/core-assist-same-row-undo-current.txt`, `validation/core-assist-atomic-current.txt`.

Appendix 21 #1–#3 are fixed and tested by the real Task/Event integration. Appendix 21 #13 is partial: the CoreDoor rollback boundary and successful multi-step Undo are covered, but a refusal during a multi-step inverse remains untested. Park now patches `task.add` for modeled task fields; the separate same-turn create+edit and one-Undo native Core scenario still needs its dedicated integration proof.

### Assist World bounds, Locker redaction, and Health day boundary (2026-11-28)

- Appendix 21 #4: custom nested Locker fields are now treated as secret by `kind` (`sealed`, `otp`, `file`) even without a recognized `field_key`; known secret-key fallback remains. Plain custom fields are not masked. The Assist library suite passed 217/217, including malformed-key redaction and sealed append refusal.
- Appendix 21 #12: relation reads use only loaded entity IDs in bounded chunks; transaction reads stay within the fixed recent-month/row window and report older rows. No whole-table link/transfer read remains in these paths.
- Appendix 21 #15: daily Health facts exclude the current local day so a partial day is not presented as complete.
- `cargo test -p centraid-assist --lib native::world:: -- --nocapture`: PASS, 5/5. Durable log: `validation/assist-world-bounds-current.txt`.

### Full Screens checkpoint (2026-11-28)

The fresh whole Screens suite now passes 761 tests, 0 failed, 3 ignored. This supersedes the historical five-failure checkpoint; it remains in the validation directory as history. Root receipt: `reports/pr1215-review-2026-11-28/validation/screens-full-current-pass.txt` and summary JSON. The exact remaining Core review gaps are listed per finding in `core-dispositions.json`; broad Park coverage and native widget/camera-roll integrations remain partial.
