//! `centraid-assist` — the on-device assistant plane (v0).
//!
//! Architecture:
//! 1. [`manifest`]: compiled full domain micro-card catalog, `PROTOCOL_HASH`, and `CATALOG_HASH`.
//! 2. [`ground`]: pre-grounder (`extract`, `prompt`) emitting pointer handles (`@e*`,
//!    `@?*`, `@s*`, `$1/$2`, `@d*`, `@m*`, `@n*`, `@p*`, `@em*`, `@reply`) and `EXTRA_TOOLS:` deltas.
//! 3. [`grammar`]: Full-catalog Provenance GBNF compiler restricting typed slots to live handles and depth-1 `find()`.
//! 4. [`ir`]: composable Python-native IR (`do`, `find`, `more`, `calc`, `chat`, `open`, `undo`, `cancel`) + [`ir::AstGuard`].
//! 5. [`state`]: O(1) session state (`@s*`, `@d0`, `@reply`, salience ring, unified [`state::Proposal`]).
//! 6. [`turn`]: turn engine & [`turn::VaultDoor`] (`SAVEPOINT` dry-run, 0-ms proposal field edits, commit, query).
//! 7. [`bundle`]: cadence-agnostic unified `(base, mmproj, adapter)` bundle manifest & planner.
//! 8. [`escape`]: zero-width token-breaking confinement for vault and OCR text.
//! 9. [`model`] & [`host`]: engine trait (`LoraMode`, `KvCartridgeKey`, `VisionInput`) & lifecycle host.
//! 10. [`result`] & [`suggest`]: result cards, quick-tap chips, guides, and prompt suggestions.

pub mod bundle;
pub mod check;
pub mod escape;
pub mod grammar;
pub mod ground;
pub mod host;
pub mod ir;
pub mod manifest;
pub mod math;
pub mod model;
pub mod result;
pub mod state;
pub mod suggest;
pub mod turn;

mod hashes {
    include!(concat!(env!("OUT_DIR"), "/assist_hashes.rs"));
}
