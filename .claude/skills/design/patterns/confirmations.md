# Confirmations and trash

- **Destructive** confirms through `ConfirmSheet`, never an alert or a confirmation dialog.

## Trash

**One rule in every app (#1185).** Every item can be moved to trash, restored and deleted forever, and every trash can be emptied. No app offers restore only, and none promises a destruction it cannot perform: the vault's shared verbs (`entity.trash`, `entity.restore`, `entity.purge`, `entity.empty_trash`) do all four for every kind. The kind registry holds, per kind, its trash noun and inverse (`crates/domain/src/kind.rs`). The words are the kit's (`strings/shared.rs`, `kit/trash.rs`); an app passes only its noun (item, note, person, task, document, photo, event, workout, transaction) and, where something goes with the record, the first sentence of the purge confirm.

- **Verb and line.** “Move to trash” for an ordinary item asks nothing. Undo and trash restore it. Keep the holder and [photo deletion](../../backup/custody.md) exceptions. Then the status line "{title} moved to trash" with Undo; a restore says "{title} restored" with Undo.
- **Entry.** "Trash", secondary "30 days, then erased", in the app's More sheet (in Photos, Collections' Utilities section). The page header is "Trash · {n}".
- **Row.** "Deleted {day date} · Erased {day date}", actions "Restore" and "Delete forever". Trash lists only what was trashed on its own: what went with a holder or an item comes back with it, never alone.
- **A holder's confirm names how many.** Trashing a notebook, folder, task list or account that holds items says the count, and one Restore brings everything back. A list and an album never take their members.

- **Confirms** (outlined, destructive). One row: "Delete this {noun} forever?" / "It leaves this vault for good. This cannot be undone." / "Delete forever". The whole trash: "Empty trash?" / "Everything in trash leaves this vault for good. This cannot be undone." / "Empty trash". An app may replace the first sentence with what goes with the record; the last is always "This cannot be undone."
- **Photos' trash is a grid.** A photograph is recognised by its thumbnail and picked many at a time, so Photos keeps its Trash as a shelf of thumbnails instead of the kit's list of rows. It is held to the same four verbs and the kit's words; "Empty trash" is the shared verb, and purges exactly what the member saw if something was trashed since.
- **A photo no backup device holds whole carries a warning (owner, 2026-11-23, #1209).** Before "Delete forever" on one photo, on a selection, and before "Empty trash" over photos, the confirm adds one amber line above its body: "This photo isn’t backed up yet. No backup device can bring it back." (a count form for several: "3 of these photos aren’t backed up yet. No backup device can bring them back."). The member can still delete, the button and the rest of the confirm are unchanged, and a photo that is backed up gets no line. "Backed up" here is the Backup screen's own test for Photos and files: every chunk of the original confirmed at a backup device. Boards: `TrashPhotosConfirm`, `TrashPhotosConfirmMany`, `TrashPhotosEmpty`.
- **A trashed record is gone from every surface**: the grid, Today, search, notifications. A repeating event or a holder is trashed whole. A followed record the member trashed stays trashed when the source sends it again.

[Tag exception](tags.md) · [Deletion and retention](../../backup/product.md#deletion-and-freeing-space) · [Action classes](../../change/reference/action-catalogue.md)
