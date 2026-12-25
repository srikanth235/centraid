---
name: backup
description: Use for backup status, gateway trust, pairing, transfer, recovery, deletion, freeing space and failure drills.
---

# Backup

Start with what the member could recover if they lost this phone now. A successful upload alone cannot answer that question.

One phone writes one vault. It initiates contact with one member-controlled gateway, which holds only sealed data under opaque names. No vault listing, remote access to the phone, second destination or peer repair. Keep one pre-v0 format. These are [owner decisions of 2026-12-03, #1243](../../../contracts/backup/spec.md#owner-rulings-2026-12-03).

## When can we say “Backed up”?

- Require acknowledgement of the latest records and confirmation of all included content. A pending camera-roll scan can still hide missing photos. Show exclusions. If records are safe but photos are waiting, say how many and why. New edits still waiting take priority over a device headline. With no acknowledgement say “Not backed up”.
- An original that is neither on this phone, in its photo library nor at the gateway cannot be waited for. It leaves the counts and gets one quiet line, “2 videos weren’t in this backup.” Say so only after the gateway was asked and a followed photo library was read through. A copy that turns up is waiting again (#1301, 2026-12-24).
- Records can be protected while media is still arriving. A refusal stops the pass. Explain what failed and what the member can do. Offer Pair again on the status card when the gateway no longer knows this phone (#1202). Never promise uninterrupted background work.
- A normal restart preserves proof only across verified continuity of the gateway's history (#1246). Rollback, damage or uncertainty withdraws it. Distinguish a successful restore check from a recent upload. Missing, stopped and unchecked results cannot pass. The member’s check goes before a running backup, which waits and then goes on by itself. Say “Everything in it was read” only when every file was read to the end, else how many were (#1301, 2026-12-23).

## Which bytes travel?

Resolve inclusion across every use of the same bytes. “Include videos” only permits excluding standalone Photos videos. A Note, Document, revision or sealed Locker field can still require the bytes. A Live Photo counts once, motion follows the still and both halves must arrive.

Metering is a separate decision. Default to Wi-Fi, allow cellular for photos by choice and respect manual backup. If any use is an unsealed video, even an attachment, those shared bytes wait for unmetered transfer. Live Photo motion follows the photo rule. A manual request can send records over cellular. Public relays can carry records and thumbnails while heavy originals wait. Check the [policy](../../../crates/vault/src/backup/files.rs) and [shared-content cases](../../../crates/vault/tests/suite/backup_owner_work.rs) for combinations.

Read [custody and recovery](phone.md) before changing access or deleting anything. For a changed claim, [prove both when it appears and when it disappears](harness.md). Use the [contract](../../../contracts/backup/spec.md) for protocol details and the [gateway guide](../../../crates/gateway/README.md) for operations.
