# iOS parity review (PROPOSAL)

**Status: PROPOSAL.** Nothing here is decided. It compares Centraid's mini apps with their Apple counterparts on iOS 26.5, lists the differences seen, and names what causes each on our side. Product calls are left to the owner (the questions at the end).

## How this was done

- Device: a separate iPhone 17 Pro simulator on iOS 26.5, region formats day-month ("4 Dec 2026", "Midday"). Centraid was the already-built Debug app, filled with the demo vault (`mobile/scripts/demo-vault.sh ios`). Apple's apps got a little made-up data through their own UI or `simctl` (two events, three reminders, four contacts, three files). Permission and notification prompts were declined.
- Only differences seen on screen are listed. Where a screen could not be reached, the row says so and names its source (a board or the code).
- Not covered: **Locker unlocked** (the simulator's passcode prompt was not answered; Locker's home and item were read from the `Locker` and `LockerItem` boards), and **Notes against Mac Notes** (desktop control was not granted, so nothing was seen; our Notes is described for the record only). Money and Photos were skipped as briefed.
- Severity: **P0** breaks Apple's muscle memory or our own "follow Apple" rule (Calendar and Reminders: `behaviour.md:69`, `rulings/home.md:5`), or breaks a rule of our own; **P1** noticeable; **P2** polish.
- Deliberate: **yes** = an owner ruling or a product principle covers it; **no** = nothing chose it; **rule** = a general `behaviour.md` rule causes it, but no ruling chose this outcome for this app.

## Top findings

1. **Trailing swipe does nothing on iOS, in every app (P0, bug).** `RoomSwipeModifier` (`mobile/iosApp/Sources/Kit/RoomBlocks.swift:869`) puts `.swipeActions` on rows, but rooms draw rows in a `ScrollView` + `LazyVStack` (`RoomView.swift:545`). SwiftUI only honours `.swipeActions` inside a `List`, so the swipe is dropped and a horizontal drag opens the row. Breaks `behaviour.md:50` ("A trailing swipe moves a row to the trash") and Apple's swipe-to-delete in Reminders.
2. **Calendar's Month view is a dead end (P0).** Tapping a day only moves the selection (`room/calendar.rs:1759–1771` sets `anchor_day` and stays in Month). Apple opens that day. Nothing in our Month shows the picked day's events.
3. **Calendar's hour labels break and shout (P0, visual).** The gutter is 46 pt wide (`CalendarGridCanvasView.swift:29`), the label is the `jmm` template ("12:00 AM") in the `badge` type, which is caps (`design/tokens.toml` `[type.badge] caps = true`). The result is "12:00 A / M" on two lines in Day and Week. Apple writes "5 AM" with a small AM, and "Midday".
4. **The week starts on Monday whatever the region (P1).** `calendar.firstWeekday = 2` is hard-coded (`CalendarGridCanvasView.swift:182`). Apple follows the region's first weekday (Sunday on this simulator).
5. **Docs opens a document to a metadata page, never the document (P0).** `DocDetail` (`room/docs.rs:1925`) draws a body only for text documents; a PDF or image shows its size, versions and a bar of verbs. Files opens straight into Quick Look. The grid also shows a generic glyph for every file, a JPG included, where Files shows thumbnails.
6. **Select is missing from the Reminders funnel (P0 against our own rule).** `reminders_view.rs:117` builds Show and Sort only. `behaviour.md:36`, `:37` and `:51` require "Select" as the funnel's first item on every list app root. Apple's Reminders has Select Reminders in its "…" menu.
7. **Pushed-page titles are centred on several detail pages** (an event, a task), against `behaviour.md:13` (large title at the leading edge). Apple draws them leading too. People and Notes are fine; Docs is fine.
8. **Calendar's Day and Month disagree with each other.** Day has the "‹ December" pill and no title; Month has a large "Calendar" title, a scope line, an in-content view chip and a stepper, and no "‹ 2026" pill. Apple's Day, Month and Year are one stack of back pills with the same three trailing keys on each.

## Calendar ↔ Calendar

Every difference here counts against `behaviour.md:69` ("Calendar follows Apple's").

