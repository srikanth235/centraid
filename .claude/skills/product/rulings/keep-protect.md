# Identity, page hashes and Locker

- Two documents with identical bytes remain two documents with independent histories. Content hashes name bytes, never the document wrapper. A merchant is not a person.
- `VACUUM` and auto-vacuum renumber pages, turning incremental page-range backup into a full upload. `auto_vacuum = NONE` is deliberate; secure deletion zeros cells in place and [history compaction](../../../../crates/vault/src/history/compact.rs) reclaims redundant history without moving pages.
- Locker's metadata is plaintext by design, so the native wall must hold even though listing metadata is not unlocking. [locker_journey tests](../../../../crates/screens/tests/suite/locker_journey.rs) cover the closed wall and leaving it; [locker_plaintext_gate](../../../../crates/vault/tests/suite/locker_plaintext_gate.rs) guards served/indexed/backup data.
- A normal document attached to a Locker item is not a sealed file. The attach disclosure must make that distinction clear; a capture *inside* Locker is sealed. Do not “unify” those paths and expose a captured secret in Photos.
- Explicit Save and no disk draft in Locker prevent a half-typed or unsealed secret from becoming durable. A passkey slot is storage, never a reveal/copy/export feature.
- No recently-used shelf or read-history surface: it would publish sensitive reading habits. The existing per-item Last used stamp is the exception.
- A view closing or the app backgrounding does not revoke the member's clipboard copy. The owned lease clears at its expiry; an explicit Locker Lock or vault identity transition clears immediately. Cleanup must not erase a newer clipboard copy. Android can clear an expired lease only while running or on return; it cannot promise a background timer.
- Recovery has no remote key custodian: the platform secure store and the member's recovery key are the boundary. An absent seed is a state to explain, never permission to create a replacement vault.

Stored sealed Locker values never pass through the model, including a reveal in Chat: the core draws the card after the owner check. A secret the member explicitly types into Chat is the one exception; it is confirmed masked and sealed at save, not treated as permission to fetch another stored secret.
