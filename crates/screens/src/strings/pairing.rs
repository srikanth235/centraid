//! The pairing screen's sentences (`pair.laptop`), their one source
//! (#1135). A sentence with a hole (`{who}`) is filled with
//! `strings::fill`. The words every screen shares (Done, Cancel, Try again) are
//! `strings::shared`'s.

catalog! {
    plain title = ("Pair with your backup device", "Pair with your backup device");
    plain ask = ("Your computer shows a code when the backup program starts. For a new code, run this.", "Your computer shows a code when the backup program starts. For a new code, run this.");
    plain empty = (
        "Type the 8-character code from your backup device.",
        "Type the 8-character code from your backup device."
    );
    plain paste_label = ("Pairing code", "Pairing code");
    plain code_example = ("K7QM-4XPD", "K7QM-4XPD");
    plain code_malformed = (
        "That isn’t a pairing code. It is 8 letters and numbers, like K7QM-4XPD. Check it and type it again.",
        "That isn’t a pairing code. It is 8 letters and numbers, like K7QM-4XPD. Check it and type it again."
    );
    plain scan = ("Scan QR code", "Scan QR code");
    plain photo = ("Choose a photo", "Choose a photo");
    plain photo_unread = (
        "No readable QR code in that photo. Choose a sharper one, or type the code.",
        "No readable QR code in that photo. Choose a sharper one, or type the code."
    );
    plain primary = ("Pair", "Pair");
    plain pairing = ("Pairing with your backup device…", "Pairing with your backup device…");
    plain not_found = (
        "Couldn’t find a computer with that code. Type the one it shows now, and check this phone and the computer are both online.",
        "Couldn’t find a computer with that code. Type the one it shows now, and check this phone and the computer are both online."
    );
    plain stopping = ("Stopping…", "Stopping…");
    plain paired_with = ("Paired with {name}", "Paired with {name}");
    plain paired_title = ("Check it’s your backup device", "Check it’s your backup device");
    plain needs_words_title = ("Enter your recovery key first", "Enter your recovery key first");
    plain needs_words = (
        "This vault is open without your recovery key. Enter it, then pair.",
        "This vault is open without your recovery key. Enter it, then pair."
    );
    plain no_vault = (
        "Make a vault on this phone first, then pair it with your backup device.",
        "Make a vault on this phone first, then pair it with your backup device."
    );
    plain words_action = ("Enter your recovery key", "Enter your recovery key");
    plain unreachable = (
        "Your backup device didn’t answer. Check it is awake and on the same network as this phone, then try again.",
        "Your backup device didn’t answer. Check it is awake and on the same network as this phone, then try again."
    );
    plain not_a_code = (
        "That isn’t a code from your backup device. Check it and type it again, or run “centraid-gateway pair” for a new one.",
        "That isn’t a code from your backup device. Check it and type it again, or run “centraid-gateway pair” for a new one."
    );
    plain not_taken = (
        "That code didn’t work. Type the one your computer shows now.",
        "That code didn’t work. Type the one your computer shows now."
    );
    plain moved = (
        "This vault moved to your other phone. Restore it with your recovery key to pair here.",
        "This vault moved to your other phone. Restore it with your recovery key to pair here."
    );
    plain nothing_to_compare = (
        "Couldn’t verify your backup device, so it didn’t pair. Try again.",
        "Couldn’t verify your backup device, so it didn’t pair. Try again."
    );
    plain paired_line = ("Compare this with the safety number shown on {where}.", "Compare this with the safety number shown on {where}.");
    plain paired_at = ("{who} ({address})", "{who} ({address})");
    plain safety_label = ("Safety number", "Safety number");
    plain safety_hint = ("The same number on both screens means nobody is in between.", "The same number on both screens means nobody is in between.");
    plain paired_who = ("your backup device", "your backup device");
    plain ask_typed = ("On your computer, run this and keep its code on screen.", "On your computer, run this and keep its code on screen.");
    plain type_instead = ("Type the code instead", "Type the code instead");
    plain setup_row = ("Need to set up the computer?", "Need to set up the computer?");
    plain they_match = ("They match", "They match");
    plain they_differ = ("They don’t match", "They don’t match");
    plain mismatch_title = ("Not paired", "Not paired");
    plain mismatch_body = ("The safety numbers didn’t match, so this phone forgot that computer. It may keep an encrypted copy of what was already backed up, which it can’t open without your recovery key.", "The safety numbers didn’t match, so this phone forgot that computer. It may keep an encrypted copy of what was already backed up, which it can’t open without your recovery key.");
    plain mismatch_unrevoked = ("The safety numbers didn’t match, so this phone forgot that computer. It may keep an encrypted copy of what was already backed up, which it can’t open without your recovery key. It may also still accept this phone until you remove this phone on it.", "The safety numbers didn’t match, so this phone forgot that computer. It may keep an encrypted copy of what was already backed up, which it can’t open without your recovery key. It may also still accept this phone until you remove this phone on it.");
    plain mismatch_failed = ("Couldn’t forget that computer. Try again.", "Couldn’t forget that computer. Try again.");
    plain forgetting = ("Forgetting that computer…", "Forgetting that computer…");
    plain guide_title = ("Set up your computer", "Set up your computer");
    plain guide_computer = ("Use a Mac or Linux computer you own", "Use a Mac or Linux computer you own");
    plain guide_computer_detail = ("The backup program runs there.", "The backup program runs there.");
    plain guide_install = ("Install the backup program", "Install the backup program");
    plain guide_install_detail = ("Get Centraid’s backup program onto it.", "Get Centraid’s backup program onto it.");
    plain guide_run = ("Start it and keep it running", "Start it and keep it running");
    plain guide_run_detail = ("It shows a QR code and a code to type.", "It shows a QR code and a code to type.");
    plain guide_ready = ("I’m ready to pair", "I’m ready to pair");
}
