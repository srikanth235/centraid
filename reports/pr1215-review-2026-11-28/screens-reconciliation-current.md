# Screens disposition reconciliation — 2026-11-28

This report reconciles `screens-dispositions.json` with the current saved receipts. The full Screens run at `validation/screens-full-current-pass.txt` is green; the prior 15:51 checkpoint with four red targets is stale. Later focused runs also pass People 13/13 (`validation/screens-people-current.txt`), Money 23/23 and Photos selection 10/10 (`validation/screens-money-photos-current.txt`), Notes/Docs data-loss 8/8 and Notes/Docs/Photos 5/5 (`validation/screens-notes-docs-photo-bytes-current.txt`), Locker 3/3 (`validation/screens-locker-security-current.txt`), and Domain paged-read/sentinel tests (`validation/domain-read-registry-current.txt`, `validation/domain-all-paged-reads-current.txt`).

## Confirmed remaining behavior gaps

1. **Home counts truncate at the first page (A04 #4).** `first::count` calls `entity.by_kind_recent` once, whose page bound is 50, then returns `rows.len()`. Home tile counts become wrong for a kind with more than 50 rows. The ledger now records this as an actual source gap, not a generic pending status.
2. **Money “Mark reviewed” is refused (Appendix-20 F4).** `money.rs` sends `tag.add` `{ids, tag: "reviewed"}`; the action schema requires `label`. The ledger records the mismatched payload and the needed Room-level assertion.
3. **Locker Starred still has no search (Appendix-03 #9, partial).** The Lock action is present and passes `room_locker_security` 3/3, but Starred calls `locker_band(..., allow_search=false, allow_lock=true)`. Search remains the real residual behavior.

## Implemented behavior with remaining proof gaps

- **Reminders Inbox cap (A01 #11):** the 500-row source cap is gone and the list chooser/list rows/trash have page tests; there is no dedicated >500 Inbox count-versus-reachable-rows regression. Kept `implemented_pending_verification`.
- **Money overflow guard (A01 #9):** source uses checked negation and checked currency totals, but no maximum-value aggregation regression was found. Kept `implemented_pending_verification`.
- **People status/Undo (Appendix-02 #11):** Add to List and removal now have real one-Undo assertions, and trash/restore/purge plus merge behavior tests pass. The latter tests do not independently assert status/Undo or the explicit irreversible confirmation contract for each operation; kept `partial_verified`.
- **Photo grouped behaviors (Appendix-02 #19):** owner refs, page-501 navigation, adjacent viewer refs, error fail-closed behavior, album selection/drafts, filtered-empty recovery, trash-kind copy and selection Undo are covered. Slideshow/native playback and the full grouped interaction surface still need their own current native proof; kept `partial_verified`.
- **Calendar clear/repeat semantics and organizer export coverage:** current Calendar recurrence, zone, clipping, paging, split, trash, guest, and stale-day tests are green. The separate “Never clears a recurrence” and “Lists/Calendars/Albums/Places export and import” claims do not have a direct complete regression in the current receipt set; those rows remain pending rather than being inferred from the green suite.

## Stale evidence/statuses reconciled

- Money import atomicity/parser, currency totals, shared read-failure behavior, People page-two picker and current People/Undo tests now cite current receipts. F8 is closed using the Screens Money and Vault `txn_import` receipts, including mixed create/update Undo and profile/checkpoint Undo.
- Empty Trash (#02-04) is verified by the real-Core `room_empty_trash` case across all app scopes, preserving foreign Notes trash.
- Calendar C2/C3/C8/C9 and Calendar #01/#05/#14/#15/#16/#17 now cite the current 15/15 regression suite; they were not left pending because an older full-run log predates the fixes.
- C1 is verified using the affinity-correct text sentinel regression plus the populated walk over every registered paged read.
- C4 is verified for the Screens producer through the current Core ContentUrls contract test; native decoding remains tracked in native validation.
- C7 is verified: Money displays per-currency posted totals, uncategorized spend, and an explicitly vault-currency-scoped Home value.
- C13 is verified for status generation/retry behavior by `rooms` 22/22 and Host inverse tests 8/8.
- The prior full checkpoint’s People/Notes/Docs/Photos failures were resolved by later focused current-source passes listed above; do not reuse that red checkpoint as current failure evidence.

No Screens source was changed during this reconciliation; the source hold remains in effect.
