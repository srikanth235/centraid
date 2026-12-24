//! Sentences of `backup.home` that `strings::backup` does not hold (#1135, lane
//! H2): the transfer rule's three choices, where the recovery key is kept on
//! each platform, why the phone will not wake Centraid, what a pass is told in
//! words, and the claims the line may make. The line's own sentences are
//! `strings::backup`.

catalog! {
    // THE TRANSFER RULE (`TransferRule.sentence`): plain sentences and never a
    // label plus a footnote, because a member choosing how their phone spends
    // money is owed a sentence they can act on.
    plain rule_wifi_only = ("Full-size photos and videos back up and download on Wi-Fi only.", "Full-size photos and videos back up and download on Wi-Fi only.");
    plain rule_wifi_and_cellular_photos = ("Full-size photos back up and download on Wi-Fi or cellular; videos wait for Wi-Fi.", "Full-size photos back up and download on Wi-Fi or cellular; videos wait for Wi-Fi.");
    plain rule_manual = ("Full-size photos download when you tap one; backups wait for Wi-Fi.", "Full-size photos download when you tap one; backups wait for Wi-Fi.");

    // THE RULE'S SHORT WORDS, for the "Back up over" row (the sentences above are what
    // it opens). The last has no board word: it is "when you tap", the rule where
    // nothing arrives on its own.

    // WHERE THE RECOVERY KEY GOES. No phone says whether its keychain or its Google backup is on,
    // so nothing here says the key is saved there. Android's store hands the key back during the
    // new-phone setup and at no other time.
    plain key_place_ios = ("iCloud Keychain", "iCloud Keychain");
    plain key_place_android = ("Google backup", "Google backup");
    plain key_move_on_title = ("Sync your recovery key with {place}?", "Sync your recovery key with {place}?");
    plain key_move_on_body = ("If {place} is on, your next phone can get the key too.", "If {place} is on, your next phone can get the key too.");
    plain key_move_on_unsaved = ("Save a copy anyway.", "Save a copy anyway.");
    plain key_move_off_title = ("Keep your recovery key off {place}?", "Keep your recovery key off {place}?");
    plain key_move_off_body = ("It stays only on this phone.", "It stays only on this phone.");
    plain key_move_off_unsaved = ("Save a copy, or losing this phone loses your vault.", "Save a copy, or losing this phone loses your vault.");
    plain use_phone_label = ("Use this phone instead", "Use this phone instead");
    plain use_phone_title = ("Use this phone instead?", "Use this phone instead?");
    plain use_phone_body = ("This phone restores the latest backup from {device}. Your other phone becomes read-only.", "This phone restores the latest backup from {device}. Your other phone becomes read-only.");
    plain use_phone_device = ("your backup device", "your backup device");
    plain use_phone_continue = ("Continue", "Continue");
    plain key_syncs_ios = ("Syncs if iCloud Keychain is on.", "Syncs if iCloud Keychain is on.");
    plain key_syncs_android = ("Syncs if Google backup is on, for setting up a new phone.", "Syncs if Google backup is on, for setting up a new phone.");
    plain key_syncs_unsaved = ("Save a copy to be safe.", "Save a copy to be safe.");
    plain key_syncs_saved = ("You also saved a copy.", "You also saved a copy.");
    plain forget_confirm_title = ("Forget {name}?", "Forget {name}?");
    plain forget_confirm_body = ("This phone stops backing up to {name}. {name} keeps the copy it already has.", "This phone stops backing up to {name}. {name} keeps the copy it already has.");
    plain key_saved_unknown = ("Can’t tell whether your recovery key is saved elsewhere. Save a copy.", "Can’t tell whether your recovery key is saved elsewhere. Save a copy.");

    // WHY THE PHONE WILL NOT WAKE CENTRAID when the platform refused every window.
    plain background_off_ios = ("Background App Refresh is off, so Centraid only catches up when you open it.", "Background App Refresh is off, so Centraid only catches up when you open it.");
    plain background_off_android = ("This phone doesn’t let Centraid back up in the background.", "This phone doesn’t let Centraid back up in the background.");

    // HOW BACKUP RUNS, on the Backup page under "Wi-Fi and cellular": it is foreground work and
    // the windows the OS grants, never continuous, and a force-quit stops it until the next launch.
    plain pass_in_flight_title = ("Backing up", "Backing up");
    plain pass_posture = ("Centraid backs up while open. Your phone keeps uploading after you leave.", "Centraid backs up while open. Your phone keeps uploading after you leave.");
    plain pass_force_quit = ("Swiping Centraid away stops uploads until you open it again. Low Power Mode pauses them.", "Swiping Centraid away stops uploads until you open it again. Low Power Mode pauses them.");
    plain pass_force_quit_android = ("If you force-stop Centraid, backup waits until you open it again.", "If you force-stop Centraid, backup waits until you open it again.");
    plain pass_android_unmetered = ("Centraid backs up in the background on Wi-Fi, and on cellular when your setting allows it.", "Centraid backs up in the background on Wi-Fi, and on cellular when your setting allows it.");

    // WHICH BACKUP DEVICE IS BEHIND, FULL OR HOLDING AN OLDER BACKUP (#1188, NB1): the card names
    // it by the name the member gave it, and each row says how it stands.
    plain device_full = ("{name} is full", "{name} is full");
    plain device_older = ("{name} has an older backup", "{name} has an older backup");
    plain device_silent_since = ("It hasn’t answered since {day}, so check it’s awake and on this network.", "It hasn’t answered since {day}, so check it’s awake and on this network.");
    plain device_silent_now = ("It isn’t answering, so check it’s awake and on this network.", "It isn’t answering, so check it’s awake and on this network.");
    plain device_silent_for = ("It hasn’t answered for {time}, so check it’s awake and on this network.", "It hasn’t answered for {time}, so check it’s awake and on this network.");
    plain device_too_large = ("A file is too large for {name}", "A file is too large for {name}");
    plain device_refusing = ("{name} isn’t accepting the backup", "{name} isn’t accepting the backup");
    plain device_unknown = ("{name} doesn’t recognize this phone", "{name} doesn’t recognize this phone");
    plain device_too_large_reason = ("Update Centraid on this phone and on {name}, then back up again.", "Update Centraid on this phone and on {name}, then back up again.");
    plain device_refusing_reason = ("Check that it has free space and its Centraid is up to date, then back up again.", "Check that it has free space and its Centraid is up to date, then back up again.");
    plain device_full_reason = ("Free some space on it, then back up again.", "Free some space on it, then back up again.");
    plain device_older_reason = ("{name} holds an older copy than this phone sent.", "{name} holds an older copy than this phone sent.");
    plain device_catching_up = ("{name} is catching up. Back up now to send what it is missing.", "{name} is catching up. Back up now to send what it is missing.");
    plain row_up_to_date = ("Up to date", "Up to date");
    plain device_waiting = ("Waiting for {name}", "Waiting for {name}");
    plain row_catching_up = ("Catching up", "Catching up");
    plain row_records_waiting = ("Records waiting", "Records waiting");
    plain row_full = ("Full", "Full");
    plain row_too_large = ("A file is too large for it", "A file is too large for it");
    plain row_refusing = ("Not accepting the backup", "Not accepting the backup");
    plain row_older = ("Older backup than this phone sent", "Older backup than this phone sent");
    // WHAT A BACKUP DEVICE SAYS ABOUT ITSELF WHEN IT IS NOT A PLAIN "BEHIND" (#1191, B16): another
    // phone took over there, whoever runs it paused it, it runs an older version, one old backup
    // on it can't be read, a stored piece was found damaged, and files this phone deleted there
    // that it holds for a week (the date is the device's).
    plain row_moved = ("Another phone took over", "Another phone took over");
    plain row_unsettled = ("Waiting for its answer", "Waiting for its answer");
    plain row_paused = ("Paused by whoever runs it", "Paused by whoever runs it");
    plain row_too_old = ("Needs an update", "Needs an update");
    plain row_damaged = ("Newest backup is damaged", "Newest backup is damaged");
    plain row_unreadable = ("One old backup can’t be read", "One old backup can’t be read");
    plain row_damage_resent = ("Part of a backup was damaged. Sending it again.", "Part of a backup was damaged. Sending it again.");
    counted row_held = ("{count} old file is removed on {date}", "{count} old files are removed on {date}");
    counted row_held_paused = ("{count} old file kept while it is paused", "{count} old files kept while it is paused");
    plain row_undo_action = ("Undo", "Undo");
    plain class_not_confirmed = ("Not confirmed", "Not confirmed");
    plain class_older_copy = ("Older copy on the backup device", "Older copy on the backup device");
    plain device_moved = ("Another phone took over {name}", "Another phone took over {name}");
    plain device_paused = ("{name} is paused", "{name} is paused");
    plain device_too_old = ("{name} needs an update", "{name} needs an update");
    plain device_paused_reason = ("It takes nothing new until you unpause it there.", "It takes nothing new until you unpause it there.");

    // THE STATUS CARD (boards Backup*): one title, one sentence, at most one button.
    plain card_backed_up = ("Backed up", "Backed up");
    plain card_backing_up = ("Backing up", "Backing up");
    plain card_connecting = ("Connecting to {name}", "Connecting to {name}");
    plain card_checking = ("Checking the new backup", "Checking the new backup");
    plain card_checking_reason = ("Making sure the copy on {name} opens.", "Making sure the copy on {name} opens.");
    plain card_waiting_wifi = ("Waiting for Wi-Fi", "Waiting for Wi-Fi");
    plain card_not_fully = ("Not fully backed up", "Not fully backed up");
    plain card_unreachable = ("Can’t reach {name}", "Can’t reach {name}");
    plain card_pair_again = ("Pair again", "Pair again");
    plain card_paused = ("Paused on {name}", "Paused on {name}");
    plain card_moved = ("Moved to another phone", "Moved to another phone");
    plain card_unsettled_reason = ("A restore didn’t finish, so this phone is read-only until it answers.", "A restore didn’t finish, so this phone is read-only until it answers.");
    plain card_restoring = ("Restoring", "Restoring");
    plain card_damaged = ("Your vault needs restoring", "Your vault needs restoring");
    plain card_record_damaged = ("Set up backup again", "Set up backup again");
    plain card_record_damaged_reason = ("This phone can’t read its backup record. Your vault is fine.", "This phone can’t read its backup record. Your vault is fine.");
    plain card_record_damaged_action = ("Set up backup", "Set up backup");
    plain card_newest_damaged = ("Your newest backup is damaged", "Your newest backup is damaged");
    plain card_newest_damaged_reason = ("Your vault isn’t affected. Back up again to replace it.", "Your vault isn’t affected. Back up again to replace it.");
    plain card_unknown_reason = ("{name} doesn’t recognize this phone any more.", "{name} doesn’t recognize this phone any more.");
    plain card_never = ("Nothing has reached {name} yet.", "Nothing has reached {name} yet.");
    plain card_all = ("All {total} was backed up {when}.", "All {total} was backed up {when}.");
    plain card_all_left_out = ("All {total} was backed up {when}, with {size} of videos left out.", "All {total} was backed up {when}, with {size} of videos left out.");
    plain card_everything = ("Everything was backed up {when}.", "Everything was backed up {when}.");
    counted card_absent_photos = ("{count} photo wasn’t in this backup.", "{count} photos weren’t in this backup.");
    counted card_absent_videos = ("{count} video wasn’t in this backup.", "{count} videos weren’t in this backup.");
    counted card_absent_both = ("{count} photos and videos weren’t in this backup.", "{count} photos and videos weren’t in this backup.");
    counted card_absent_files = ("{count} file wasn’t in this backup.", "{count} files weren’t in this backup.");
    plain card_last = ("Last backup {when}.", "Last backup {when}.");
    plain card_running = ("Sending your vault to {name}.", "Sending your vault to {name}.");
    plain card_running_left = ("{size} to go.", "{size} to go.");
    plain card_wifi = ("{photos} are backed up. Records were backed up {when}.", "{photos} are backed up. Records were backed up {when}.");
    plain card_wifi_oldest = ("{photos} are backed up; the oldest has waited {age}. Records were backed up {when}.", "{photos} are backed up; the oldest has waited {age}. Records were backed up {when}.");
    counted card_age_days = ("{count} day", "{count} days");
    counted card_age_hours = ("{count} hour", "{count} hours");
    counted card_age_minutes = ("{count} minute", "{count} minutes");
    plain card_waits = ("{waiting} Records were backed up {when}.", "{waiting} Records were backed up {when}.");
    plain card_edits = ("New edits are waiting; the last backup was {when}.", "New edits are waiting; the last backup was {when}.");
    plain card_finding = ("Still finding your photos.", "Still finding your photos.");
    counted card_finding_icloud = ("{count} is waiting in iCloud", "{count} are waiting in iCloud");
    plain card_finding_unread = ("{count} can’t be read", "{count} can’t be read");
    plain card_and = ("{a} and {b}", "{a} and {b}");
    plain card_resending = ("Sending {name} a damaged part of the backup again.", "Sending {name} a damaged part of the backup again.");
    plain line_needs_attention = ("Backup needs attention", "Backup needs attention");

    // THE REST OF THE PAGE: the setup row before pairing, and Backup options.
    plain setup_row = ("Set up your computer", "Set up your computer");
    plain setup_row_detail = ("Install Centraid’s backup program first", "Install Centraid’s backup program first");
    plain options_title = ("Backup options", "Backup options");
    plain options_detail = ("Network, videos and key storage", "Network, videos and key storage");
    plain options_footnote = ("Set for this phone. Photo previews download on any network.", "Set for this phone. Photo previews download on any network.");
    plain options_videos = ("Include videos", "Include videos");
    plain options_storage_heading = ("Recovery key storage", "Recovery key storage");
    plain rule_label_wifi_only = ("Wi-Fi only", "Wi-Fi only");
    plain rule_label_wifi_and_cellular_photos = ("Photos on cellular too", "Photos on cellular too");
    plain rule_label_manual = ("Download when tapped", "Download when tapped");

    plain unpaired_title = ("Not backed up yet", "Not backed up yet");
    plain unpaired_body = ("This phone holds the only copy of your vault.", "This phone holds the only copy of your vault.");
    plain unpaired_action = ("Pair a backup device", "Pair a backup device");
    plain device_too_old_reason = ("Update Centraid on {name}, then back up again.", "Update Centraid on {name}, then back up again.");
    plain device_moved_reason = ("This phone is read-only now; if that wasn’t you, pause {name}.", "This phone is read-only now; if that wasn’t you, pause {name}.");

    // THE ONE-TIME PROMPT after the first confirmed backup (#1188, NB5): "recovery key", never
    // "words"; no checkbox.
    plain key_prompt_title = ("Save your recovery key", "Save your recovery key");
    plain key_prompt_body = ("Without it, your backup can’t be opened on a new phone.", "Without it, your backup can’t be opened on a new phone.");
    plain key_prompt_save = ("Save recovery key", "Save recovery key");
    plain key_prompt_not_now = ("Not now", "Not now");
    plain notify_ask_title = ("{name} is paired", "{name} is paired");
    plain notify_ask_body = ("Allow notifications so Centraid can tell you when a backup falls behind.", "Allow notifications so Centraid can tell you when a backup falls behind.");
    plain notify_ask_allow = ("Allow notifications", "Allow notifications");
    plain notify_ask_not_now = ("Not now", "Not now");
    plain notify_open_settings = ("Open Settings", "Open Settings");
    plain card_running_photos = ("{photos} are backed up, {size} to go.", "{photos} are backed up, {size} to go.");
    plain card_running_photos_wifi = ("{photos} are backed up. The rest are waiting for Wi-Fi.", "{photos} are backed up. The rest are waiting for Wi-Fi.");
    plain card_wifi_files = ("Some files are waiting. Records were backed up {when}.", "Some files are waiting. Records were backed up {when}.");
    plain card_photos = ("{photos} are backed up.", "{photos} are backed up.");
    plain card_photos_because = ("{photos} are backed up. {why}.", "{photos} are backed up. {why}.");
    plain card_stopped = ("Not backing up", "Not backing up");
    plain card_stopped_reason = ("{name} keeps the copy from {day}.", "{name} keeps the copy from {day}.");
    plain key_move_on_label = ("Sync with {place}", "Sync with {place}");
    plain key_move_off_label = ("Keep off {place}", "Keep off {place}");
    plain key_short_ios = ("iCloud", "iCloud");
    plain key_short_android = ("Google backup", "Google backup");
    plain forgetting = ("Forgetting…", "Forgetting…");
}
