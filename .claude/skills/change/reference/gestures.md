# Gestures and saved position

[App plane](../app-plane.md) · [Tasks](../SKILL.md)

## Gestures, selection, and keeping your place

**Row gestures (N15).** The same on every row of every kind:

| Gesture | Meaning | Mechanics |
| --- | --- | --- |
| Tap | Open (or toggle, in Select mode) | `RoomTap` on the row |
| Long-press | The row's `menu` | Platform menu; items per kind: **Open**, **Star** (or Unstar), **Move to…**, **Tag…**, **Share** (visible, unsealed kinds), **Select**, **Move to trash**; plus the kind's own verbs (**Done**, **Snooze**, **Merge**, **Archive**). Rust supplies the rows; a verb the kind lacks is absent, never disabled |
| Trailing swipe | Move to trash, **no confirm** | `row.swipe`; the status line says "{title} moved to trash" with Undo |
| Select | Many at once | A key (or a menu row) sets `selection.on`; a tap toggles; **one** `selection` bar holds the valid verbs for the whole set; one commit and one Undo for the set |

A kind that cannot be trashed from the swipe (a Locker item behind its wall) draws no `swipe`.

**Keep my place (N14).** Back keeps your place; ✕ clears search. Each room saves, **in memory only**, the state it needs to look the same on return:

| Saved on push | Restored on pop (`Room.restore`) |
| --- | --- |
| Scroll position as the first visible row's `selector_id` and `anchor_fraction_milli` (0–999 of how far past it is scrolled); never a pixel offset | The room re-scrolls to that row |
| `search_term` and the open search field | The same term and answer |
| `filter_selector_ids[]` (checked filter items) | The same sort key state |
| `lens` (view, zoom, list: the app's root choice) | The same view |

The shell reports scroll as `RoomScrolled{anchor_selector_id, anchor_fraction_milli}`; Rust keeps it with the room instance. `restore` is sent once, on the first `ready` after a pop; a reload never re-sends it. The **root lens** (Calendar's Day/Week, the Photos zoom, Money's last-used account, Reminders' smart list) also persists across launches in D3. A **cold start anchors every time view to Today**; a pop to a time view keeps its day.
