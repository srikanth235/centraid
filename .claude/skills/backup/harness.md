# The backup harness

How to see a Backup screen state on a real phone, an emulator or a simulator when a healthy gateway never causes it. The harness is the real gateway (its rules, store and QUIC server) serving one named condition, so the phone has a real protocol conversation. It is test tooling: not a flag, variable or feature of the `centraid-gateway` a member runs, and a release build does not contain it (`cargo xtask rules`, `gateway-harness-out-of-release`, fails if it could).

## Running it

```sh
cargo xtask backup-fake <condition> [options]
```

It prints what `centraid-gateway pair` prints (the `XXXX-XXXX` short code first and large, the QR after it, the `pair` payload line) and then waits. Pair the phone the way a member does: Backup, Add backup device, type the short code (the harness advertises it over mDNS), or scan the QR if the code does not work, or paste the `pair` line. Each condition starts when its trigger fires, and the harness prints a `condition ...` line when it does. Stop it with Ctrl-C; a run without `--data-dir` starts from a fresh scratch directory, so the code is new each time.

| Option | Meaning |
| --- | --- |
| `--port N` | UDP port (default 8443; `0` takes any) |
| `--bind IP` | address to listen on (default `0.0.0.0`) |
| `--announce HOST[:PORT]` | an address the pairing payload lists first (repeatable) |
| `--arm now\|paired\|first-backup` | when the condition starts (each condition has a default, below) |
| `--delay-ms N` | for `restore-records` and `restore-photos`: how long each slowed read waits (default 4000) |
| `--over-bytes N` | for `too-large`, `full`, `damaged` and `restore-photos`: refuse (or rot) only frames longer than N bytes, so the small ones that carry records go through (default `0`: every frame) |
| `--words "..."` or `--seed HEX`, `--vault-index N` | the vault's recovery words or dev seed, for `moved-on` and `restore-newer` |
| `--data-dir D`, `--name LABEL`, `--no-mdns` | where it keeps its data, what the phone calls it, no local-network advertising |

Where the phone is:

- **iOS Simulator** shares the Mac's network: the printed LAN address works and so does the short code over mDNS.
- **Android emulator** reaches the Mac at `10.0.2.2`, and mDNS does not cross its NAT: run with `--announce 10.0.2.2` and paste the `pair` line (it holds the address) instead of typing the short code.
- **A phone** on the same Wi-Fi works like the simulator.

The code is [`crates/gateway/src/server/fake.rs`](../../../crates/gateway/src/server/fake.rs) over the gateway's `server::harness` and its `knobs`, behind the `test-harness` feature; the command is [`crates/gateway/examples/backup_fake.rs`](../../../crates/gateway/examples/backup_fake.rs).

## Conditions

| Condition | Default start | What the gateway does |
| --- | --- | --- |
| `healthy` | n/a | nothing: a gateway that keeps every promise |
| `too-old` | first backup | answers `Info` with an older protocol, as a gateway nobody updated |
| `too-large` | first backup | refuses every upload as `TOO_LARGE` |
| `full` | first backup | refuses every upload as `DISK_FULL` |
| `moved-on` | first backup | another device claims the vault at the next epoch, signed with the vault's own key (`--words` or `--seed`, the same seed the phone's vault was made on). It works over a `--data-dir` that already holds a backup too (`--arm now`): the harness makes its claim over the loopback, because the wildcard address it listens on by default cannot be dialled |
| `failed` | first backup | goes dark: cuts every connection and refuses new ones. The process then exits with a non-zero status (seen as 144 from a wrapper) once it is dark: that is expected, and a run is not meant to come back; start it again for another |
| `damaged` | now | flips one bit of the first piece it stores (of at least 100000 bytes), on disk, after acknowledging it |
| `restore-newer` | now | over a data directory that already holds a backup: puts a head over a copy of the newest root that says a newer schema, signed with the vault's key as a newer Centraid's phone would (`--words` or `--seed`) |
| `restore-none` | now | over a data directory that already holds a backup: flips a bit in every snapshot's root, so none opens |
| `restore-older` | now | the same for the newest snapshot only; an older one still opens (needs two or more snapshots) |
| `restore-records` | now | answers every object read 4 seconds late (`--delay-ms`), so a restore lingers on its records |
| `restore-photos` | now | answers reads of objects over 100000 bytes (`--over-bytes`) late, so a restore lingers on its photos |
| `rolled-back` | now | serves normally; the `snapshot` and `rollback` words put an earlier copy of its data back |

