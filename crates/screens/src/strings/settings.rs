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
    plain settings_launcher_refused = ("Couldn't save your app icon. Try again.", "Couldn't save your app icon. Try again.");
    plain settings_appearance_note = ("System follows your phone. Text follows your phone's text size.", "System follows your phone. Text follows your phone's text size.");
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
    plain settings_details_sample_task_when = ("Tomorrow at 09:00 · Home", "Tomorrow at 09:00 · Home");
    plain settings_details_sample_event = ("Design review", "Design review");
    plain settings_details_sample_event_when = ("Today at 14:00 · Studio B", "Today at 14:00 · Studio B");
    plain settings_details_refused = ("Couldn't save that. Try again.", "Couldn't save that. Try again.");
    plain settings_locker = ("Locker", "Locker");
    plain settings_locker_lock = ("Lock Locker when I leave", "Lock Locker when I leave");
    plain settings_locker_lock_now = ("Immediately", "Immediately");
    plain settings_locker_lock_minute = ("After 1 minute", "After 1 minute");
    plain settings_locker_lock_note = ("Revealed values hide at once. Locker also locks after 5 idle minutes.", "Revealed values hide at once. Locker also locks after 5 idle minutes.");
    plain settings_locker_lock_refused = ("Couldn't save your Locker setting. Try again.", "Couldn't save your Locker setting. Try again.");
    plain settings_units_refused = ("Couldn't save your units. Try again.", "Couldn't save your units. Try again.");
    plain settings_rule_refused = ("Couldn't save your download settings. Try again.", "Couldn't save your download settings. Try again.");
    plain settings_appearance_refused = ("Couldn't save your appearance. Try again.", "Couldn't save your appearance. Try again.");
    plain settings_units_metric = ("Metric", "Metric");
    plain settings_units_imperial = ("Imperial", "Imperial");
    plain settings_units_note = ("Distances, weights and temperatures. System follows your region.", "Distances, weights and temperatures. System follows your region.");
    plain settings_download_settings = ("Download settings", "Download settings");
    plain settings_downloads = ("Downloads", "Downloads");
    plain settings_downloads_note = (
        "Set per phone, not per vault; photo previews download on any network.",
        "Set per phone, not per vault; photo previews download on any network."
    );
    plain settings_downloads_refused = ("Couldn't save that. Try again.", "Couldn't save that. Try again.");
    plain settings_recovery_only_here = (
        "Your recovery key is only on this phone. Save a copy.",
        "Your recovery key is only on this phone. Save a copy."
    );
    plain settings_export = ("Export everything", "Export everything");
    plain settings_export_title = ("Export everything", "Export everything");
    plain settings_export_lede = (
        "One archive, a folder per app. Locker exports on its own.",
        "One archive, a folder per app. Locker exports on its own."
    );
    plain settings_export_all = ("Everything on this phone", "Everything on this phone");
    plain settings_export_all_value = ("8 apps; Locker exports on its own", "8 apps; Locker exports on its own");
    plain settings_backup = ("Backup", "Backup");
    plain settings_recovery_key = ("Recovery key", "Recovery key");
    plain settings_show_recovery_key = ("Show recovery key", "Show recovery key");
    plain settings_about = ("About", "About");
    plain settings_version = ("Version", "Version");
}
