# Transfer and discovery

[Capture and ledger](phone.md) · [Transfer rules](product.md#what-travels) · [Scheduling](conductor.md)

## Owners and policy

Every foreign key into `blob(hash)` must have an owner: documents, note attachments, photo stills and motion, avatars, message attachment thumbs, Locker fields, revisions, and derivative outputs. Schema walks and raw-row tests enforce coverage. Shared hashes fold policy across all owners. If `ByteStore` holds a hash, that source takes precedence over a stale OS locator.

A Live Photo is one paired photo. Its motion clip inherits the still's capture or creation time and follows photo cellular policy. Completion and Free up space require confirmation of both hashes.

Apply [R3](../../../contracts/backup/spec.md#owner-rulings-2026-12-03) per hash. [The owner calculation](../../../crates/vault/src/backup/files.rs) sets two independent flags in [the ledger](../../../crates/vault/src/backup/state/sync.rs).

| Owners of the same bytes | Required with Include videos off | Metered transfer blocked by video policy |
| --- | --- | --- |
| Only standalone Photos videos | No | Yes |
| Video attachment in a Note, video Document or video revision | Yes | Yes |
| Only Live Photo motion or sealed Locker fields | Yes | No |
| Standalone video plus a required owner, including motion or a sealed field | Yes | Yes |

Turning Include videos on requires all of these hashes. It leaves the metered block unchanged. Other network and scheduling rules still apply.

Locker `value_blob` and revision `field:*` bytes remain sealed under the Locker key. They are opaque, never video, never a derivative, never excluded by video policy, and never eligible for Free up space. A shared hash cannot remove the sealed owner’s inclusion requirement. A separate unsealed video owner still prevents metered transfer. Backup sealing adds its outer envelope without opening the Locker envelope; the plaintext gate scans both stored objects and opened backup envelopes for planted secrets.

Trash retains renter references until committed purge, including overdue trash the member may still restore. A revision's `revision_blob` keeps the earlier bytes while its entity lives. A derivative's `out` is an ordinary rented blob; OCR or caption text remains in SQLite records.

Run the [owner matrix](../../../crates/vault/tests/suite/backup_owner_work.rs) for both settings and the [metered check](../../../crates/core/tests/suite/backup_check.rs) for a Note video. The attachment stays required while the metered check leaves its bytes unopened.

## Dual-plane execution

Plane A publishes records. Plane B uploads blobs and never rewrites `Root` or calls `SetHead`. The conductor coalesces edits for 1.5 seconds, caps continuous-write staleness at 10 seconds, and flushes immediately for Back up now and backgrounding. Records have their own QUIC request stream and priority memory reservations; a large media upload yields at a chunk/bundle boundary.

Records capture groups small range and tree objects into 384 KiB bundles under one 768 KiB memory reservation, so a small edit publishes its complete records graph in one bundle. Physical tree nodes are capped at 128 KiB plaintext. One phone-wide budget bounds the Rust pipeline to 13 MiB, leaving room for native frames within the 16 MiB phone-wide limit. Producers seal 4 MiB chunks and overlap one bundle with transfer. Bundles contain at most 32 small objects or two large chunks, with an 8 MiB payload boundary. A chunk-hash roster larger than 128 KiB limits a large bundle to one chunk and applies backpressure at each chunk checkpoint, keeping native metadata and ledger serialization within the budget. Records waiters take precedence over new producer reservations.

Work order is previews, then Notes/Documents/Locker/avatars, then camera-roll originals. Small vault assets can preempt a large file at a boundary. Library scheduling gives newest-first work a 64 MiB quantum and oldest-first work a 16 MiB quantum, so recent photographs and older large videos both progress. Eligibility is recomputed from the member's rule, metering, and selected direct or relay path between bundles.

For known chunk hashes, `Exists` precedes file reads and seeking skips held chunks. Every read is checked against its expected hash. A first-time sequential PhotoKit restart replays and hashes from offset zero, skips sealing and upload for held chunks, and sends only the missing suffix. Seekable sources must validate version, declared size, first 64 KiB, boundary 64 KiB, and frontier before restoring a saved offset; mismatch falls back to replay. A file is confirmed only after its whole hash and size pass and its manifest is held when required.

## Native discovery

PhotoKit and MediaStore Stage 1 pages contain metadata only, at most 500 items. There is no file-byte cap on discovery, and no discovery hash pass. Candidate persistence precedes the PhotoKit persistent token or MediaStore cursor acknowledgement. Stage 2 asks for the selected file's bytes on demand and streams through the same Rust pipeline.

Native cursors retain their source identity, staging id and sequence across bounded quanta, independently of scheduler lane. Priority lane 0 and library lanes 1 and 2 share the same pool of at most three readers. Before admission, at most three idempotent stage probes reclaim readers whose Rust sessions were cancelled by source deletion, scheduler discard or restore; reclamation closes the provider without reading its suffix or reopening it.

iOS replays a boundary date if the cursor asset disappeared or moved; an unreadable paired motion resource leaves the Live Photo pending. Android generation and deletion handling preserve cursor progress. Limited access, a failed read, and absence from a completed page never imply deletion. `gone_at` changes only on a positive platform deletion signal under full access, or the member's own delete/keep action. Before iOS frees an asset, the resource set must exactly match the unchanged backed-up still/motion references; extra, edited, or unreadable resources refuse release.

Both shells execute passes in-process. iOS uses its foreground departure task and scheduled processing windows; Android uses WorkManager. There is no OS upload handoff. Every native stream carries its owning vault id.
