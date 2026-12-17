# Rooms and slots

[App plane](../app-plane.md) · [Tasks](../SKILL.md)

## The nine rooms

A `Room` is one of nine kinds (`RoomKind`, as named in [behaviour](../../design/patterns/navigation.md#rooms)). The room owns the header, back, search, the empty/loading/failed states, the status line, selection and the gutter. Fields: `kind`, `key` (the screen's stable identity for keep-my-place and snapshots; never shown, never routed on), `header`, `band`, `state` (`loading | ready | failed`), `status_line`, `search`, `selection`, `restore`, `secure`.

| Room | Holds | Slots it draws |
| --- | --- | --- |
| `HOME` | The vault lockup (`header.lockup`: mark, name, one status line with its one verb), one round Settings key, one `widgets` block | `band` (Home, Chat, Backup), `search` |
| `APP_PLACE` | An app root: title, `subtitle`, at most two `keys` (the sort key via `header.filter`, a filled `+` or Select), blocks or a canvas | `band` (two to four tabs, then More; Photos has no More), `search`, `selection` |
| `PUSHED_PAGE` | A drilled page: `back` to the named parent, at most one trailing key (a "…" `menu` counts) | `search` in a list page |
| `EDITOR` | Full screen, `form` or `note_editor`; band hidden | `status_line` hosted inside |
| `SHEET` | One `confirm`, `menu` or `form` | `status_line` hosted inside |
| `SYSTEM_PLACE` | Settings, Welcome and Connect. [Backup](../../backup/screens.md) opens via a shell effect | `band` on a root; `back` on a sub-page |
| `CHAT` | Chat's conversation (`chat`, `chat/{id}`): a `chat_thread` block; header keys `key/threads` (`LEADING`) and `key/new`, and a saved chat's `header.title_menu`; no back | `band` is the shell's, not the room's |
| `DRAWER` | Chat's list of chats (`chat/threads`, `chat/threads/from/{id}`), drawn over the current `CHAT`: search, New chat, the chats by date, Chat settings | `search` |
| `STAGE` | Full-bleed media: a `photo_grid` viewer's slideshow or a video; no header or band; a swipe down closes | None; the shell draws one close key |

`secure` is set on every room that draws a Locker value: the shell shields capture and keeps keyboard and clipboard learning off.

## Room slots (not in the block list)

| Slot | Fields and meaning |
| --- | --- |
| `header` | `title`, `subtitle` (scope line; `subtitle_clear_selector_id` shows ✕ when the scope can be cleared), `back` (`label` of the named parent, computed by Rust), `keys[]` (`RoomKey`: `role` `ADD`/`TOOL`/`MENU`/`VERB`, `icon`, `label`, optional `menu`), `filter`, `lockup` (Home only: `initial`, `hue_key`, and the status line as `status`, `status_tone`, `status_verb`, `status_selector_id`) |
| `filter` (`RoomFilterMenu`) | The sort key: `menu` (Select, the Filter item marked `opens_filters`, then the sort, then any view choice; no sections means the sort key opens the sheet itself), `filters` (the Filter sheet, one checked section per filter, "Clear filters" first while one is on; `Frame::filter` takes them apart from the menu, `frame::split_filters` cuts them off a built menu), `filtering` (draws the sort key solid), `clear_selector_id`, `chip` (the active filters as one chip under the title, its remove the clear) |
| `band` | `tabs[]` (`label`, `icon`, `selected`), `home_selector_id`, `search_selector_id`, `more` (a `menu` ordered: following, import and export, Trash) |
| `status_line` | `sentence`, `action_label` (Undo, or empty), `refused`. One line, never a toast |
| `search` | `open`, `term`, `placeholder`, `corrected` ("Including results for …"), `containers[]` (rows for a matched notebook, album, list, folder), `feedback`, `scope_label`, `recent[]` (ten device-only terms, never Locker), `ask` (the Ask row; absent in Locker) |
| `selection` | `on`, `label` ("3 selected"), `count`, `done_selector_id`, `actions[]` (the verbs valid for the whole target set), `more` (the "…" menu beside Done: Select all) |
| `restore` | Keep-my-place state ([gestures](gestures.md)) |
