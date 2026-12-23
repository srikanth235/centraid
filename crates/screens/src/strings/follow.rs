//! What a More sheet says about connecting a phone store (app-plane §16): one row to connect it, one
//! naming a connected store that opens its page (what the vault holds from it, when it was last read,
//! and where it is disconnected), and the state when the phone said no. A store's own noun is `store_*`, the phone
//! app's own name.

catalog! {
    plain connection_details = ("Connection details", "Connection details");
    plain follow_row = ("Connect {store}", "Connect {store}");
    plain follow_meta = (
        "Changes on your phone come in. Nothing is sent back.",
        "Changes on your phone come in. Nothing is sent back."
    );
    plain connect_meta = ("Brings in {items}. Nothing is sent back.", "Brings in {items}. Nothing is sent back.");
    plain connect_meta_health_connect = (
        "Brings in readings from Health Connect. Nothing is sent back.",
        "Brings in readings from Health Connect. Nothing is sent back."
    );
    plain bring_in = ("Bring in {source}.", "Bring in {source}.");
    plain bring_in_folder = ("Bring in a folder.", "Bring in a folder.");
    plain bring_in_body = ("Once connected, new and changed {items} come in. Nothing is sent back.", "Once connected, new and changed {items} come in. Nothing is sent back.");
    plain connect = ("Connect", "Connect");
    plain connected = ("Connected", "Connected");
    plain last_read = ("Last read", "Last read");
    plain held_photos = ("Photos", "Photos");
    plain held_videos = ("Videos", "Videos");
    plain held_scans = ("Scans", "Scans");
    plain held_contacts = ("Contacts", "Contacts");
    plain held_events = ("Events", "Events");
    plain held_calendars = ("Calendars", "Calendars");
    plain held_reminders = ("Reminders", "Reminders");
    plain held_lists = ("Lists", "Lists");
    plain held_workouts = ("Workouts", "Workouts");
    plain following_meta = ("Changes on your phone come in.", "Changes on your phone come in.");
    plain stop_row = ("Disconnect {store}", "Disconnect {store}");
    plain stopped_status = ("{store} disconnected. What’s here stays.", "{store} disconnected. What’s here stays.");
    plain stop_title = ("Disconnect {store}?", "Disconnect {store}?");
    plain stop_body = (
        "What’s here stays. New changes won’t come in.",
        "What’s here stays. New changes won’t come in."
    );
    plain stop_folder_body = ("Docs stops reading {store} on this phone. The documents already here stay.", "Docs stops reading {store} on this phone. The documents already here stay.");
    plain stop_confirm = ("Disconnect", "Disconnect");
    plain off_row = ("{store} is off", "{store} is off");
    plain open_settings_row = ("Open Settings", "Open Settings");
    plain unavailable_row = ("{store} isn’t on this phone", "{store} isn’t on this phone");
    plain restricted_row = ("Your phone doesn’t allow {store}", "Your phone doesn’t allow {store}");
    plain follow_files_row = ("Choose a folder", "Choose a folder");
    plain following_files_row = ("Connected folders", "Connected folders");
    plain asking_status = ("Waiting for your phone.", "Waiting for your phone.");

    plain doubted_status = (
        "Far fewer items than before in {source}, so nothing was removed.",
        "Far fewer items than before in {source}, so nothing was removed."
    );
    plain incomplete_status = (
        "Only part of {source} was readable, so this shows what was read.",
        "Only part of {source} was readable, so this shows what was read."
    );

    plain phone_unchecked = ("Couldn’t check your phone’s contacts for changes.", "Couldn’t check your phone’s contacts for changes.");

    plain store_contacts = ("Contacts", "Contacts");
    plain stop_folder_fallback = ("this folder", "this folder");
    plain folder_fallback = ("Folder", "Folder");
    plain store_calendar = ("Calendar", "Calendar");
    plain store_reminders = ("Reminders", "Reminders");
    plain store_health = ("Apple Health", "Apple Health");
    plain store_health_connect = ("Health Connect", "Health Connect");
    plain store_camera_roll = ("Photos", "Photos");
    plain store_files = ("Folders", "Folders");

    plain source_contacts = ("your phone’s contacts", "your phone’s contacts");
    plain source_calendar = ("your phone’s calendars", "your phone’s calendars");
    plain source_reminders = ("your phone’s reminders", "your phone’s reminders");
    plain source_health = ("your phone’s health data", "your phone’s health data");
    plain source_camera_roll = ("your phone’s photos", "your phone’s photos");
    plain source_files = ("the folder", "the folder");
    plain items_contacts = ("contacts", "contacts");
    plain items_calendar = ("events", "events");
    plain items_reminders = ("reminders", "reminders");
    plain items_health = ("readings", "readings");
    plain items_camera_roll = ("photos", "photos");
    plain items_files = ("files", "files");
}
