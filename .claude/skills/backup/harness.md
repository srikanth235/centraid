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

[Reproduce a restore, rollback or device state](scenarios.md). Use a disposable demo vault for every drill.

## What proves each condition

[`crates/screens/tests/suite/backup_fake.rs`](../../../crates/screens/tests/suite/backup_fake.rs) starts the fake in process, pairs a real core through the real pairing screen, makes the first backup, lets the condition start, and reads `backup.home` back: each assert the sentence, reason and row the table says: too old, too large, full, moved on, failed (and its day, with the phone's clock moved on) and the stale notice, with the phone's clock moved on four days. `cargo test -p centraid-screens --test suite backup_fake`. The conditions that need a real backup to work on are proved in the core's own [`crates/core/tests/suite/backup_fake.rs`](../../../crates/core/tests/suite/backup_fake.rs), against the real restore: `moved-on` over a directory that already holds a backup, listening on every interface as the command does (the claim reaches the gateway the harness runs and the vault is at the next epoch), `damaged` (with the read-back made due, the rotted piece crosses the cable twice and the class ends backed up), `restore-none` (the restore is refused as unreadable), `restore-older` (it offers the older snapshot and restores nothing), `restore-newer` (refused as from a newer build), `restore-records` and `restore-photos` (a delayed restore still brings the vault back) and `rolled-back` (the device reads rolled back until a pass can upload). `cargo test -p centraid-core --test suite backup_fake`. The screens' own words for the restore refusals are proved against canned answers in `words_enter.rs`; the core tests prove the answers the harness makes the core give.

## Harness limits and board checks (#1273)

- **`BackupDiscovery`** is the camera-roll scan, not a gateway or the local network: it needs assets the phone cannot read in its photo library, a cloud-only photo (iOS, iCloud Photos with Optimise Storage) and a photo whose resource read errors. A simulator library cannot hold either, and a debug injector would have to forge the PhotoKit or MediaStore answer in both shells, which draws the board from no library at all: not honest, so none is built. Needs a person with that library (needs_owner).
- **`RestoreUnfinished` is reachable in a debug build only.** The failure is the phone's own disk after the gateway's claim landed (`ClaimFailure::Adopt`, `crates/core/src/phone/restore.rs`). A file named `centraid-dev-restore-adopt-fail` in the shelf fails that install (`crates/core/src/phone/dev_adopt.rs`, the same pattern as `assist/dev_manifest.rs`): the claim, the gateway's epoch and the old phone's freeze are real, and only the phone's half is refused with a disk-full error. A release build has no such function (`fails` is `false`), and `cargo xtask rules` (`dev_paths`) fails the gate if the name reaches a release output or is read outside a `debug_assertions` function. `cargo test -p centraid-core --test suite a_claim_that_landed` proves a second restore finishes it.
- **`BackupHeld` has its producer.** A finished collection lists the gateway's held deletes and notes their count and earliest purge (`phone::held_entries`, `drive.rs`); `cargo test -p centraid-core --test suite a_collection_notes` proves count, date and Undo against the gateway's own rows, moving the phone's and the gateway's clocks together. There is no `held` condition because the phone compares its own clock with the gateway's receipt times, so the state needs real days or both clocks moved.
- **The device row "Refusing the backup" has no condition.** It is a refusal code this build does not know (`WaitReason::RefusedOther`); every refusal today's gateway can make has its own words, so the harness cannot reach it without forging a code no gateway sends. It is proved against a canned reading in the screens' tests.
- **`BackupTooLarge` shows the real limit.** The core fills `Destination.refused_limit_bytes` with the protocol's `MAX_OBJECT_BYTES` while the reason is `TOO_LARGE` (`phone/status.rs`), so the reason reads "over its 4.1 MB limit".
- **`BackupUnpaired`** must reflow at the largest text size. Check the [accessibility rules](../design/accessibility.md).
- **`BackupSharedItems` and headline boards.** The paired page shows one device. A device-named headline requires Records “Backed up”. With edits pending the headline is "New edits are not backed up." and the device's trouble moves to the reason under it (`line::line` returns before it names a device); `too-old`, `failed` and `moved-on` give the device-named headline (make no edit after the condition starts), while `too-large` and `full` refuse every upload by default, so any edit leaves records pending. `--over-bytes N` lets the small record pieces through so only a photo's bytes are refused, which shows the device-named headline, but that path is untested here (the test rig's photo never reached the gateway).
