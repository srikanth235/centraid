# Native renderers and canvases

[App plane](../app-plane.md) · [Tasks](../SKILL.md)

## Native by construction

What moves into Rust is **which blocks a screen holds, in what order, with what data**. How a block looks and behaves is native code written once per platform from its own components. No web view, no cross-platform toolkit.

1. **Blocks state meaning, never layout.** "A row with a destructive action", "a choice of one from three", "a form with a repeatable child", "a medium widget wearing the checklist face". Meaning includes a size class (small, medium, large), a face and a state: how much of the board an app is owed and what shape its content takes. Never a colour, a position or a size in points or dp; the six columns, the gap and the radii are `design/tokens.toml`'s (`widget*` geometry), and the shell packs nothing Rust did not row.
2. **Chrome is the platform's; content is the kit's** ([behaviour § Controls](../../design/patterns/controls.md)).

| Meaning | iOS | Android | Drawn by |
| --- | --- | --- | --- |
| Navigation bar, back, title, trailing verb | `NavigationStack`, edge swipe | Top app bar, predictive back | Platform |
| App band, round keys, search field | Tab bar and floating controls, Liquid Glass | Navigation bar and floating controls, native look | Platform |
| Sheet grabber and detents | `.sheet` detents | M3 modal bottom sheet | Platform; content is the kit's `OptionSheet` |
| "…" menu, row long-press menu | `Menu`, `contextMenu` | `DropdownMenu` | Platform; Rust supplies rows and words |
| Row swipe to trash | `swipeActions` | Swipe to dismiss | Platform gesture, kit row |
| Date and time | `DatePicker` | M3 date and time pickers | Platform |
| One thing to do, secondary verb, link | `KitInkButton`, `KitOutlineButton`, `KitLink` | `InkButton`, `OutlineButton`, `KitLink` | Kit |
| Two to four views, filter chips | `KitSegmented`, `KitChip` | `KitSegmented`, `KitChip` | Kit |
| Destructive confirm | `ConfirmSheet` | `ConfirmSheet` | Kit, never an alert |
| Loading, empty, failure | `ReadStateView` | `ReadStateView` | Kit |
| Text entry | The shared text field | The shared text field | Kit |

Each platform keeps its own type scale, its haptics as `behaviour.md` rules them, and its accessibility roles. Values come only from the generated tokens.

3. **No lowest common denominator.** A block that cannot feel right on one platform grows a platform variant, or the screen becomes a canvas. Never a per-app native screen; a new canvas only by owner ruling (the fifth, `photo_crop`, by the ruling of 2026-12-01).
4. **Hand-written native, outside the spec:** the five canvases; widgets, the share extension and the Android receiver; system pickers (photos, files, contacts permission); notifications and their actions; the Locker wall's biometric prompt.
5. **Proof:** each block is built to its part board and, where Android draws differently, its Android board; the board is the visual reference and no screenshot is committed; iOS simulator screenshots at the hand-offs.

## The five canvases

A canvas is a `RoomBlock` arm that owns the room's scrolling area. At most one per room; blocks before it pin above, blocks after it pin below. A canvas takes finished words, never raw numbers to format, and sends `RoomCanvasEvent` (its own `selector_id` plus a typed payload) or `RoomTap`. A screen a block cannot draw well becomes one of these five or the block grows; a sixth needs an owner ruling.

| Canvas | Takes | Draws | Events back | Boundary |
| --- | --- | --- | --- | --- |
| `calendar_grid` | `view` (day, week, month, list, year), `anchor_day`, `days[]` each with `items[]` (event, task or person date: `time_label`, `all_day`, minutes, `done`, `overdue`, `tentative`), `now_minute`, step and Today selectors | The time grid of the view, the now line, dated reminders inline | `calendar_day` (pick), `calendar_create` (a long press in Month asks Rust to suggest the time for the date, while Day and Week preserve the selected hour or all-day lane), taps on items and keys | The view picker and stepper are blocks around it; no drag-to-move in v0 |
| `photo_grid` | `zoom` (years, months, all; unspecified on album, place and viewer grids, which draw no zoom pill), `library` (the Library: runs oldest first, the newest at the foot, opens scrolled to the foot and pages older photos in as it scrolls up, scrolls under the header), `scrubber` (`total` and `a11y_label` of the trailing-edge scroll indicator; a drag is `photo_scrub` with `position`, the photos between the newest and the place, and the core loads through it), `sections[]` (`heading` the month or year at Months and Years and empty at All, `date` what the header's subtitle reads while the run is under it) of `tiles[]` (`thumb.ref`, `starred`, `selected`; every tile draws as an equal square, the zoom only changes the column count: 4, 5 and 7), `next_page_selector_id`, optional `viewer` (`slideshow` wraps to the first photo and advances every `slideshow_interval_ms` milliseconds, `toolbar[]` verbs with `on`, drawn as the first alone in a circle, the ones between in one pill, the last alone in a circle; "…" `menu`, which holds Archive; `info` (the `caption` field, `when_line` with its `adjust` action, `file_name`, `camera`: `model`, `format`, `lens`, `size_line`, `exposure[]`) and `details[]` (the place card, albums, tags, links) for the inline details panel; and `title`, `subtitle`, `close_selector_id` for the viewer's own bar) | The square grid and the scroll indicator on the Library root (canvas selectors `photo-grid-zoom`, `photo-grid-scrub`), the count and the date as the header's subtitle, the sort key, whose popover holds the Show choice (All photos, Starred); the viewer (its own bar of a back chevron, the day over time · place in one centred glass capsule, and menu in place of the system bar; paging by swipe and the strip, pinch zoom, the three-group glass toolbar, the details inline under the photo, slideshow) | `photo_zoom`, `photo_page`, taps; selection through `RoomTap` | Only library photos (`parent_id IS NULL`); Places is cover cards, not a map |
| `note_editor` | `title`, `body` (Markdown text), `rich[]` (the body as `prose.rich` lines, links resolved through the note's mentions), `rev`, `base_revision_id`, `autosave`, `suggest` (`[[`/`@` candidates), `assets[]`, `read_only`, `focused` (a new, empty note) | The body drawn from `rich` until the member taps into it, then the Markdown text to edit; its formatting accessory and inline attachments | `note_edit` (text, `seq`), `note_trigger`, taps on suggestions, chips and checkboxes (a checkbox flips its line and saves) | Autosave is Rust's; the body is plain text the vault stores, nothing native keeps a second copy |
| `chart` | `series[]` (`mark` line, bar, area or point; `points[]` with finished `x_label`/`y_label`, optional `y_low`/`y_high`), `x_ticks`, `y_ticks`, `rules[]`, `summary` (a11y), `readout_point_id`, `bare` (no card; the page scrolls as a whole around the chart: Health's metric) | One mark set shared by Money's charts and Health's trends | `chart_scrub` (a point id) | Every label is finished by Rust; the canvas keeps no unit or currency logic |
| `photo_crop` | `photo` (thumb), `aspect_milli` of the turned frame, `quarters`, `flip_horizontal`, the crop `crop_x/y/w/h_milli` (thousandths of the turned frame), `straighten` (−15 to 15), finished `hint` and `straighten_label` | The turned, flipped photo; a crop frame that keeps its shape, moved by a drag and resized by a pinch, dimming outside it; a straighten slider | `photo_crop` (the frame and the tilt, once per gesture); Rust keeps the frame inside the photo | PhotoEditor on iOS and Android |
