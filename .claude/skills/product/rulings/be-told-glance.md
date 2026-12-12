# Time and local notifications

- A date-only task remains a date; do not invent a time or shift a statement's printed day when the member travels. Civil time belongs to the member's zone, not the machine running a test.
- Imported birthdays are silent until the member asks. Permission to read a contact is not consent to notify about it.
- Snooze is meaningful for every alert. Done is task completion; on an event, birthday or expiry it would misleadingly mean cancel/delete, so those retain Snooze and the system's dismiss.
- Local notifications cannot execute formatting code when they sound. Day words must be computed relative to the planned firing day, not the day the notification is scheduled, or “Tomorrow” goes stale. The [notification scheduler](../../../../crates/core/src/notify/scheduler.rs) owns reconciliation.
- A dated Locker field can alert only with masked words: the lock screen must not name an item or secret. Opening the notification goes behind the wall.