The phone shows the gateway's clock for acknowledgements and "last answered", and pairing refuses a payload whose expiry has already passed on the phone's clock, so the harness runs on the machine's real time. A state that needs days to pass (`BackupFailed` naming a day, the stale notice) needs the days: leave the paired phone for them, or on an Android emulator set its clock forward after the first backup (`adb shell date`, root).

## Restore and rolled-back states

The restore boards need a gateway that holds a real sealed backup for a recovery key. There is no way to fake one: the harness serves a backup a phone made. So the tester makes it first, then restores from it:

1. Seed the demo vault, `mobile/scripts/demo-vault.sh ios` (or `android`). Its recovery key is the public demo words: 23 times `abandon`, then `art`. The same run prints `CENTRAID_DEMO_SEED=<hex>`.
2. Run `cargo xtask backup-fake healthy --data-dir /tmp/centraid-fake-held --port 8443` (add `--announce 10.0.2.2` on an Android emulator). Pair the app to it (Backup, Add backup device), tap Back up now, and make one more edit and back up again so the gateway holds two snapshots. Stop the harness with Ctrl-C.
3. Run the restore condition over the same directory (`--data-dir /tmp/centraid-fake-held --port 8443`). Its data is the backup the phone just made; the condition only changes what the gateway does with it, so repeat from step 2 for a clean one (a condition that rots is permanent on that directory; copy it first to keep a clean one: `cp -R /tmp/centraid-fake-held /tmp/centraid-fake-held.clean`).
4. Erase the app's data (`xcrun simctl uninstall booted <bundle id>` and reinstall, or `adb shell pm clear <package>`), open it: Welcome, "Restore backup", type the demo words, then type the short code the harness printed (a simulator or phone on the same Wi-Fi), or scan its QR or paste its `pair` line.

| Board | Run (over the directory from step 2) | The phone shows |
| --- | --- | --- |
| `RestoreNone` | `restore-none` | "No backup here will open", the device named with "Its newest backup won't open." and "Type another code" |
| `RestoreOlder` | `restore-older` | "Newest backup won't open", the device's older backup with its date, and "Restore <date>"; choosing it restores that snapshot |
| `RestoreNewer` | `restore-newer --words "<the demo words>"` (or `--seed <hex>`) | "Update Centraid", "A newer Centraid made this backup. Update Centraid." |
| `RestoreRecords` | `restore-records --delay-ms 4000` | after the words and the QR, "Restoring your vault" with the Records row counting bytes; each read waits 4 seconds, so it stays on screen. Type `continue` in the harness (or write it to `<data-dir>.command`) to let it finish |
| `RestorePhotos` | `restore-photos` | the vault opens when its records are back, then Photos shows "Restoring photos. N of M back." while the photos come, each big read waiting `--delay-ms`. Tune `--over-bytes` to the demo's piece sizes if previews are slowed too |
| `RestorePhotoOpen` | `restore-photos` | while Photos is restoring, open a photo whose original has not come: "This photo is still coming back. Showing its preview." with "Load the original" |
| `RestoreUnfinished` | `healthy` over the directory from step 2, in a debug build | before step 4's restore, create an empty file named `centraid-dev-restore-adopt-fail` in the app's shelf directory (iOS Simulator: the app container's `Documents`, `xcrun simctl get_app_container booted <bundle id> data`; Android: the app's `files` directory, `adb shell run-as <package> touch files/centraid-dev-restore-adopt-fail`), then restore | the claim lands on the gateway for real and the phone cannot install the vault: "Your old phone has stopped, but this phone couldn't finish restoring. Restore again to finish.", the device named, "Nothing was changed on this phone." Remove the file and restore again to finish; see the debug-only note below |
| `BackupRolledBack` | `rolled-back` | pair and back up (step 2 without Ctrl-C); type `snapshot` in the harness; make an edit and back up again; type `rollback`; tap Back up now. The Backup page says "Office Mac has an older backup", with the row "Older backup than this phone sent" and the reason "Back up now to bring it up to date." The harness refuses uploads after `rollback` so the state stays; type `continue` and Back up now to see it clear |

`restore-older` and `restore-none` flip a bit in a root on disk, which is what a failing disk does; `restore-newer` is a snapshot sealed under the vault's own keys, which is what a newer phone would store; reads that wait are a slow link. None of them is a flag in a shipped binary. `rolled-back` needs a fixed `--port` (default 8443) because the harness restarts to swap the data directory. The typed words work on the terminal that runs `cargo xtask backup-fake`, or write them to `<data-dir>.command`.

