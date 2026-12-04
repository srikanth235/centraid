pub mod content;
pub mod drill;
pub mod engine;
pub mod files;
pub mod naming;
pub mod restore;
pub mod retention;
pub mod snapshot;
pub mod state;
pub mod store;
pub mod tree;
pub mod wal;

use centraid_media::sealed::Name;

use crate::error::VaultError;

/// Everything the plane refuses.
#[derive(Debug, thiserror::Error)]
pub enum PlaneError {
    /// SQLite (the vault's or the device state's) or the filesystem, with a full
    /// disk classified as [`VaultError::DiskFull`].
    #[error(transparent)]
    Vault(#[from] VaultError),
    /// An object that did not seal or did not open.
    #[error(transparent)]
    Sealed(#[from] centraid_media::sealed::SealedError),
    /// The destination refused, or could not be reached.
    #[error(transparent)]
    Store(#[from] store::StoreError),
    /// A tree node a walk needed and the cache did not hold.
    #[error("the tree node {0} is not held")]
    NodeMissing(Name),
    #[error("records snapshot needs a new pin after WAL growth")]
    SnapshotRestart,
    /// A rule of the plane itself was broken.
    #[error("{context}")]
    Invariant { context: String },
}

impl From<rusqlite::Error> for PlaneError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Vault(VaultError::from(error))
    }
}

impl From<std::io::Error> for PlaneError {
    fn from(error: std::io::Error) -> Self {
        Self::Vault(VaultError::from(error))
    }
}

pub(crate) fn invariant(context: impl Into<String>) -> PlaneError {
    PlaneError::Invariant {
        context: context.into(),
    }
}

/// The result of anything in this plane.
pub type Result<T> = std::result::Result<T, PlaneError>;