| Area | iOS 26 Calendar | Centraid | Cause | Deliberate | Sev |
| --- | --- | --- | --- | --- | --- |
| Root header | "‹ December" pill leading; one glass group trailing with view menu, search and + | "‹ December" pill; view key and a filled ink + ; no search in the header | `behaviour.md:36` (at most two keys, never search) and `:38` (search is the band's) | rule | P1 |
| Foot | "Today" pill leading, Calendars and Inbox keys trailing, no tab bar | Band: Home, Calendar · Calendars · More, search. A "Today" pill floats only when away from today | `behaviour.md:31`, `:43`; `rulings/home.md:5` (band `Calendar · Calendars · More`) | yes (band); no (Today hidden on today) | P1 |
| Day: date line | "Friday – 4 Dec 2026" row under the week strip | No date line; the day is only the lit number | code (`CalendarGridCanvasView`) | no | P2 |
| Day/Week: hour labels | "5 AM", "Midday" | "12:00 A / M" wrapped, caps | `badge` type is caps; 46 pt gutter; `jmm` template | no | P0 |
| Week strip | No dots | A coloured dot per calendar under each day | code; `behaviour.md:171` asks for one neutral dot on a month day, not coloured dots | no | P2 |
| First weekday | Region's (Sunday here) | Always Monday | `CalendarGridCanvasView.swift:182` | no | P1 |
| View menu | Day: Single Day · Multi Day · List. Month: Compact · Stacked · Details · List. Year by the back pill | One "View" menu: Day · Week · Month · List · Year | `behaviour.md:37` (view choices in the funnel menu) | rule | P2 |
| Month layout | Large month name in content, "‹ 2026" pill, continuous vertical scroll, only the month's days | Large "Calendar" title, "December 2026 · 50 events", Month chip and ‹ › stepper, 6-row page with neighbouring months' days | `behaviour.md:12`, `:31` (title, subtitle, one control row) | rule | P1 |
| Month cells | Event names as chips (Details, the default); dots only in Compact | One neutral dot | `behaviour.md:171` (owner, 2026-12-01, D12) | yes | P1 |
| Month: tap a day | Opens that day | Selects it; nothing else changes | `room/calendar.rs:1759` | no | P0 |
| List view | "Friday – 4 Dec" headings, today's in red; calendar colour bar per row; start and end times trailing | "Fri 4 Dec"; rows in a card; time under the title; no colour bar | code (`calendar.rs` list lens) | no | P1 |
| Week blocks | Mixed-case titles | Titles in caps, cut to "TEA M S…" | caps `badge` type on narrow blocks | no | P1 |
| Overdue | None on the Day view | An Overdue group of reminders above today | `behaviour.md:76`, `rulings/home.md:5` | yes | — |
| Event page header | "‹ 4 Dec" (back names the parent) and an "Edit" word | Round chevron with no words, "…" | `behaviour.md:13` (round back key; one trailing action) | rule | P1 |
| Event page body | Leading title, date and time lines, a mini day timeline, Calendar and Alert pickers editable in place, "Delete Event" at the foot | Centred title, "Event · Monday 7 December · 12:30–14:00", read-only label-over-value rows, Guests, LINKED TO | `behaviour.md:13` (leading title) not followed; facts are read-only by design of `RoomFacts` | no | P1 |
| Event "…" menu | (no menu) | Edit, Star, Snooze, Cancel event, Move to trash, Move or tag; trash is not last | Star on events and trash order: `behaviour.md:55`, `:153` says trash last | no (order) | P2 |
| Long-press an event | Lift to drag to another time; menu in List | Opens the event | no drag in `CalendarGridCanvasView` | no | P1 |
| New event | Sheet: X and a ✓ key; Event/Reminder switch; grouped cards (Title+Location, All-day/Starts/Ends/Travel, Repeat, Calendar, Alert) | Full-screen form: X, title, a filled "Save" pill; ungrouped rows; labels above fields; "Reminder / Second reminder" | `behaviour.md:14` (EditorRoom form), `:56`; no switch by `rulings/home.md:5` | partly (no switch: yes) | P1 |
| Times | Locale's 12-hour on every screen | Detail says "12:30–14:00", editor "12:30 PM" | Rust formats detail times, the native picker formats the editor | no | P2 |
| Calendars | Sheet from the foot, a tick to show or hide each calendar, Add Calendar | A band tab listing calendars, no show/hide | `rulings/home.md:5` (band) | yes (tab); no (no show/hide) | P1 |
| More | None (settings live in iOS Settings) | Connect Calendar, Import .ics, Export, Trash | `behaviour.md:41` | yes | — |

## Reminders ↔ Reminders

Every difference here counts against "follow Apple" (`rulings/home.md:5`).

| Area | iOS 26 Reminders | Centraid | Cause | Deliberate | Sev |
| --- | --- | --- | --- | --- | --- |
| Home header | No title; glass keys trailing: search, add list, "Edit" | Large "Reminders" title, funnel, ink + | `behaviour.md:12`, `:36` | rule | P1 |
| Smart tiles | Filled in the list colour, count top right: Today, Scheduled, All, Completed (Flagged when used) | White cards with a coloured icon: Today, Scheduled, All, Starred, and a grey "Completed · Logbook" bar | `behaviour.md:169` (white tile), `:55` and `rulings/home.md:5` (Starred, no Flagged) | yes | P2 |
| Add list | Toolbar key | "Add List" row at the end of My Lists | code | no | P2 |
| New reminder | Floating + at the foot in the list colour; adds an inline row, Return adds the next; (i) for details | Ink + opens a full-screen "New reminder" form (All day, Due, Repeat, Notes, List, More details). Inbox also has a "New reminder" field and an "Add reminder" button at the top | `behaviour.md:14` (structured form), `:53` | rule | P0 |
| List pages disagree | One layout for every list | Inbox: + key, field at the top. Work: funnel and "…", field at the foot, "1 completed · Show" | code (`reminders.rs` list builders) | no | P1 |
| List title colour | Large title in the list's colour | Large title in ink | `behaviour.md:171` allows list colours on big titles; not used | no | P2 |
| Overdue | Date in red | "OVERDUE" amber caps badge | `badge` type; `behaviour.md:165` (meaning colour) | rule | P2 |
| Starred | Flag glyph on the row | "STARRED" green caps badge, cut to "STARR…" beside OVERDUE | `behaviour.md:55` (Star), badge style | yes (Star); no (badge, cut-off) | P1 |
| Completed | Hidden unless "Show Completed" | Today shows a done task inline with a filled circle | `behaviour.md:74` covers Calendar only | no | P2 |
| Trailing swipe | Details · Delete | Opens the task (swipe dropped) | `RoomBlocks.swift:869` in a `ScrollView` | no | P0 |
| Long-press | Context menu | Nothing seen on Inbox rows, though `reminders.rs:340–375` builds a row menu | needs a check on device | no | P1 |
| Select | "Select Reminders" in "…" | Not in the funnel | `reminders_view.rs:117` | no (breaks `behaviour.md:51`) | P0 |
| Task page | Details sheet: Cancel and Done, Notes, URL, Date, Time, Location, Tags, Flag, Priority, List, Subtasks, image | Pushed page: ✓ and "…", centred title, Date, Repeat, Star switch, Priority, Subtasks, Around this | `behaviour.md:13`, `:60` | rule (centred title: no) | P1 |

## People ↔ Contacts

| Area | iOS 26 Contacts | Centraid | Cause | Deliberate | Sev |
| --- | --- | --- | --- | --- | --- |
| Root | Title small, search field and + at the foot, A–Z rail | Large "People", funnel and ink +, band (People · Touch · More), search key, A–Z rail | `behaviour.md:12`, `:36`, `:38`; `rulings/home.md:9` | rule | P2 |
| Rows | Name only, surname bold | Name, then role and last contact; star after the name | `rulings/home.md:9` (R6, last contact) | yes | — |
| Person header | Tinted poster, large avatar, organisation, then Message · Call · Video · Mail keys | Initials avatar, name, role, cadence line, "STARRED" badge, "Log a touch" and "…" | `rulings/home.md:9` (touch in one tap) | yes | — |
| Contact points | Tap calls or mails; trailing call or mail glyph | A copy key on each; no call or mail | code | no | P1 |
| Edit | "Edit" word | "Edit" word and "…" | matches | — | — |

## Docs ↔ Files (and Quick Look)

| Area | iOS 26 Files | Centraid | Cause | Deliberate | Sev |
| --- | --- | --- | --- | --- | --- |
| Tabs | Recents · Shared · Browse | Recents · Browse · Starred · More | `rulings/home.md:10` (O-15); no Shared by the non-goal | yes | — |
| Root header | Large title, "…" (Select, view, sort), search field under the title | Large title, "Changed lately · 25 documents in Docs", funnel and ink + , search in the band | `behaviour.md:36–38` | rule | P2 |
| Grid | Real thumbnails; name, time, size; "3 items" footer | Same generic page glyph for every file (a JPG too) with a type badge; one name keeps ".txt", the others do not | code (`build_doc_card`, `docs.rs:410`) | no | P1 |
| Open a document | Quick Look: the document, page count, title menu, "…", Preview, Share | Metadata page: "Lease agreement.pdf", breadcrumb, size, earlier versions, a bar of share, star, tag, trash | `DocDetail` (`docs.rs:1925`) previews text only | no | P0 |
| Long-press | Copy, Move, Share, Quick Look, Open With, Get Info, Rename, Compress, Duplicate, Tags… | Menu built in `docs.rs:311` (Open, Star, …); not exercised | — | — | — |

## Health ↔ Health

| Area | iOS 26 Health | Centraid | Cause | Deliberate | Sev |
| --- | --- | --- | --- | --- | --- |
| Root | "Summary" large title, profile picture top right, Pinned with "Edit" | "Summary", "Friday 4 December · read from Apple Health", "against your own typical", no Edit | `rulings/home.md:13` (Steps and Sleep pinned, fixed) | yes | P2 |
| Tabs | Summary · Sharing, search circle (Browse) | Summary · Trends · Workouts · More, search | `rulings/home.md:13`; no Sharing by the non-goal | yes | — |
| Metric page | D · W · M · 6M · Y, + to add data, About | Week · Month · 6 months · Year (no Day); edit from the page | `rulings/home.md:13` | yes | P2 |
| Colour | Each metric in its own hue | Every metric in the Health colour | `behaviour.md:169` (owner, 2026-12-02) | yes | — |

## Locker ↔ Passwords (from the boards)

| Area | iOS 26 Passwords | Centraid | Cause | Deliberate | Sev |
| --- | --- | --- | --- | --- | --- |
| Root | Large title, "…", tiles All · Passkeys · Codes · Wi-Fi · Security · Deleted, search field and + at the foot | Locked: large title, "Locked", one ink "Unlock with your passcode"; band Items · More, no search. Unlocked (board): All · Codes · Cards · Wi-Fi · Trash, "2 logins share a password", Starred | `rulings/keep-protect.md:21`, `:26` (no Security verdicts) | yes | — |
| Unlock | Face ID before the window shows | An explicit unlock page | `rulings/keep-protect.md:17`, `:23` | yes | — |
| Cards | In Wallet | A Cards tile in Locker | `rulings/keep-protect.md` | yes | — |

## Notes (not compared)

Mac Notes was not opened (no desktop control). For the record, our Notes root has a "Starred" section first (Apple: Pinned; `behaviour.md:55`, deliberate), rows with title, preview and "Edited … · notebook", and caps "ABOUT · ANA DÍAZ" badges that squeeze titles onto two lines. The note page draws the title twice (in the bar and as the first line) and keeps the format bar at the foot with no keyboard up. A Mac comparison would differ from the iPhone in layout anyway (three panes, toolbar).

## Rules that cause differences in several apps

| Rule | What it does across apps |
| --- | --- |
| `behaviour.md:36` and `:38`: no search in the header, search is the band's trailing key | Calendar, Reminders, People, Docs, Passwords all put search at the top or in a foot field; ours is always a band key |
| `behaviour.md:12` and `:31`: large title on every app root, plus a scope line | Calendar (Day vs Month split), Reminders home and People, where Apple has no large title |
| `behaviour.md:14`: a structured form is a full-screen EditorRoom with Save | New event, new reminder; Apple uses a sheet (Calendar) or inline rows (Reminders) |
| `behaviour.md:13`: round back key with no words | Calendar's event page ("‹ 4 Dec"), Contacts and Files all name the parent; Notes already does ("‹ Notes") |
| `[type.badge] caps = true` in `design/tokens.toml` | Caps on hour labels, week blocks, OVERDUE, STARRED, ABOUT · … badges; Apple uses mixed case or glyphs |
| `RoomSwipeModifier` in a `ScrollView` (code, not a rule) | No swipe anywhere on iOS |

## Owner questions

Each is a place where matching iOS would overturn a ruling.

1. **Calendar month cells:** Apple's default shows event names; D12 (`behaviour.md:171`) says one neutral dot. Keep the dot, or follow Apple's Details?
2. **Calendars as a tab:** Apple has a show/hide sheet from the foot. Keep `Calendar · Calendars · More`, and add show/hide to the tab?
3. **Search in the header:** for Calendar and Reminders, where "follow Apple" applies, should the header carry search (a third key), against `behaviour.md:36`?
4. **Reminders capture:** Apple adds reminders as inline rows. Should + add an inline row in a list (with details behind it), replacing the full-screen form of `behaviour.md:14` for tasks?
5. **The back key's words:** Apple names the parent ("‹ 4 Dec", "‹ Notes"). Should `behaviour.md:13` allow the parent's name in the pill?
6. **Calendar's New sheet:** Apple has an Event/Reminder switch; `rulings/home.md:5` says none. Still right?
7. **Overdue on Calendar's today** (`behaviour.md:76`) has no Apple equivalent. Keep it under "follow Apple"?

The bugs (top findings 1–6) need no ruling; they break rules we already have or are plain defects.