## The 11 states, and the paused device

Every `Backup*` board below is a state of the Backup page (`backup.home`) or its notice. Steps assume the phone is paired to the harness and has made its first backup ("Backed up just now").

| Board | Run | Steps | The phone shows |
| --- | --- | --- | --- |
| `BackupTooOld` | `too-old` | wait for `condition too-old`; tap Back up now (no new edits) | "Office Mac needs an update", "Office Mac runs an older version than this phone. Update it, then back up again.", the device row "Needs an update" |
| `BackupTooLarge` | `too-large` | wait for the line; edit something; Back up now | the reason "Office Mac refused a file as over its 4.1 MB limit. Update Centraid on this phone and on Office Mac, then back up again." and the row "Refused a file as too large"; the headline is "New edits are not backed up." while edits are pending |
| `BackupBehindFull` | `full` | wait for the line; edit something; Back up now | the reason "Office Mac has no room left. Free some space on it, then back up again.", the row "Full" and the alert mark; the headline is "New edits are not backed up." while edits are pending |
| `BackupMovedOn` | `moved-on --seed HEX` (or `--words`) | wait for `condition moved-on`; open Backup | "Moved to another phone", "Read-only here.", the row "Another phone took over" |
| `BackupFailed` | `failed` | wait for the line; Back up now | "Office Mac hasn't answered. Check it's awake and on the same network as this phone." After a day it names the day it last answered ("hasn't answered since Friday"), and after three the card says how old the last backup is |
| `BackupDeviceNotes` | `damaged` | add three or more photos over 100 KB before the first backup; Back up now; then let six hours of the phone's clock pass (or on an Android emulator set it forward seven hours) and Back up now again | on the device row, "A stored piece was damaged. Sending it again." The first pass stores the rotted piece and the gateway says it holds it; the phone's read-back (every six hours of phone time) finds it, withdraws the claim and sends it again, so the note is on screen for the seconds that resend takes. It cannot be held open without also refusing the resend (not built) |
| `BackupStaleNotice` | `healthy` | allow notifications; make the first backup; stop the harness (or `failed`) and leave the phone three days, or set an Android emulator clock forward | "Backup is 3 days old", "Nothing has reached Office Mac since <day>. Open Centraid to see why." A tap opens Backup. The notice is scheduled ahead from the first backup, so it is already pending when the days pass. The never-confirmed variant is the same with no backup made |
| `BackupKeyMove` | `healthy` | after the first backup, Recovery key section, tap "Keep my key off iCloud Keychain" | the confirm sheet "Keep your recovery key off iCloud Keychain?" with Move and Cancel. The link exists only where the platform says the key synchronises (iOS signed in to iCloud; Android "Google") |
| `BackupSharedItems` | `healthy` | put a video in the library; turn off Videos in Photos; back up | "1 video, 100 KB, left out" under Photos and files and "N of videos is left out." in the card. Phone's own setting; the gateway only has to be healthy |
| `BackupDiscovery` | `healthy` | needs a photo library with a cloud-only photo (iOS, iCloud Photos with Optimise Storage) and an unreadable one | "Photos are still being found." and the "Finding photos" rows. Phone's own condition; see Not reachable |
| Device row "Paused by whoever runs it" | `healthy` | after the first backup, stop the harness, run `centraid-gateway vault <id8> freeze --data-dir <the harness's data dir>` (the id8 is the `paired vault` line's), start `healthy` again over the same directory and port, then make an edit | the row's standing "Paused by whoever runs it" in amber: the gateway refuses every write as `FROZEN`, which the phone reads as the gateway's reach, never as a refusal of what was sent. `vault <id8> unfreeze` with the harness stopped clears it |
| `BackupHeld` | `healthy` | back up, edit and back up again; a day later edit and back up again; the next collection (every six hours of phone time) deletes the first day's superseded pieces, which the gateway holds for a week | under the device "N old files go <a week on>" and Undo; Undo clears it. Retention only deletes pieces a day old (the phone's clock against the gateway's receipt time), so this needs real days: an Android emulator set a day ahead is refused by the gateway (a head more than five minutes ahead of its clock) unless the gateway's clock moves with it |

## What proves each condition

[`crates/screens/tests/suite/backup_fake.rs`](../../../crates/screens/tests/suite/backup_fake.rs) starts the fake in process, pairs a real core through the real pairing screen, makes the first backup, lets the condition start, and reads `backup.home` back: each assert the sentence, reason and row the table says: too old, too large, full, moved on, failed (and its day, with the phone's clock moved on) and the stale notice, with the phone's clock moved on four days. `cargo test -p centraid-screens --test suite backup_fake`. The conditions that need a real backup to work on are proved in the core's own [`crates/core/tests/suite/backup_fake.rs`](../../../crates/core/tests/suite/backup_fake.rs), against the real restore: `moved-on` over a directory that already holds a backup, listening on every interface as the command does (the claim reaches the gateway the harness runs and the vault is at the next epoch), `damaged` (with the read-back made due, the rotted piece crosses the cable twice and the class ends backed up), `restore-none` (the restore is refused as unreadable), `restore-older` (it offers the older snapshot and restores nothing), `restore-newer` (refused as from a newer build), `restore-records` and `restore-photos` (a delayed restore still brings the vault back) and `rolled-back` (the device reads rolled back until a pass can upload). `cargo test -p centraid-core --test suite backup_fake`. The screens' own words for the restore refusals are proved against canned answers in `words_enter.rs`; the core tests prove the answers the harness makes the core give.

## Not reachable, and what was settled (#1273)

- **`BackupDiscovery`** is the camera-roll scan, not a gateway or the local network: it needs assets the phone cannot read in its photo library, a cloud-only photo (iOS, iCloud Photos with Optimise Storage) and a photo whose resource read errors. A simulator library cannot hold either, and a debug injector would have to forge the PhotoKit or MediaStore answer in both shells, which draws the board from no library at all: not honest, so none is built. Needs a person with that library (needs_owner).
- **`RestoreUnfinished` is reachable in a debug build only.** The failure is the phone's own disk after the gateway's claim landed (`ClaimFailure::Adopt`, `crates/core/src/phone/restore.rs`). A file named `centraid-dev-restore-adopt-fail` in the shelf fails that install (`crates/core/src/phone/dev_adopt.rs`, the same pattern as `assist/dev_manifest.rs`): the claim, the gateway's epoch and the old phone's freeze are real, and only the phone's half is refused with a disk-full error. A release build has no such function (`fails` is `false`), and `cargo xtask rules` (`dev_paths`) fails the gate if the name reaches a release output or is read outside a `debug_assertions` function. `cargo test -p centraid-core --test suite a_claim_that_landed` proves a second restore finishes it.
- **`BackupHeld` has its producer.** A finished collection lists the gateway's held deletes and notes their count and earliest purge (`phone::held_entries`, `drive.rs`); `cargo test -p centraid-core --test suite a_collection_notes` proves count, date and Undo against the gateway's own rows, moving the phone's and the gateway's clocks together. There is no `held` condition because the phone compares its own clock with the gateway's receipt times, so the state needs real days or both clocks moved.
- **The device row "Refusing the backup" has no condition.** It is a refusal code this build does not know (`WaitReason::RefusedOther`); every refusal today's gateway can make has its own words, so the harness cannot reach it without forging a code no gateway sends. It is proved against a canned reading in the screens' tests.
- **`BackupTooLarge` shows the real limit.** The core fills `Destination.refused_limit_bytes` with the protocol's `MAX_OBJECT_BYTES` while the reason is `TOO_LARGE` (`phone/status.rs`), so the reason reads "over its 4.1 MB limit".
- **`BackupPhoneFull` and `BackupStatusWrap` were retired** (boards, dark twins and canvas entries). A backup spools nothing to disk, so no "phone too full" wait reason exists (`product.md`); the status wrap board drew the per-app "Vault" row #1209 removed, and `BackupUnpaired` is the current unpaired layout, whose lines reflow at the largest text size by the rule in [design behaviour](../design/behaviour.md).
- **`BackupSharedItems` and the headline boards were redrawn.** The paired page has no "Add backup device" row; a device-named headline means the records are held, so those boards draw Records "Backed up". With edits pending the headline is "New edits are not backed up." and the device's trouble moves to the reason under it (`line::line` returns before it names a device); `too-old`, `failed` and `moved-on` give the device-named headline (make no edit after the condition starts), while `too-large` and `full` refuse every upload by default, so any edit leaves records pending. `--over-bytes N` lets the small record pieces through so only a photo's bytes are refused, which shows the device-named headline, but that path is untested here (the test rig's photo never reached the gateway).
