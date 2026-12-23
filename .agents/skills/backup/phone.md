# Custody and recovery

## Credentials

Seal the whole vault on the phone. Keep gateway credentials in the device secret store, out of core storage and logs ([#1191](../../../crates/core-ffi/CONTRACT.md)). Android uses that store's hardware key once per process, to unwrap the key that seals every entry, because some chips serve a limited number of operations per boot (#1301, 2026-12-22). Pairing proves control of a vault key. Someone who sees the one-time secret could spend it first on another vault. Preserve the safety number so the member can detect this.

Keep vault-derived files out of iOS system backups. The member can choose encrypted Keychain sync for the recovery key. Explain the consequence and require confirmation before moving it (2026-11-30). Neither phone says whether iCloud Keychain or Google backup is on, so a synced key is never called saved and never counts as a copy (#1301). Offer to keep the key off iCloud only while its words are on this phone: turning the sync off anywhere else would remove the only readable copy (#1301, 2026-12-23). Clear recovery words on exit or success.

## Losing a phone

The 24 words recover keys. Data also requires a reachable gateway holding a restorable copy. Keep the recovery QR for LAN-only recovery. Explain what never reached the gateway. Ask for the device owner check on restore. Warn and allow recovery on a phone without a passcode.

A phone that still knows the device holding its vault asks that device and needs no code. It asks for one only on request, or once that device did not answer or no longer knows the phone. Say which vault on this phone is replaced before the restore starts. Speak of a newer backup elsewhere only when another device this phone knows is silent or holds one, and name it. The restore page says “Bringing your vault back” from the moment the member agrees (#1301, 2026-12-23).

Verify before taking over. Offer a verified older copy explicitly if the newest cannot open. Preserve divergent history and unique edits, including on reconnection. Only a genuine transfer of writing authority freezes the previous phone. A failed adoption needs a visible recovery path.

A superseded phone may take the vault back only by the ordinary restore, started from its read-only Backup page ("Use this phone instead"): never a second takeover path (#1301, 2026-12-18). Changes that never reached the backup stop the restore first, with their count (items with changes, else "Some changes"); only the member's "Replace anyway" tap allows replacing them, for that one restore, and the permission is never stored, never survives a relaunch and never carries to a retry. It is void if the phone's writes or the backup's head changed since it was shown. A keyed vault's directory is named from its identity, for a found and a restore alike, so a restore lands on the copy already here; a second directory would bypass the unsent check. Every restore sets the old copy (vault, ledger, index and their side files) aside under a durable journal, deletes it only after the new vault is open, and puts it back on any earlier failure or kill, at the next launch too.

Open the vault as soon as records are restored, even if media is unreachable. Resume interrupted work. Fetch thumbnails, then originals newest first or on demand (2026-11-23, #1209). Consult the [phone implementation](../../../crates/core/src/phone) and [restore tests](../../../crates/core/tests/suite/restore_edges.rs).

When the vault or its key cannot be read, the member may restore a separate copy after confirming. The unreadable store and vault stay on the phone and the restore never deletes them. A device secret store that cannot be read is set aside for a new empty one, only for that confirmed restore, so a later launch still says Vault locked (#1301, 2026-12-22). A vault with keys, the demo vault included, lives only in the directory its keys name, so restoring a damaged one replaces that copy once the restored vault has opened, and never stands beside it.

## Keeping or removing originals

- Backup must keep working on a full phone without blocking edits. Stream a consistent snapshot with bounded memory. Check free space where staging actually needs it, including restore checks (2026-12-10, #1273).
- Warn before deletion if any original lacks confirmation, including one half of a Live Photo. A failed lookup counts as unconfirmed. The member may still delete (#1209). Permanent deletion removes the phone copy immediately. Sealed copies age out with retained backups.
- Free up space requires whole confirmed originals, a verified forward checkpoint and a successful check in the last seven days on the same proven history. Keep the last 30 days, protected items and bytes still needed locally. Explain that opening a released original needs a reachable gateway.
- Forgetting a gateway removes the phone's association only. The sealed copy stays there, and Backup and Home say so with its day until the member pairs again, so nobody takes the phone for backed up (#1301, 2026-12-23). A [camera-roll deletion](../product/rulings/photos.md) also requires a separate decision about what Centraid keeps.
