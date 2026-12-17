# Notifications

[App plane](../app-plane.md) · [Tasks](../SKILL.md)

## Notifications

One scheduler in core ([`crates/core/src/notify`](../../../../crates/core/src/notify)) reads the vault's alert index (`reminder` ⋈ its owner minus `snooze`, kept by `centraid_vault::alerts`) and registers OS notifications. It pushes the whole desired set as `Event.notify` (`ScheduleNotifications`, `retain_delivered`); a shell applies it and answers with `NotifyRequest` (`launched`, `scheduled`, `presses`, `ask_permission`). A commit touching `reminder`, `snooze`, a due or start, or an item's trash reschedules.

| Rule | Detail |
| --- | --- |
| Targets | `reminder_target`: `event`, `task`, `person` (a `person_date`), `locker_item` (a dated field) |
| Done | **Only on a task alert**: `task.complete`. On an event, a birthday or a Locker expiry "Done" would read as cancelling or deleting, so those offer Snooze plus the OS's own dismiss, which writes nothing |
| Snooze | **Every alert**: `alert.snooze` with `until` one hour on. One mechanism, one `snooze` row per alert target (the same `(entity, date, field)` identity as `reminder`) |
| Clearing a snooze | In the vault: a task's due, lead or rule edit and finishing it; an event's time edit; a date or field edit |
| Locker copy | Masked: "An item in Locker expires soon". It names no item and no field |
| Imported dates | Silent until the member asks: a follower never writes a `reminder` row (N20) |
| Trash and purge | **Cancel the pending notification and remove the already-delivered banner** (`removeDeliveredNotifications`; `NotificationManager.cancel`) |
| Widgets | Core publishes a `widget.snapshots` change after refreshing or invalidating the snapshots (D6). Both shells reload them on that signal. Android also reloads on a shelf change. |
| Platform limit | The scheduler registers the soonest alerts that fit the platform's pending cap and refills on every commit and launch. When more are due than fit, the last slot is "Reminders paused", sounding with the last alert held; opening Centraid refills the cap |
| Payload | `centraid://open/<kind>/<id>`, plus action ids `done` and `snooze`; categories per `reminder_target` kind. No `Route` in any payload (D4) |
