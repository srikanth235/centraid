//! SETTINGS' OWN SENTENCES (#1173): the appearance choice, the section names and
//! the rows that open the Backup and recovery key pages. The backup line and the
//! recovery key's sentence are Backup's, read from there, not restated.

catalog! {
    plain settings_title = ("Settings", "Settings");
    plain settings_appearance = ("Appearance", "Appearance");
    plain settings_appearance_system = ("System", "System");
    plain settings_appearance_light = ("Light", "Light");
    plain settings_appearance_dark = ("Dark", "Dark");
    plain settings_launcher = ("App icon", "App icon");
    plain settings_launcher_mono = ("Mono", "Mono");
    plain settings_launcher_note = ("The icon on your Home Screen. Your phone tells you when it changes.", "The icon on your Home Screen. Your phone tells you when it changes.");
    plain settings_launcher_refused = ("Couldn’t save your app icon. Try again.", "Couldn’t save your app icon. Try again.");
    plain settings_appearance_note = ("System follows your phone.", "System follows your phone.");
    plain settings_units = ("Units", "Units");
    plain settings_units_phone = ("System", "System");
    plain settings_notifications = ("Notifications", "Notifications");
    plain settings_details = ("Show details on the lock screen", "Show details on the lock screen");
    plain settings_details_on = ("On", "On");
    plain settings_details_off = ("Off", "Off");
    plain settings_details_note = (
        "Off shows only that something is due. Locker is never shown.",
        "Off shows only that something is due. Locker is never shown."
    );
    plain settings_details_source = ("Centraid · now", "Centraid · now");
    plain settings_details_sample_task = ("Call the dentist", "Call the dentist");
    plain settings_details_sample_task_when = ("Tomorrow at {time} · Home", "Tomorrow at {time} · Home");
    plain settings_details_sample_event = ("Design review", "Design review");
    plain settings_details_sample_event_when = ("Today at {time} · Studio B", "Today at {time} · Studio B");
    plain settings_details_refused = ("Couldn’t save that. Try again.", "Couldn’t save that. Try again.");
    plain settings_locker = ("Locker", "Locker");
    plain settings_locker_lock = ("Lock Locker", "Lock Locker");
    plain settings_locker_lock_now = ("Immediately", "Immediately");
    plain settings_locker_lock_minute = ("After 1 minute", "After 1 minute");
    plain settings_locker_lock_note = (
        "Locker locks when you leave the app, and after 5 minutes without use. Revealed values hide when it locks.",
        "Locker locks when you leave the app, and after 5 minutes without use. Revealed values hide when it locks."
    );
    plain settings_locker_lock_note_minute = (
        "Locker locks 1 minute after you leave the app, and after 5 minutes without use. Revealed values hide as you leave.",
        "Locker locks 1 minute after you leave the app, and after 5 minutes without use. Revealed values hide as you leave."
    );
    plain settings_apps_section = ("Apps", "Apps");
    plain settings_apps = ("Connected apps", "Connected apps");
    plain settings_restore = ("Restore from a backup", "Restore from a backup");
    plain settings_locker_lock_refused = ("Couldn’t save your Locker setting. Try again.", "Couldn’t save your Locker setting. Try again.");
    plain settings_units_refused = ("Couldn’t save your units. Try again.", "Couldn’t save your units. Try again.");
    plain settings_appearance_refused = ("Couldn’t save your appearance. Try again.", "Couldn’t save your appearance. Try again.");
    plain settings_units_metric = ("Metric", "Metric");
    plain settings_units_imperial = ("Imperial", "Imperial");
    plain settings_units_note = ("Distances, weights and temperatures. System follows your region.", "Distances, weights and temperatures. System follows your region.");
    plain settings_recovery_unsaved = ("Save a copy of your recovery key. Without it, losing this phone can lose your vault.", "Save a copy of your recovery key. Without it, losing this phone can lose your vault.");
    plain settings_export = ("Export everything", "Export everything");
    plain settings_export_title = ("Export everything", "Export everything");
    plain settings_export_lede = (
        "One zip file, with a folder for each app. Locker isn’t in it. Export it from Locker.",
        "One zip file, with a folder for each app. Locker isn’t in it. Export it from Locker."
    );
    plain settings_export_action = ("Export", "Export");
    plain settings_backup = ("Backup", "Backup");
    plain settings_recovery_key = ("Recovery key", "Recovery key");
    plain settings_show_recovery_key = ("Show recovery key", "Show recovery key");
    plain settings_about = ("About", "About");
    plain settings_version = ("Version", "Version");
}
