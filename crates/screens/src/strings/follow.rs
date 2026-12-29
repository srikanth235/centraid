//! What a More sheet says about connecting a phone store (app-plane §16): one row to connect it, one
//! naming a connected store that opens its page (what the vault holds from it, when it was last read,
//! and where it is disconnected), and the state when the phone said no. A store has one name, `store_*`, everywhere:
//! the phone app's own name with the phone's in front, so it is not taken for Centraid's own app.

catalog! {
    plain location = ("Location", "Location");
    plain location_connect = ("Connect location", "Connect location");
    plain location_disconnect = ("Disconnect location", "Disconnect location");
    plain location_saved = ("Location when saved", "Location when saved");
    plain location_open = ("Open in Maps", "Open in Maps");
    plain location_remove = ("Remove location", "Remove location");
    plain location_remove_sure = ("Remove this location?", "Remove this location?");
    plain location_gone = ("Location removed", "Location removed");
    plain location_accuracy = ("Approximate location when you saved this item.", "Approximate location when you saved this item.");
    plain location_for = ("Save your approximate location with new notes, scans, photos you take here, expenses, workouts and interactions as you record them.", "Save your approximate location with new notes, scans, photos you take here, expenses, workouts and interactions as you record them.");
    plain location_scope = ("Only while Centraid is open. If your phone has no location, your item still saves. Imported items and later edits stay as they are.", "Only while Centraid is open. If your phone has no location, your item still saves. Imported items and later edits stay as they are.");
    plain location_kept = ("Disconnecting leaves saved locations on your items. Remove a location from the item itself.", "Disconnecting leaves saved locations on your items. Remove a location from the item itself.");
    plain location_disabled = ("Location access is off", "Location access is off");
    plain location_unavailable = ("Location is off on this phone", "Location is off on this phone");
    plain location_device = ("Couldn’t save this choice. Try again.", "Couldn’t save this choice. Try again.");
    plain location_map_error = ("Couldn’t open the map.", "Couldn’t open the map.");

    plain connection_details = ("Connection details", "Connection details");
    plain follow_row = ("Connect {store}", "Connect {store}");
    plain calendar_meta = (
        "Events load as you browse dates. Changes on your phone come in. Nothing is sent back.",
        "Events load as you browse dates. Changes on your phone come in. Nothing is sent back."
    );
    plain follow_meta = (
        "Changes on your phone come in. Nothing is sent back.",
        "Changes on your phone come in. Nothing is sent back."
    );
    plain bring_in = ("Bring in {source}.", "Bring in {source}.");
    plain bring_in_folder = ("Bring in a folder.", "Bring in a folder.");
    plain bring_in_body = ("Once connected, new and changed {items} come in. Nothing is sent back.", "Once connected, new and changed {items} come in. Nothing is sent back.");
    plain connect = ("Connect", "Connect");
    plain connected = ("Connected", "Connected");
    plain partly_connected = ("Partly connected", "Partly connected");
    plain not_connected = ("Not connected", "Not connected");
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
    plain files_off_row = ("Folder access is off", "Folder access is off");
    plain open_settings_row = ("Open Settings", "Open Settings");
    plain unavailable_row = ("{store} isn’t on this phone", "{store} isn’t on this phone");
    plain files_unavailable_row = ("Can’t read folders right now", "Can’t read folders right now");
    plain restricted_row = ("Your phone doesn’t allow {store}", "Your phone doesn’t allow {store}");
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
    plain contacts_limited = (
        "Only selected contacts can update from your phone. Other contacts stay saved here.",
        "Only selected contacts can update from your phone. Other contacts stay saved here."
    );
    plain contacts_incomplete = (
        "Some contacts couldn’t be checked. Previously saved contacts are still here.",
        "Some contacts couldn’t be checked. Previously saved contacts are still here."
    );

    plain store_contacts = ("iPhone Contacts", "iPhone Contacts");
    plain store_contacts_android = ("Phone Contacts", "Phone Contacts");
    plain stop_folder_fallback = ("this folder", "this folder");
    plain folder_fallback = ("Folder", "Folder");
    plain store_calendar = ("iPhone Calendar", "iPhone Calendar");
    plain store_calendar_android = ("Phone Calendar", "Phone Calendar");
    plain store_reminders = ("iPhone Reminders", "iPhone Reminders");
    plain store_health = ("Apple Health", "Apple Health");
    plain store_health_connect = ("Health Connect", "Health Connect");
    plain store_camera_roll = ("iPhone Photos", "iPhone Photos");
    plain store_camera_roll_android = ("Phone Photos", "Phone Photos");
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
