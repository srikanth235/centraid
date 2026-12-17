# Gestures and selection

One set of rules, the same in every app (owner, 2026-11-25). Values and words are in the mockups and the kit; these are the behaviours.

- **Long-press** a row opens the platform menu of what can be done to it (the same verbs as its detail page). It is a shortcut, never a verb's only home: every verb in a row's menu is also on the item's page, on the list's own header or sort key's menu (Select, a mode of the list, is the sort key's first item, or Photos' Select key), or the row draws a trailing "…" key (`RoomRow.menu_key`). A screens test (`room_long_press_verbs`) names each offender.
- **A trailing swipe moves a row to the trash** with no confirm; the status line's Undo and the trash cover it.
- **Select** is one mode with one bar, entered from the sort key's menu's first item ("Select") on every app root that has no Select key, and from a row's long-press. Any verb the bar offers acts on one item or a hundred as **one commit with one Undo**. The band hides while selecting. **Photos' bar is allowed to differ from the list apps' (as iOS Photos does): an icon toolbar at the foot with Share (Send copies) in a circle at the leading edge, the count centred ("Select items" with nothing picked, "3 selected" otherwise, said once and never in the header), and Trash in a circle at the trailing edge, both disabled at zero; Select all, Organize and Star live in the header's "…", beside a round ✕ that ends selection (`RoomSelection.icon_bar`).** The list apps' bar is the same on both shells and fits a 402 pt phone: each verb an icon over its one-word label, the verbs that keep the items at the leading edge, a destructive verb (Move to trash) apart at the trailing edge in red, so a reach across the bar never lands on it; the count is the header's alone (board `NotesSelection`).

- **Star** is the one mark of importance (Docs, People, Locker, Photos, Reminders, Notes); starred rows sort first where a list shows them first. There is no Pin. Archive hides without trashing.

[Bulk deletion](confirmations.md) · [Undo](status-line.md) · [Photos](media.md)
