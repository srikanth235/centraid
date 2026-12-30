# Locker

The wall protects access to the item. Sealing protects individual values wherever they travel. A plain title may be found in search or on the other end of a link. That never authorizes reading a secret.

## What must stay private?

- The phone supplies biometrics with passcode fallback. Android offers screen lock settings when the phone has no lock. Returning from settings never authenticates the member. Removing the device lock ends the grace period (first-use review, #1316, 2026-12-29). No separate password. Only a real rejection counts as failed. Show failure count and time. Cancel a pending check on departure and ignore late replies. Shield the open surface from capture.
- While locked, read nothing inside Locker. Wipe keys, revealed values and drafts on relock. By default lock on leaving the foreground. An optional one-minute grace period retains only the key. Always drop reveals and pending checks immediately. Keep the five-minute idle lock (2026-12-02, #1219).
- The lock screen shows the padlock, not the four-room mark, and unlocking plays no courtyard motion (owner, 2026-12-18, #1301).
- The recovery key lets the phone derive the Locker key in memory. No plaintext on disk or in logs, indexes, previews, notifications, model input or gateway storage. Previous values remain sealed, masked and restorable. Reveal from history requires the same owner check. A one-time-code seed can be revealed for transfer. Passkey keys cannot be revealed, copied or exported (#1214, 2026-11-26).
- Ordinary attachments stay visible in Docs or Photos and can be indexed. Explain this and offer a sealed file. Capturing inside Locker creates a sealed file. It has no derivative, always travels in sealed backup and is never freed from the phone.

- While the app is not in front, or the screen is recorded, a Locker page shows the padlock alone: no title, no keys, no rows (owner, 2026-12-23, #1301).

## What can a member do?

- The first page lists the items by name, with the starred ones above them. Codes, Cards, Wi-Fi networks and shared passwords each open a page of their own. First use counts no steps. A More row that needs the unlock asks for it and then opens what it names; a cancelled check forgets it (owner, 2026-12-23, #1301).
- An item page draws added fields like built-in ones. Copy, show and hide are icons. An address opens in the browser on a tap, without any name or password typed into it. The page says when a password last changed, when a date has a reminder, and when the item was added and changed (owner, 2026-12-23, #1301).
- One form adds and edits an item, its added fields included. A new login starts short: type, title, username, password, address and notes, with the rest under More details. Changing the type opens a sheet. Generate sits in the Password field. A secret typed here can be shown; the page hides it again when it closes or the app leaves the front. An X takes a saved secret away when the member saves (owner, 2026-12-23, #1301).
- Save explicitly. Ask before discarding changes. No drafts. Changing item type retains unmatched fields. Generated passwords use secure device randomness, stay in the editor and carry no score.
- Only show exact reuse when opened passwords actually match. Compare in memory while unlocked. Silence says nothing about strength, compromise or safety. The member marks compromise. Keep Last used without a reading history or recent shelf (#1219).
- Passwords come in from another app’s exported file while Locker is unlocked. The file is read on the phone and its temporary copy is deleted at once. A preview names each item, never a secret, and says what is left out. Nothing is written until the member adds it. An item already here is not added twice. One Undo sends everything added to Trash. Locking or leaving the preview drops what was read (owner, 2026-12-23, #1301).
- Plaintext export uses the OS save sheet after confirmation, a fresh owner check and a receipt before opening secrets. Require a passcode. No sharing.
- A copy survives leaving the view and backgrounding until its original expiry. Clear only the latest owned copy, never newer clipboard content. Android may clear an expired copy on return. Explicit Lock or changing vault clears the owned copy immediately, including after restart (2026-11-22).
- [Chat](../../assistant/SKILL.md) guides requests to Locker. The owner’s 2026-11-12 intent includes protected Reveal, help naming and filing, masked confirmation and sealing of a supplied value, or opening the editor when none is supplied. Direct masked editing in Chat remains (target).
- A phone whose own picker takes Centraid out of front locks Locker behind it, so there the scan page offers no picture of the code, and a file chosen for a saved item is added only after the owner check on return (#1301, 2026-12-30).

## How does Locker fill on Android?

- Locker is offered in Android’s own list under the login box, as “Locker” and the place. It never names an item there, because nothing in Locker is read before the owner check. The strip above the keyboard would need androidx.autofill, which is not approved. The choice of where to show it is in one place, so the strip can be added alone (#1301, 2026-12-30).
- Fill only the boxes of the site the member is in. A box in another site’s frame is left alone, and a box for a new password is never filled. Believe a browser about its page only when its certificate is known. Give an app a passkey only when Android itself checked that the site calls the app its own.
- A password on its way to being saved stays in memory. Android is given a number for it, so a process that ended in between saves nothing.
- Chrome fills with its own service until the member turns on “Autofill using another service” there, so the page that turns filling on says so. The switch was seen in Chrome 133.0.6943.137, where a feature flag shows it.

The owner approved [androidx.credentials](https://developer.android.com/jetpack/androidx/releases/credentials) for passkeys (#1301, 2026-12-29). Android 14 and later take passkeys only from a credential provider, and the platform’s own interface leaves the format of each entry, request and answer to this library. The alternatives were to copy that format by hand and follow its changes, or to leave passkeys out on Android. The library is stable, Apache 2.0, and only `androidx.credentials:credentials` is used. The [lockfile](../../../../mobile/androidApp/gradle.lockfile) adds that one package, 1.6.0. Everything it needs was there already. The shrunk release build keeps 37 of its classes, about 7 KB of the app’s 9.6 MB of code (R8, arm64, 2026-12-30).

## How does Locker fill on the iPhone?

iOS fills through an extension: a process of its own, given little memory and ended at any moment. It reads a small sealed copy in the folder it shares with the app, never the vault (#1301, 2026-12-30). A vault file open in two processes can be ended by iOS while one of them holds its lock, and the vault’s key opens everything in it. The copy holds only what filling needs, under a key that opens nothing else.

- The copy holds the logins and passkeys that can be offered and nothing more: no sealed files, PINs, phrases, notes, trash or history. A kind of filling the member turned off is left out. Titles, addresses and usernames are sealed like the passwords.
- Its key is made on this phone and stays in this phone’s keychain, outside iCloud Keychain. The extension gets it from iOS only after the owner check, and the check follows the app’s rule: a new face or finger the phone accepts is accepted here, and the passcode always works. iOS drops that entry when the phone’s passcode is turned off. The page then says to set one, and the app puts the entry back when it next opens.
- The copy is true or it is not there. It goes before a change to Locker is kept and is written whole after it, so a process that ends in between leaves none, and the page says to open Centraid. An old password is never offered.
- Only the vault in front is copied. Turning filling off, or erasing the vault, deletes the copy, its key and what waits beside it. The folder stays out of every backup.
- The extension changes no vault. A login, a new password or a passkey it keeps is sealed beside the copy, can be filled at once, and is written by the app through the ordinary commands. When the item changed meanwhile, what was kept becomes a login of its own, so neither is lost.
- Nothing is registered with iOS’s own list of logins, which would hold usernames outside Centraid. The keyboard shows its key for passwords, and Locker opens from there.
