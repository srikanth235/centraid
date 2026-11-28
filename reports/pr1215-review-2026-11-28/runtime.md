# Runtime review dispositions

Scope: the assigned A04 runtime findings #2, #3, #5, #8, #9, #12, #14, and #15. Per-ID machine-readable evidence is in [runtime-dispositions.json](runtime-dispositions.json).

## Fixed and tested

- **#8 Organize and link-picker pagination:** both screens retain the loaded prefix when Show More is tapped. The isolated runtime tests prove organizer destinations and link-picker search results from page one remain visible alongside page-two items.
- **#9 Schema helpers:** `field.rs` no longer carries unused value encoders or `Field`. The screen catalog generator emits only the helper implementations required by generated manifest output. `cargo xtask screens-catalog` regenerated the catalogue; current output needs only `text`.
- **#12 Test support:** stale proof-screen wording and unused seeded-time test support were removed. Clock injection remains available through the used clocked constructor.
- **#14 Selection limit:** shared selection now stops at `centraid_domain::action::MAX_TARGETS`; the room displays the Rust-owned selection-limit sentence when Select All or another selection exceeds the cap. The new 600-note integration test confirms exactly 500 are selected, one bulk trash action succeeds, and one Undo restores all 600.
- **#5 Unindexed title search:** Screens uses registered, SQL-filtered, keyset-paged Domain reads for title matches, preserving Unicode-folded substring matching while filtering before LIMIT. Screens search tests pass; Vault/Domain filtered-read and registry-plan coverage also passed. Details are in `validation/domain-paged-read-coverage.md`.

Validation: `cargo test -p centraid-screens --test room_runtime_review` passed 5/5. The Backup producer bridge, Settings recovery route, page retention, and capped 600-item selection paths passed. `cargo test -p centraid-screens --test room_search_fts` passed 8/8. Exact command output is preserved in `validation/runtime-review-current.txt`.

## Implemented, hosted/platform validation pending

- **#3 Settings recovery key route:** iOS handles `ShellEffect.open_screen` and forwards the exact Rust route through the existing `ShellModel.open` callback. Core’s existing `words.show` path remains responsible for OwnerCheck and secret lifetime. The Rust room runtime route regression passed within the 5-test suite. Swift/XCTest hosted validation is pending.

## Fixed and tested in Rust; platform validation pending

- **#2 Backup notifications:** `AlertBoard.offer/ask` forwards through typed Core `ScreenCtx` methods to the foreground scheduler. `Ctx.with_alerts` seeds Backup facts from Core’s scheduler snapshot. A Runtime integration test drives the real `backup::alerts::offer_of` producer and verifies its notices/wanted IDs reach `ScreenCtx`; Core’s separate scheduler bridge test passed 1/1 and owner-bound Backup RoomOpen routing passed matching/mismatch checks. Native notification scheduling/presentation remains pending hosted iOS validation.

## Fixed and tested

- **#15 Load-more cap:** Notes’ 1100-row/30+30 regression, Reminders’ 501-row chooser regression, Photos’ 501-row continuation, and Photos viewer-neighbour paging all have focused passes. Photos reaches row 501 across 11 pages; the viewer regression finds the target at index 55 of 61 and returns exact neighbors, while a reader error fails closed. Current receipts: [viewer/501-page tests](validation/screens-photo-viewer-current.txt), [reader failure](validation/screens-photo-neighbor-error-current.txt), and the earlier [Photos selection tests](validation/screens-luna-focused-current.txt). A separate broad multi-target batch remains red in Money/People; those failures are not used as evidence for #15. The remaining `MAX_TARGETS` is the distinct action request limit handled under #14.
