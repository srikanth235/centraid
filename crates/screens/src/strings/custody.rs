//! The 24 words' sentences (`words.make`, `words.enter`, `words.show`) and what
//! this phone says about where its recovery key is kept, the only source of
//! them (#1135). A sentence with a hole
//! (`{name}`, `{n}`, `{index}`, `{rows}`) is filled with `strings::fill`.
//! The pairing screen's sentences are `strings::pair`'s.

catalog! {
    plain bad_checksum = ("Those words don’t match. Check the order and spelling.", "Those words don’t match. Check the order and spelling.");
    plain cancel = ("Cancel", "Cancel");
    plain choose_body = ("It opens with your recovery key.", "It opens with your recovery key.");
    plain choose_own_body = ("It gets its own recovery key, with a copy in your main vault’s Locker. Your other key can’t open it.", "It gets its own recovery key, with a copy in your main vault’s Locker. Your other key can’t open it.");
    plain choose_primary = ("Make vault", "Make vault");
    plain choose_title = ("Make a vault", "Make a vault");
    plain count_many = ("Your recovery key is 24 words. There are {n} here.", "Your recovery key is 24 words. There are {n} here.");
    plain count_one = ("Your recovery key is 24 words. There is 1 here.", "Your recovery key is 24 words. There is 1 here.");
    plain count_too_many = ("Your recovery key is 24 words. There are more than 24 here.", "Your recovery key is 24 words. There are more than 24 here.");
    plain different_words = ("This phone already has a different recovery key, and its vault uses that one.", "This phone already has a different recovery key, and its vault uses that one.");
    plain done = ("Done", "Done");
    plain endpoint_label = ("Paste the pairing code your backup device prints with “centraid-gateway pair”.", "Paste the pairing code your backup device prints with “centraid-gateway pair”.");
    plain failed_title = ("Your vault was not made", "Your vault was not made");
    plain keep_failed = ("Couldn’t keep your recovery key on this phone. Try again.", "Couldn’t keep your recovery key on this phone. Try again.");
    plain made_body = ("{name} is on this phone, and your recovery key brings it back.", "{name} is on this phone, and your recovery key brings it back.");
    plain made_own_body = ("{name} is on this phone, and its own recovery key brings it back.", "{name} is on this phone, and its own recovery key brings it back.");
    plain made_title = ("Your vault is ready", "Your vault is ready");
    plain making_body = ("This takes a moment.", "This takes a moment.");
    plain making_title = ("Making your vault", "Making your vault");
    plain mint_failed = ("Couldn’t make a recovery key. Try again.", "Couldn’t make a recovery key. Try again.");
    plain name_label = ("Vault name", "Vault name");
    plain not_a_phrase = ("That’s not a valid recovery key. Check the words.", "That’s not a valid recovery key. Check the words.");
    plain own_key_filed_title = ("Recovery key for {name}", "Recovery key for {name}");
    plain own_label = ("Give this vault its own recovery key", "Give this vault its own recovery key");
    plain pair_photo = ("Choose a photo", "Choose a photo");
    plain pair_photo_unread = ("No readable QR code in that photo. Choose a sharper one, or paste the pairing code.", "No readable QR code in that photo. Choose a sharper one, or paste the pairing code.");
    plain pair_scan = ("Scan QR code", "Scan QR code");
    plain rekeyed_body = ("Locker and backups open again for the vault made with this key.", "Locker and backups open again for the vault made with this key.");
    plain rekeyed_pair_body = ("The vault made with this key can pair with your backup device now.", "The vault made with this key can pair with your backup device now.");
    plain rekeyed_title = ("Recovery key restored", "Recovery key restored");
    plain rekeying = ("Opening your vault with your recovery key…", "Opening your vault with your recovery key…");
    plain rekey_body = ("Type your recovery key’s 24 words to open Locker again.", "Type your recovery key’s 24 words to open Locker again.");
    plain rekey_none = ("No vault on this phone uses this key. Restore from your backup device to get your vault back.", "No vault on this phone uses this key. Restore from your backup device to get your vault back.");
    plain rekey_none_action = ("Restore my vault", "Restore my vault");
    plain rekey_pair_body = ("Type your recovery key’s 24 words, then pair with your backup device.", "Type your recovery key’s 24 words, then pair with your backup device.");
    plain rekey_primary = ("Use this key", "Use this key");
    plain rekey_title = ("Enter your recovery key", "Enter your recovery key");
    plain restore_body = ("Type your recovery key and paste a pairing code from your backup device.", "Type your recovery key and paste a pairing code from your backup device.");
    plain offer_title = ("Newest backup won’t open", "Newest backup won’t open");
    // A RESTORE THAT CANNOT PROVE IT HAS THE NEWEST BACKUP (#1191, E8): one backup device, or one
    // that listed another it could not reach. The phone claims only after the member says yes.
    plain ask_title = ("Restore this backup?", "Restore this backup?");
    plain ask_body = ("The newest backup found is from {date}, on {label}. A newer one may be on a backup device that didn’t answer. Restore this one?", "The newest backup found is from {date}, on {label}. A newer one may be on a backup device that didn’t answer. Restore this one?");
    plain ask_restore_action = ("Restore this one", "Restore this one");
    plain offer_body = ("{device} has one from {date} that does. It is {older}, so anything since is not in it. Another backup device may hold a newer one.", "{device} has one from {date} that does. It is {older}, so anything since is not in it. Another backup device may hold a newer one.");
    plain offer_action = ("Restore {date}", "Restore {date}");
    plain offer_another = ("Scan another QR code", "Scan another QR code");
    plain offer_opens = ("{date} opens.", "{date} opens.");
    plain offer_wont_open = ("{date} won’t open.", "{date} won’t open.");
    plain offer_under_a_day = ("less than a day older", "less than a day older");
    counted offer_days_older = ("{n} day older", "{n} days older");
    plain restore_did_not_check = ("The restore failed a check, so nothing changed. Try again.", "The restore failed a check, so nothing changed. Try again.");
    plain restore_first_action = ("Restore my vault", "Restore my vault");
    plain restore_first_body = ("Restore your vault first, so a new vault doesn’t replace it.", "Restore your vault first, so a new vault doesn’t replace it.");
    plain restore_first_title = ("Restore your vault first", "Restore your vault first");
    plain restore_held_body = ("Your recovery key came back with your Apple or Google account, so there’s nothing to type.", "Your recovery key came back with your Apple or Google account, so there’s nothing to type.");
    plain restore_held_found = ("Recovery key found", "Recovery key found");
    plain restore_held_in = ("In {place}", "In {place}");
    plain restore_held_own_label = ("This vault has its own recovery key and comes back too:", "This vault has its own recovery key and comes back too:");
    plain restore_held_own_unnamed = ("A vault with its own recovery key", "A vault with its own recovery key");
    plain restore_held_title = ("Restore your vault", "Restore your vault");
    plain restore_held_words = ("Type recovery key", "Type recovery key");
    plain restore_nothing_held = ("Your backup device has no backup for that recovery key. Check it’s the right one.", "Your backup device has no backup for that recovery key. Check it’s the right one.");
    plain restore_unfinished = ("Your old phone has stopped, but this phone couldn’t finish restoring. Restore again to finish.", "Your old phone has stopped, but this phone couldn’t finish restoring. Restore again to finish.");
    plain restore_previews_pending = ("Restored. Some previews load when you open them.", "Restored. Some previews load when you open them.");
    plain restore_not_taken = ("Your backup device refused the restore. Try again, and check it’s the one you paired.", "Your backup device refused the restore. Try again, and check it’s the one you paired.");
    plain restore_primary = ("Restore", "Restore");
    plain restore_title = ("Restore with your recovery key", "Restore with your recovery key");
    plain restore_unreachable = ("Couldn’t reach your backup device. Check it is on and connected, or paste a new pairing code.", "Couldn’t reach your backup device. Check it is on and connected, or paste a new pairing code.");
    // THE RESTORE IS RUNNING (BA-9): the form is gone, and nothing changes before the key is checked.
    plain restoring_body = ("Your recovery key is checked before anything on this phone changes.", "Your recovery key is checked before anything on this phone changes.");
    // A RESTORE THAT STOPPED WITH NOTHING TO TAKE (RestoreNone, RestoreNewer, RestoreUnfinished).
    plain stopped_none_title = ("No backup here will open", "No backup here will open");
    plain stopped_none_body = ("This version of Centraid can’t open this backup. Another backup device may hold one that opens.", "This version of Centraid can’t open this backup. Another backup device may hold one that opens.");
    plain stopped_none_detail = ("Its newest backup won’t open.", "Its newest backup won’t open.");
    plain stopped_newer_title = ("Update Centraid", "Update Centraid");
    plain stopped_newer_body = ("A newer Centraid made this backup. Update Centraid.", "A newer Centraid made this backup. Update Centraid.");
    plain stopped_newer_detail = ("Its newest backup was made by a newer Centraid.", "Its newest backup was made by a newer Centraid.");
    plain stopped_unfinished_detail = ("Nothing was changed on this phone.", "Nothing was changed on this phone.");
    plain stopped_close = ("Close", "Close");
    plain restoring = ("Looking for your backup device and checking what it holds. This can take a minute.", "Looking for your backup device and checking what it holds. This can take a minute.");
    plain save_label = ("Save a copy", "Save a copy");
    plain save_subject = ("Centraid recovery key", "Centraid recovery key");
    plain show_a11y = ("Your recovery key, 24 words. Save it or write it down.", "Your recovery key, 24 words. Save it or write it down.");
    plain show_again_ask_body = ("Your phone checks it’s you before it shows your recovery key. Make sure nobody can see your screen.", "Your phone checks it’s you before it shows your recovery key. Make sure nobody can see your screen.");
    plain show_again_body = ("Save it in a password manager or write it down. Anyone with it can open your vault.", "Save it in a password manager or write it down. Anyone with it can open your vault.");
    plain show_again_no_passcode = ("Set a passcode on this phone to see your recovery key.", "Set a passcode on this phone to see your recovery key.");
    plain show_again_none = ("This phone has no recovery key yet. Make a vault or restore one first.", "This phone has no recovery key yet. Make a vault or restore one first.");
    plain show_again_none_synced = ("Your keychain gave this phone the key without its words. They’re on the phone that made it, or wherever you saved them.", "Your keychain gave this phone the key without its words. They’re on the phone that made it, or wherever you saved them.");
    plain show_again_none_title = ("No recovery key on this phone", "No recovery key on this phone");
    plain show_again_own_body = ("This key opens {name} only. Your main vault’s Locker keeps a copy after you unlock it.", "This key opens {name} only. Your main vault’s Locker keeps a copy after you unlock it.");
    plain show_again_own_none = ("This phone got the key for {name} without its words. Look in your main vault’s Locker, or wherever you saved them.", "This phone got the key for {name} without its words. Look in your main vault’s Locker, or wherever you saved them.");
    plain show_again_primary = ("Show recovery key", "Show recovery key");
    plain show_again_saved = ("I’ve saved it", "I’ve saved it");
    plain show_again_title = ("Your recovery key", "Your recovery key");
    plain show_again_verify_failed = ("Couldn’t confirm it’s you, so your recovery key stays hidden.", "Couldn’t confirm it’s you, so your recovery key stays hidden.");
    plain show_body = ("Save it in a password manager or write it down. Anyone with it can open your vault.", "Save it in a password manager or write it down. Anyone with it can open your vault.");
    plain show_own_body = ("This key opens {name} only. Your main vault’s Locker keeps a copy after you next unlock it. Anyone with it can open {name}.", "This key opens {name} only. Your main vault’s Locker keeps a copy after you next unlock it. Anyone with it can open {name}.");
    plain show_own_title = ("Recovery key for {name}", "Recovery key for {name}");
    plain show_primary = ("I’ve saved it", "I’ve saved it");
    plain show_title = ("Your recovery key", "Your recovery key");
    plain still_opening = ("Centraid is still opening. Try again in a moment.", "Centraid is still opening. Try again in a moment.");
    plain try_again = ("Try again", "Try again");
    plain unknown_word = ("Word {n} isn’t a recovery key word. Check the spelling.", "Word {n} isn’t a recovery key word. Check the spelling.");
    plain word_prompt = ("Word {n}", "Word {n}");
    plain word_spoken = ("Word {n}, {word}", "Word {n}, {word}");
    plain default_vault_name = ("My vault", "My vault");
    plain found_no_core = ("Couldn’t make a vault on this phone.", "Couldn’t make a vault on this phone.");
    plain found_not_founded = ("Couldn’t make the vault. Try again.", "Couldn’t make the vault. Try again.");
    plain found_already_held = ("This phone already holds that vault.", "This phone already holds that vault.");
    plain custody_ios = ("Saved in iCloud Keychain. Sign in to iCloud on a new iPhone to restore your vault.", "Saved in iCloud Keychain. Sign in to iCloud on a new iPhone to restore your vault.");
    plain custody_ios_off = ("iCloud Keychain is off, so your recovery key is only on this iPhone. Save a copy.", "iCloud Keychain is off, so your recovery key is only on this iPhone. Save a copy.");
    plain custody_android = ("Backed up with Google. It returns when you restore this phone’s backup while setting up a new one. If you skip that step, you’ll need your recovery key.", "Backed up with Google. It returns when you restore this phone’s backup while setting up a new one. If you skip that step, you’ll need your recovery key.");
    plain custody_unknown = ("Can’t tell whether your recovery key is saved elsewhere. Save a copy.", "Can’t tell whether your recovery key is saved elsewhere. Save a copy.");
    plain place_ios = ("iCloud Keychain", "iCloud Keychain");
    plain place_android = ("Google", "Google");
}
