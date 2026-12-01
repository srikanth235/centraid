//! `centraid-assist` — the on-device assistant plane (v0).
//!
//! Architecture:
//! 1. [`manifest`]: compiled domain micro-cards, `PROTOCOL_HASH`, and `CATALOG_HASH`.
//! 2. [`ground`]: Rust + on-device OCR pre-grounder emitting pointer-only handles (`@d*`, `@m*`,
//!    `@n*`, `@p*`, `@em*`, `@e*`, `@?*`, `@s*`).
//! 3. [`grammar`]: Provenance GBNF compiler restricting typed slots to live handles.
//! 4. [`ir`]: unified partial IR (`act`, `query`, `guide`, `chat`) parser + [`ir::AstGuard`].
//! 5. [`state`]: O(1) session state (`@s*`, `@p0`, `@u0`, `@reply1`, `@d_focus`, salience ring).
//! 6. [`turn`]: turn engine & [`turn::VaultDoor`] (`SAVEPOINT` dry-run, commit, query, revalidate).
//! 7. [`bundle`]: cadence-agnostic unified `(base, mmproj, adapter)` bundle manifest & planner.
//! 8. [`escape`]: zero-width token-breaking confinement for vault and OCR text.
//! 9. [`model`] & [`host`]: engine trait (`LoraMode`, `KvCartridgeKey`, `VisionInput`) & lifecycle host.
//! 10. [`result`] & [`suggest`]: result cards, quick-tap chips, guides, and prompt suggestions.

pub mod bundle;
pub mod escape;
pub mod grammar;
pub mod ground;
pub mod host;
pub mod ir;
pub mod manifest;
pub mod model;
pub mod result;
pub mod state;
pub mod suggest;
pub mod turn;

mod hashes {
    include!(concat!(env!("OUT_DIR"), "/assist_hashes.rs"));
}
