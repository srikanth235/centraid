# Custody and recovery

## Credentials

Seal the whole vault on the phone. Keep gateway credentials in the device secret store, out of core storage and logs ([#1191](../../../crates/core-ffi/CONTRACT.md)). Pairing proves control of a vault key. Someone who sees the one-time secret could spend it first on another vault. Preserve the safety number so the member can detect this.

Keep vault-derived files out of iOS system backups. The member can choose encrypted Keychain sync for the recovery key. Explain the consequence and require confirmation before moving it (2026-11-30). Clear recovery words on exit or success.

## Losing a phone

The 24 words recover keys. Data also requires a reachable gateway holding a restorable copy. Keep the recovery QR for LAN-only recovery. Explain what never reached the gateway. Ask for the device owner check on restore. Warn and allow recovery on a phone without a passcode.

Verify before taking over. Offer a verified older copy explicitly if the newest cannot open. Preserve divergent history and unique edits, including on reconnection. Only a genuine transfer of writing authority freezes the previous phone. A failed adoption needs a visible recovery path.

Open the vault as soon as records are restored, even if media is unreachable. Resume interrupted work. Fetch thumbnails, then originals newest first or on demand (2026-11-23, #1209). Consult the [phone implementation](../../../crates/core/src/phone) and [restore tests](../../../crates/core/tests/suite/restore_edges.rs).

## Keeping or removing originals

- Backup must keep working on a full phone without blocking edits. Stream a consistent snapshot with bounded memory. Check free space where staging actually needs it, including restore checks (2026-12-10, #1273).
- Warn before deletion if any original lacks confirmation, including one half of a Live Photo. A failed lookup counts as unconfirmed. The member may still delete (#1209). Permanent deletion removes the phone copy immediately. Sealed copies age out with retained backups.
- Free up space requires whole confirmed originals, a verified forward checkpoint and a successful check in the last seven days on the same proven history. Keep the last 30 days, protected items and bytes still needed locally. Explain that opening a released original needs a reachable gateway.
- Forgetting a gateway removes the phone's association only. Pair again to reconnect. A [camera-roll deletion](../product/rulings/photos.md) also requires a separate decision about what Centraid keeps.
