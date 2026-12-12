//! The pairing screen's sentences (`pair.laptop`), their one source
//! (#1135). A sentence with a hole (`{who}`) is filled with
//! `strings::fill`. The words every screen shares (Done, Cancel, Try again) are
//! `strings::shared`'s.

catalog! {
    plain title = ("Pair with your backup device", "Pair with your backup device");
    plain ask = (
        "Run “centraid-gateway pair” on your backup device, then type the 8-character code it shows.",
        "Run “centraid-gateway pair” on your backup device, then type the 8-character code it shows."
    );
    plain empty = (
        "Type the 8-character code from your backup device.",
        "Type the 8-character code from your backup device."
    );
    plain paste_label = ("Pairing code", "Pairing code");
    plain code_example = ("K7QM-4XPD", "K7QM-4XPD");
    plain text_label = ("Pairing text", "Pairing text");
    plain text_link = ("Paste the full pairing text instead", "Paste the full pairing text instead");
    plain code_malformed = (
        "That isn’t a pairing code. It is 8 letters and numbers, like K7QM-4XPD. Check it and type it again.",
        "That isn’t a pairing code. It is 8 letters and numbers, like K7QM-4XPD. Check it and type it again."
    );
    plain text_malformed = (
        "That isn’t the pairing text. Copy all of it from your backup device and paste it here.",
        "That isn’t the pairing text. Copy all of it from your backup device and paste it here."
    );
    plain scan = (
        "Scan a QR code instead",
        "Scan a QR code instead"
    );
    plain photo = ("Choose a photo", "Choose a photo");
    plain photo_unread = (
        "No readable QR code in that photo. Choose a sharper one, or type the code.",
        "No readable QR code in that photo. Choose a sharper one, or type the code."
    );
    plain primary = ("Pair", "Pair");
    plain pairing = ("Pairing with your backup device…", "Pairing with your backup device…");
    plain paired_title = ("Check it’s your backup device", "Check it’s your backup device");
    plain failed_title = ("Not paired", "Not paired");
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
        "That code was already used or has run out. Run “centraid-gateway pair” for a new one.",
        "That code was already used or has run out. Run “centraid-gateway pair” for a new one."
    );
    plain expired = (
        "That code has expired. Run “centraid-gateway pair” for a new one.",
        "That code has expired. Run “centraid-gateway pair” for a new one."
    );
    plain not_found = (
        "No backup device answered to that code. Check “centraid-gateway pair” is running and on the same network, then try again.",
        "No backup device answered to that code. Check “centraid-gateway pair” is running and on the same network, then try again."
    );
    plain moved = (
        "This vault moved to your other phone. Restore it with your recovery key to pair here.",
        "This vault moved to your other phone. Restore it with your recovery key to pair here."
    );
    plain nothing_to_compare = (
        "Couldn’t verify your backup device, so it didn’t pair. Try again.",
        "Couldn’t verify your backup device, so it didn’t pair. Try again."
    );
    plain paired_line = (
        "Paired with {where}. Check the number below matches the safety number “centraid-gateway pair” printed on {who}. If it doesn’t, pair again on a network you trust.",
        "Paired with {where}. Check the number below matches the safety number “centraid-gateway pair” printed on {who}. If it doesn’t, pair again on a network you trust."
    );
    plain paired_at = ("{who} at {address}", "{who} at {address}");
    plain safety_label = ("Safety number", "Safety number");
    plain safety_hint = ("Same number on both screens means nobody is in between.", "Same number on both screens means nobody is in between.");
    plain paired_who = ("your backup device", "your backup device");
}
