//! The sentences of the backup's line and its screen (#1135, lane H2): "Backed up
//! 2 minutes ago", what waits and why, the gateways' last word, the controls'
//! labels and what the last act did. A thing is "backed up" only once a gateway
//! acknowledged it and the phone recorded that (#1080): no sentence here says
//! more than that.
//!
//! The byte figures and the per-app rows (#1144) are here too: "All 5.0 GB from
//! 8 apps is backed up.", "312 notes · 38 MB", "Holds 5.1 GB". A count in them
//! is `{count}`, filled with the grouped number, so `{n}` only picks the form.

catalog! {
    plain backup_add_destination = ("Add backup device", "Add backup device");
    plain backup_ago_day = ("1 day ago", "1 day ago");
    plain backup_ago_days = ("{n} days ago", "{n} days ago");
    plain backup_ago_hour = ("1 hour ago", "1 hour ago");
    plain backup_ago_hours = ("{n} hours ago", "{n} hours ago");
    plain backup_ago_minute = ("1 minute ago", "1 minute ago");
    plain backup_ago_minutes = ("{n} minutes ago", "{n} minutes ago");
    plain backup_ago_now = ("just now", "just now");
    plain backup_classes_heading = ("In this backup", "In this backup");
    counted backup_photos_wifi = ("{count} photo waiting for Wi-Fi", "{count} photos waiting for Wi-Fi");
    counted backup_photos_charger = ("{count} photo waiting for a charger", "{count} photos waiting for a charger");
    counted backup_photos_gateway = ("{count} photo waiting for your backup device", "{count} photos waiting for your backup device");
    counted backup_photos_icloud = ("{count} photo waiting in iCloud", "{count} photos waiting in iCloud");
    counted backup_photos_bytes = ("{count} photo being prepared", "{count} photos being prepared");
    counted backup_photos_window = ("{count} photo waiting for background time", "{count} photos waiting for background time");
    counted backup_photos_relayed = ("{count} photo waiting for a direct connection", "{count} photos waiting for a direct connection");
    counted backup_unreadable_photos = ("{count} photo could not be read", "{count} photos could not be read");
    plain backup_unreadable_files = ("{count} could not be read", "{count} could not be read");
    plain backup_class_records = ("Records", "Records");
    plain backup_class_previews = ("Photo previews", "Photo previews");
    plain backup_class_originals = ("Photos and files", "Photos and files");
    plain backup_class_backed_up = ("Backed up", "Backed up");
    plain backup_class_waiting = ("Waiting", "Waiting");
    counted backup_class_previews_count = ("{count} preview", "{count} previews");
    counted backup_class_originals_count = ("{count} photo or file", "{count} photos and files");
    plain backup_class_originals_part = ("{held} of {total} backed up", "{held} of {total} backed up");
    plain backup_class_previews_part = ("{held} of {total} photos", "{held} of {total} photos");
    plain backup_class_detail = ("{what} \u{b7} {size}", "{what} \u{b7} {size}");
    plain backup_class_wait_no_room = ("{count} waiting for space on this phone", "{count} waiting for space on this phone");
    counted backup_class_left_out = ("{count} video, {size}, left out", "{count} videos, {size}, left out");
    counted backup_class_left_out_count = ("{count} video left out", "{count} videos left out");
    plain backup_battery = ("Battery saving can pause backups while Centraid is closed.", "Battery saving can pause backups while Centraid is closed.");
    plain backup_battery_action = ("Allow background backup", "Allow background backup");
    plain backup_bytes_all = ("All {total} is backed up.", "All {total} is backed up.");
    plain backup_bytes_left_out = ("{size} of videos is left out.", "{size} of videos is left out.");
    plain backup_bytes_none = ("{total}, none of it backed up yet.", "{total}, none of it backed up yet.");
    plain backup_bytes_some = ("{part} is backed up.", "{part} is backed up.");
    plain backup_bytes_of = ("{part} of {whole}", "{part} of {whole}");
    plain backup_card_pair_again = ("Pair again", "Pair again");
    plain backup_dest_pair_again = ("Pair it again", "Pair it again");
    plain backup_devices_heading = ("Backup device", "Backup device");
    plain backup_held = ("Holds {size}", "Holds {size}");
    plain backup_key_summary_phone = ("Only on this phone", "Only on this phone");
    plain backup_key_summary_saved = ("Saved elsewhere", "Saved elsewhere");
    plain backup_key_summary_synced = ("Saved in {place}", "Saved in {place}");
    plain backup_last_good = ("Last good backup {when}", "Last good backup {when}");
    plain backup_unreachable = ("{name} hasn't answered. Check it's awake and on the same network as this phone.", "{name} hasn't answered. Check it's awake and on the same network as this phone.");
    plain backup_travel_heading = ("Wi-Fi and cellular", "Wi-Fi and cellular");
    plain backup_recovery_heading = ("Recovery key", "Recovery key");
    plain backup_forget = ("Forget", "Forget");
    plain backup_forget_failed = ("Couldn't forget {name}. Try again.", "Couldn't forget {name}. Try again.");
    plain backup_forgotten_not_revoked = ("Forgot {name}, but couldn't tell it. It may still accept this phone until you remove this phone on {name}.", "Forgot {name}, but couldn't tell it. It may still accept this phone until you remove this phone on {name}.");
    plain backup_undone = ("Old files on {name} are back.", "Old files on {name} are back.");
    plain backup_undo_failed = ("Couldn't undo on {name}. Try again.", "Couldn't undo on {name}. Try again.");
    plain backup_forgotten_revoked = ("Forgot {name}. It now refuses this phone.", "Forgot {name}. It now refuses this phone.");
    plain backup_include_videos = ("Videos in Photos", "Videos in Photos");
    plain backup_key_heading = ("Recovery key", "Recovery key");
    plain backup_key_phone_only = ("Your recovery key is only on this phone. Lose it and your vault can't be restored. Save a copy.", "Your recovery key is only on this phone. Lose it and your vault can't be restored. Save a copy.");
    plain backup_key_phone_only_saved = ("On this phone and in your saved copy. Keep that copy safe.", "On this phone and in your saved copy. Keep that copy safe.");
    plain backup_key_show = ("Show recovery key", "Show recovery key");
    plain backup_key_sync_failed = ("Couldn't update {place}. Try again.", "Couldn't update {place}. Try again.");
    plain backup_key_sync_off = ("Keep my key off {place}", "Keep my key off {place}");
    plain backup_key_sync_on = ("Save my key in {place}", "Save my key in {place}");
    plain backup_line_all = ("All {total} photos and files", "All {total} photos and files");
    plain backup_line_count = ("{confirmed} of {total} photos and files", "{confirmed} of {total} photos and files");
    counted backup_line_backlog = ("{count} photo not backed up. The oldest was added {when}.", "{count} photos not backed up. The oldest was added {when}.");
    plain backup_line_done = ("Backed up {when}.", "Backed up {when}.");
    plain backup_ago_short_minutes = ("{n} min ago", "{n} min ago");
    plain backup_line_frozen = ("Moved to another phone. Read-only here.", "Moved to another phone. Read-only here.");
    plain backup_line_never = ("Not backed up yet.", "Not backed up yet.");
    plain backup_line_damaged = ("This phone's vault is damaged. No new backup is made.", "This phone's vault is damaged. No new backup is made.");
    plain backup_detail_damaged = ("The backups already on your backup devices are untouched.", "The backups already on your backup devices are untouched.");
    plain backup_status_damaged = ("Vault damaged", "Vault damaged");
    plain backup_line_pair_again = ("Your backup device doesn't know this phone. Pair it again.", "Your backup device doesn't know this phone. Pair it again.");
    plain backup_line_records = ("Records backed up {when}.", "Records backed up {when}.");
    plain backup_detail_records = ("Records backed up {when}", "Records backed up {when}");
    plain backup_line_unpaired = ("Not backed up. Pair a backup device.", "Not backed up. Pair a backup device.");
    plain backup_now = ("Back up now", "Back up now");
    plain backup_now_running = ("Backing up…", "Backing up…");
    plain backup_progress = ("Backing up — {size} to go", "Backing up — {size} to go");
    plain backup_refused = ("Your backup device refused the backup. It may be full. Nothing was lost.", "Your backup device refused the backup. It may be full. Nothing was lost.");
    plain backup_dest_acked = ("Last backup {when}", "Last backup {when}");
    plain backup_dest_acked_never = ("Not backed up yet", "Not backed up yet");
    plain backup_seen = ("Reached {when}", "Reached {when}");
    plain backup_seen_never = ("Not reached yet", "Not reached yet");
    plain backup_status_catching_up = ("Backing up, last {when}", "Backing up, last {when}");
    plain backup_status_done = ("Backed up {when}", "Backed up {when}");
    plain backup_status_frozen = ("Moved to your other phone", "Moved to your other phone");
    plain backup_status_waiting = ("Backed up {when}. {waiting}.", "Backed up {when}. {waiting}.");
    plain backup_restoring_previews = ("Restoring previews. {back} of {total} back.", "Restoring previews. {back} of {total} back.");
    plain backup_restoring_originals = ("Restoring photos. {back} of {total} back.", "Restoring photos. {back} of {total} back.");
    plain backup_status_records = ("Records backed up {when}", "Records backed up {when}");
    plain backup_status_never = ("Not backed up yet", "Not backed up yet");
    plain backup_status_pair_again = ("Pair your backup device again", "Pair your backup device again");
    plain backup_status_unpaired = ("Not backed up. Pair a backup device.", "Not backed up. Pair a backup device.");
    plain backup_pending_edits = ("New edits are not backed up.", "New edits are not backed up.");
    plain backup_pending_edits_note = ("New edits waiting", "New edits waiting");
    plain backup_discovery_pending = ("Photos are still being found.", "Photos are still being found.");
    plain backup_discovery_status = ("Finding photos", "Finding photos");
    plain backup_title = ("Backup", "Backup");
    plain backup_unnamed = ("Your backup device", "Your backup device");
    plain backup_wait_ask = ("{count} waiting. Tap Back up now.", "{count} waiting. Tap Back up now.");
    plain backup_wait_bytes = ("{count} being prepared", "{count} being prepared");
    plain backup_wait_charger = ("{count} waiting for a charger", "{count} waiting for a charger");
    plain backup_wait_gateway = ("{count} waiting for your backup device", "{count} waiting for your backup device");
    plain backup_wait_icloud = ("{count} waiting in iCloud", "{count} waiting in iCloud");
    plain backup_wait_pair_again = ("{count} waiting. Pair your backup device again.", "{count} waiting. Pair your backup device again.");
    plain backup_wait_no_room = ("{count} waiting. This phone is too full to back up. Free some space.", "{count} waiting. This phone is too full to back up. Free some space.");
    plain backup_wait_refused = ("{count} waiting. Your backup device is full.", "{count} waiting. Your backup device is full.");
    plain backup_wait_refused_other = ("{count} waiting. Your backup device is refusing the backup.", "{count} waiting. Your backup device is refusing the backup.");
    plain backup_wait_too_large = ("{count} waiting. Your backup device refused a file as too large.", "{count} waiting. Your backup device refused a file as too large.");
    plain backup_wait_untrusted = ("{count} waiting. Wrong device answered.", "{count} waiting. Wrong device answered.");
    plain backup_wait_wifi = ("{count} waiting for Wi-Fi", "{count} waiting for Wi-Fi");
    plain backup_wait_window = ("{count} waiting for background time", "{count} waiting for background time");
    plain backup_wait_relayed = ("{count} waiting for a direct connection", "{count} waiting for a direct connection");
}
