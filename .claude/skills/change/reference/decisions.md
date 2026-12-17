# Cross-layer decisions

[App plane](../app-plane.md) · [Tasks](../SKILL.md)

## Vault facts this plane relies on

- **Stars and archives are columns** of `entity` (`starred_at`, `archived_at`), never edges. Setting one stamps neither `updated_at` nor a revision. Star is the one mark of importance, in Notes too.
- **One home column:** `entity.parent_id`, with `home_shape` saying which kind may sit in which. Albums and lists are edges (`contains`), because an item can be in several.
- **A capture is homed in its item.** A photo or document captured inside a payment, event, workout, note, task or person takes it as its `parent_id`; never inside a Locker item (its capture is a sealed field) or a reading. It goes to the trash with the item and comes back with it.
- **Library reads filter `parent_id IS NULL`:** every Photos read (library, videos, scans, places, search scopes) and Docs' top level. Attaching an existing library photo stays an `attached` edge. Moving a capture to the top level or into a folder promotes it.
- **Trash lists show only `trashed_by IS NULL`.** A capture is never listed alone.
- **A currency change** is `account.edit`; its Undo is the inverse `account.edit`, and restoring an earlier version that changes the currency goes through the same rescale. A relabel is refused if a figure would lose a fraction.
- **Merges** (`person.merge`, `concept.merge`, `place.merge`) re-point `entity.parent_id` from loser to winner before purging the loser.

## Calls made here

Check the relevant [owner ruling](../../product/SKILL.md) before changing a decision. Keep this page and the affected wire fields in agreement.

| Call | Choice |
| --- | --- |
| Action verb list | [Classification and exceptions](action-catalogue.md) separate member intent from commands called only by core services |
| Chat verbs | Each action maps to at most one model verb through its [catalogue declaration](chat.md) |
| Target set size | `ids[]` of 1–500, atomic |
| Here scopes | Five (`Home`, `Member`, `Account`, `Day`, `Person`), where the plan names three; `Member`/`Person` add an edge in the same commit |
| Composite actions | A row may list `with:` follow-up commands of the same commit; Undo inverts all |
| Page size | 50, at most 200; reload re-reads up to 500 loaded rows |
| Snooze length | One hour, as today |
| Locker items on a timeline | Not a section; they show in `linked` |
| Photos and Docs sections of a timeline | Library only (`parent_id IS NULL`) |
| Timeline headings | No counts |
| Places | Named-place cover cards; no map |
| Calendar | No drag to move an event in v0 |
| Events from the shell | `RoomEvent` carries only member events (a sheet or stage the member swiped away with no back key of its own sends `dismissed`, and the room closes as its back would); appeared, left, timers, data changes and effect results stay on the envelope's `ScreenEvent` |
| `account.remember_layout`, `thread.settle_proposal`, `locker.counts` | System: called by the import flow, the assistant's turn and reads |
| Room selectors | A caller-chosen stable label (`row/<id>`, `back`, `filter/clear`), claimed once per room; a snapshot prints it as `#label` |
| Room events a screen owns | A `Handler::Tag` (the screen's own), a field's change, a canvas event; local state (search, selection, filters, lens, scroll) is the runtime's |
| Undo from a room | [Room host](../../../../crates/screens/src/room/host.rs) builds a paired inverse or uses `history.restore_many` with captured revisions for Restore. Offer Undo on the status line when reversible. |
| Settings keys | Appearance, units and details are core-owned device keys (`settings.*`, `{"v":1,"value":…}`); the shell reads `settings.appearance` at launch through `DeviceRequest` |
| Notifications, ids and window | `alert\|<reminder id>\|<fire key>`; a delivered banner stays 2 days past its moment (`alerts::KEEP_PAST_MS`) unless its item is trashed, purged, finished or moved, then it is named in `cancel_delivered_ids` |
| Notification presses | `Done` runs `task.complete`; `Snooze` runs `alert.snooze` an hour from the press, and a press whose snooze is already over is `EXPIRED`; each press is run once per its id (`notify.applied`) |
| Backup | Not a room: the band's Backup tab, Home's status line and Settings' Backup row open the native `backup.home` screen (`shell::open_backup`, `backup::routes::home()`), main's Backup page; "Add backup device" there opens `pair.laptop` |
| Share-in `.ics` and Money `.csv` | `.ics` drains into `event.propose` (`inbox.rs`); Money `.csv` stays in the inbox because Money's column mapping needs its account and column layout |
| Chat kinds | Two tables: `KINDS` says what a vault entity kind owes a member ([kind registry](kinds.md)), and `chat::KINDS` says what the model may call things and which fields a question can name ([chat.rs](../../../../crates/domain/src/chat.rs)). A `Say` names chat kinds, so `budget`, `rule` and `daily figure`, which are tables and not entities, are sayable |
| Qualifiers | `flag.set` and `flag.clear` are two actions each (`starred`, `archived`); `account.edit/currency`, `txn.add/csv`, `event.propose/ics`, `edge.add/contains`, `edge.remove/contains`, `task.edit/reschedule` and `person.edit/cadence` tell a second intent of one command apart |
| `Restore` | `history.restore_many` is a system command, not an action. The core uses it to restore the `(entity_id, seq)` pairs returned by an action's `Restore` inverse; `history.restore_version` is the member action for restoring one earlier version |
| `follow.stop`, `thread.clear` | `outlined`: no Undo exists (a stopped follow is the follow service's to resume) |
