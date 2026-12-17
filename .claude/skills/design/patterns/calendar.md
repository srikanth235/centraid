# Calendar and Reminders

- **Reminders adds inline (owner, 2026-12-04).** `+` (or a list's "New reminder" row, or a reminder's Add subtask) opens an empty row at the end of the current list with the keyboard up and the header key turned to Done. Return adds what was typed and opens the next row; Return on an empty row closes it; an (i) at the row's end adds it and opens its details page; Done adds anything typed and closes the row. A trailing "tomorrow" or date is previewed under the row and becomes the due. The row being added is the list card's last row (see "Add rows" under Forms); a faint "Add note" line sits under the title and preview in the meta style, aligned with the title (a tap writes the note). Its keyboard toolbar is the shared one (see Controls) with Date, Remind (a time), List (defaults to where the row files), Star and `#`, and nothing else (no Details, Link or Photo key): each sets its value on the row being added and shows it in the preview line under the title, a set one is tapped again to change or clear it, and `#` types a `#` at the end of the title and opens the tag suggestion list (a `#tag` in the title tags the reminder, `@` or `[[` in it links). Photos and files are attachments, added from the details page. The row files where it is: the Inbox, the open list, the reminder (a subtask); Today and Scheduled add it due today, All to the Inbox, Starred starred, and Completed has no `+`. Reminders' root `+` opens the Inbox with the row open. There is no full-screen New reminder form. On short Android screens the list title moves between the back chevron and Done while the keyboard and Undo need the space below.

## Reminders on a Calendar day, and Overdue

Calendar follows Apple's: a dated reminder is a row of its day, and the day is where it can be ticked (owner, 2026-11-09, "follow Apple"). The tick is the task's own action, `task.complete` or its reopen: actions belong to kinds, not apps, so Calendar runs the same one Reminders does and holds no write of its own.

| Moment | Draws | Never |
| --- | --- | --- |
| A dated reminder on a Calendar day | a row (Day's list, Week's and Day's hour grid, an all-day chip) with its check circle in the list's colour; a tap on the circle ticks it, a tap on the row opens it in Reminders | a Calendar-owned write, a second Reminders page |
| A ticked reminder | stays on its day with a filled circle; the circle un-ticks it; the status line says "Task done" with Undo, in the words Reminders uses | the row vanishing, a toast |
| A repeating reminder | every occurrence on its day: the open one is the real row and ticks; a later one is the series' projection, drawn read-only (its circle opens the reminder instead of ticking) | one row for the whole series, a tick on an occurrence that has no row |
| Overdue on Calendar | Day on today: an Overdue group above the day, oldest first, each row saying how long ago, ticking like any other; no Catch up verb (that page is Reminders'). Deliberately beyond Apple, whose Calendar shows no overdue reminders (owner, re-confirmed 2026-12-04) | the group on any other day, in red beyond the state colour |
| Overdue in Reminders | the Today list opens with an Overdue section at the top, its Catch up verb leading to the Catch up page; the Catch up page stays where it is | a separate "You were away" notice: Apple has none, so there is none |
| The Reminders home | the four smart lists (Today, Scheduled, All, Starred), MY LISTS (the one small-caps heading) as a card whose last row is the accent "Add list" (round soft-wash plus in the icon column, hairline above), then **Completed as a quiet row in a small card of its own at the very foot** (graphite check, "Completed", chevron, no fill and no count), the Inbox's count (the true total of open reminders in it, never the board window's), and the sort key, which stays: it sets the view every list without its own starts from, so its headings say so ("Show in every list", "Sort every list") | a count that stops at 100 |

The hour gutter of Day and Week follows the phone's 12 or 24-hour setting (2026-12-09).

An event's alerts are shown **longest lead first** (owner, 2026-11-13): the first alert is the one that fires first (1440 then 60; 30 then 10), the editor's Reminder holds the longer lead and Second reminder the shorter, whatever order the member typed them. The order typed is not kept; the vault holds a set.

A task's alerts (owner, 2026-11-18): a timed reminder alerts at its time by default, and "Early reminder" adds one earlier alert beside it; the editor offers None, 10 minutes, 30 minutes, 1 hour and 1 day, and None means the alert at the time alone.

- When adding an event for today, suggest the next whole local hour, starting at 09:00. After 23:00 the suggestion rolls into tomorrow. Preserve a chosen calendar slot or a resumed draft, and allow the member to choose an earlier time. In Week, turn narrow timed titles along the length of their slot. Each accessible slot names its day and time.

[Product rulings](../../product/rulings/calendar.md)
