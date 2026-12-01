//! THE ROOM PLANE'S OWN SENTENCES: what the status line says after an action, and what a
//! notification says (app-plane §9). Settings and Backup keep their own files.

catalog! {
    plain act_trashed = ("Moved to trash", "Moved to trash");
    plain act_restored = ("Restored", "Restored");
    plain act_done = ("Done", "Done");
    plain act_undone = ("Undone", "Undone");
    plain act_refused = ("That didn't work. Try again.", "That didn't work. Try again.");
    plain act_changed_since = ("This can no longer be undone: it has changed since.", "This can no longer be undone: it has changed since.");
    plain notify_snooze = ("Snooze", "Snooze");
    plain notify_done = ("Done", "Done");
    plain notify_channel = ("Reminders and events", "Reminders and events");
    plain notify_backup_channel = ("Backup warnings", "Backup warnings");
    plain notify_locker_title = ("An item in Locker expires soon", "An item in Locker expires soon");
    plain notify_event_body = ("Starts {when}", "Starts {when}");
    plain notify_task_body = ("Due {when}", "Due {when}");
    plain notify_untitled = ("Untitled", "Untitled");
    plain notify_private_event = ("An event is coming up", "An event is coming up");
    plain notify_private_task = ("A reminder is due", "A reminder is due");
    plain notify_private_date = ("A date is coming up", "A date is coming up");
    plain notify_private_body = ("Open Centraid to see it.", "Open Centraid to see it.");
    plain notify_birthday = ("Birthday", "Birthday");
    plain notify_anniversary = ("Anniversary", "Anniversary");
    plain notify_date = ("Date", "Date");
    plain widget_today = ("Today", "Today");
    plain widget_open_centraid = ("Open Centraid", "Open Centraid");
    plain open_day_prompt = ("Open Centraid to see your day.", "Open Centraid to see your day.");
    plain whats_next_intent_title = ("What's next", "What's next");
    plain widget_up_next_description = ("Today's events and reminders.", "Today's events and reminders.");
    plain widget_reminders_description = ("Today's reminders.", "Today's reminders.");
    plain widget_health_description = ("Today's steps, sleep and activity.", "Today's steps, sleep and activity.");
    plain widget_nothing = ("Nothing today", "Nothing today");
    plain widget_up_next = ("Up next", "Up next");
    plain widget_nothing_else = ("Nothing else today", "Nothing else today");
    plain widget_tomorrow = ("Tomorrow", "Tomorrow");
    plain widget_stale = ("Open Centraid to update.", "Open Centraid to update.");
    counted widget_events = ("{n} event", "{n} events");
    counted widget_tasks = ("{n} task", "{n} tasks");
    plain home_title = ("Centraid", "Centraid");
    plain home_people_tile = ("People", "People");
    plain home_money_tile = ("Money", "Money");
    plain home_calendar_tile = ("Calendar", "Calendar");
    plain home_reminders_tile = ("Reminders", "Reminders");
    plain home_notes_tile = ("Notes", "Notes");
    plain home_docs_tile = ("Docs", "Docs");
    plain home_photos_tile = ("Photos", "Photos");
    plain home_health_tile = ("Health", "Health");
    plain home_locker_tile = ("Locker", "Locker");
    plain home_settings_tile = ("Settings", "Settings");
    plain home_backup_tile = ("Backup", "Backup");
    plain home_placeholder_title = ("Coming in this release", "Coming in this release");
    plain home_placeholder_body = ("This app's room lands next.", "This app's room lands next.");
    plain home_chat_title = ("Chat", "Chat");
    plain home_chat_body = ("Ask about anything in this vault.", "Ask about anything in this vault.");
    plain backup_not_ready = ("Backup isn't ready yet.", "Backup isn't ready yet.");
}
