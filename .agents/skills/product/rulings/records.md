# Decisions specific to an app

## Calendar and Reminders

Separate events from tasks, including creation, search and Home (2026-11-09, #1214 reaffirmed 2026-11-26). Calendar shows repeating tasks on their days, and overdue ones as one line above today that opens them in Reminders (#1301, 2026-12-23). Use the same completion action and open the task in Reminders. Phone lists fill task lists, including completion changes unless the member has overridden them. Keep distinct colours. Reminders uses lists, optional sections (O-13, 2026-11-30) and one level of subtasks. Star is the only importance mark. Keep Inbox among ordinary lists. Add inline and allow successive entries (2026-12-04). Catch up lists what is overdue and offers Move all to today and Complete all, each with one Undo. A finished reminder says the day it was finished (#1301, 2026-12-23)

- Keep calendar visibility on this phone across launches and apply it in every view. Offer show or hide all. When every calendar is hidden the page says so and offers Show all, and an event added to a hidden calendar shows that calendar again (#1301, 2026-12-23). Compact Year opens whole months. Miniature dates are decorative (#1214, 2026-11-28).
- Show invite status, organizer and replies read-only (2026-12-01). Hand phone invitations back to Calendar, on the event on Android and the day on iOS. Offer Mail for imported invitations with an address. Neither applies to self-created events (#1219, 2026-12-02).
- Timing can vary by occurrence. Guests, reminders, links and calendar belong to the series, and the page for one day ends with a row that edits the whole series. “This and the following” splits into independent events. Confirm cancellation. Warn about overlap without blocking.

## Notes, People and Docs

- **Notes.** Autosave prose. Use the first line for an untitled note. An unavailable body stays read-only. Starred notes come first, including within notebooks (#1219, 2026-12-02). A journal entry adds its date and, if the member wants one, a mood (O-18, 2026-11-30; #1301).
- **People.** Keep relationships mutual. Last contact includes the latest touch, attended event, payment, depicted photo or note about the person. Say which (#1219, 2026-12-03). Keep a dated timeline, notes separate and Locker out. Show reconnection needs. Allow one-tap touch logging. Propose vCard merges, keep both people’s connections and support export by list. Derive avatar colour.
- **Docs.** Recents spans all folders by latest change. Browse by folder and offer Starred (O-15). Scan or choose a file. Each document has one location. Allow nesting and repeated sibling names. Use tags for other groupings. History shows versions. A name leaves out the file’s ending, which the kind says. Leave out a size under 1 KB. A row and a page show the day the document last changed, also in Starred. A folder is renamed and moved to Trash from its page and its row. A tap on a text document’s words opens them for editing at that place. A long text is shortened on its page and opens to be read whole. Offer Download original only while the file is away (#1301, 2026-12-23).

The owner approved [lopdf](https://github.com/J-F-Liu/lopdf) for local Docs editing (#1301, 2026-12-29, backend handoff). Both phones need the same writable annotations, form values and page operations. Separate platform implementations would duplicate these rules, and rendering pages to pictures would lose editable fields. The MIT-licensed Rust crate runs in the vault with default features disabled. The [lockfile](../../../../Cargo.lock) adds lopdf 0.48.0 and 18 transitive packages. The gateway build adds none. A stripped arm64 Mac file-read probe grew from 336,320 to 1,327,280 bytes with strict PDF loading and saving enabled. Final app size on each phone remains unmeasured.

## Health

Compare whole days to the member’s own typical range. A day that is still running counts in no average, trend or comparison (#1301, 2026-12-23). Require enough data, and say so where a longer span adds none (“Not enough data for a year yet.”). No target, invented zero or raw sensor stream. Compare trends to the preceding equivalent period. Keep Summary on today with at most two highlights. Use the metric page for past days. Keep Vitals and Workout kinds accessible before connection. Ask the phone’s store only for what Health shows, and use the phone’s permission choices (#1301, 2026-12-23). The first page offers one entry by hand under Connect. Derive workout names from time of day and kind (2026-12-02).

Save only figures touched. A corrected daily total stays in force even if the sensor later agrees, until the member explicitly takes the phone value back (2026-12-01). Keep source evidence. A workout or reading can go to trash without reappearing after refresh. A daily total cannot.

## Money

A personal ledger keeps the statement as evidence. Use monthly activity, plans and totals. Plus starts a transaction with amount focused and the last account. Keep statement import available there, in More and on first open (#1219, 2026-12-02).

- Ask about ambiguous dates and likely matches. Reimport preserves corrections, identity and trash. Trashed lines leave totals and search. Derive recurring charges. Preserve bank wording alongside payee rules. File receipts with the transaction.
- Splits must balance. Exclude transfers from spending and keep direction and account until unlinked. Keep written figures on currency correction and refuse fractional loss. Show currency, valuation source and rate. Missing rates mean unavailable.
- Resolve **every** overlapping budget month before a category merge, even identical budgets. Keep currency and scope visible. Let the member keep either budget intact or combine and resolve any carry-forward difference (#1214, 2026-11-28).
- Deleting a category is permanent and asks once. The question counts the payments that move to “No category” and names what goes with it: its budgets, its rules and the other parts of a split. No payment is lost (#1301, 2026-12-23, replacing 2026-11-29).
- A rule is made only when the member asks. After a category is chosen, one message offers the same for every payment from that payee, and one Undo takes all of it back (#1301, 2026-12-23).
- A budget line compares only what has a budget. A plus and green mean money in. Money out is plain (#1301, 2026-12-23).
- A bank file with unknown headings asks which column is which, and the layout is remembered. A statement balance that disagrees says by how much and opens the days since the statement before it (#1301, 2026-12-23).
