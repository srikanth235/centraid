//! The gateway's Ed25519 identity (`endpoint.key`), minted once on first `serve`.
//!
//! Its 32-byte Ed25519 public key IS both the iroh [`iroh::EndpointId`] and the
//! protocol [`GatewayId`]. iroh's TLS 1.3 handshake authenticates this key
//! directly — no X.509 certificate or separate pin is needed.

use std::path::Path;

use crate::rules::ids::GatewayId;
use crate::server::{atomic_write_synced, os_random};

/// The file holding the gateway's 32-byte Ed25519 secret key, mode 0600.
pub const ENDPOINT_KEY_FILE: &str = "endpoint.key";

/// Why the gateway's identity could not be loaded or minted.
#[derive(Debug, thiserror::Error)]
pub enum IdentityError {
    #[error("{0}: {1}")]
    Io(String, std::io::Error),
    #[error("endpoint.key is corrupt (expected 32 bytes, found {0})")]
    CorruptKey(usize),
    #[error("could not draw entropy for endpoint.key: {0}")]
    Random(String),
}

/// The gateway's long-lived Ed25519 identity.
#[derive(Clone)]
pub struct Identity {
    secret_key: iroh::SecretKey,
    gateway_id: GatewayId,
}

impl core::fmt::Debug for Identity {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("Identity")
            .field("gateway_id", &self.gateway_id)
            .finish_non_exhaustive()
    }
}

impl Identity {
    /// Load `endpoint.key` from `data_dir`, or mint a fresh 32-byte Ed25519
    /// key with mode `0600` on first use.
    ///
    /// # Errors
    ///
    /// [`IdentityError`] if the file exists with the wrong length, or cannot be
    /// read or written.
    pub fn load_or_mint(data_dir: &Path) -> Result<Self, IdentityError> {
        let path = data_dir.join(ENDPOINT_KEY_FILE);
        match std::fs::read(&path) {
            Ok(bytes) => {
                let raw: [u8; 32] = bytes
                    .as_slice()
                    .try_into()
                    .map_err(|_| IdentityError::CorruptKey(bytes.len()))?;
                let secret_key = iroh::SecretKey::from_bytes(&raw);
                let gateway_id = GatewayId::from_bytes(*secret_key.public().as_bytes());
                Ok(Self {
                    secret_key,
                    gateway_id,
                })
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let raw =
                    os_random::<32>().map_err(|fault| IdentityError::Random(fault.to_string()))?;
                atomic_write_synced(&path, &raw, Some(0o600))
                    .map_err(|io| IdentityError::Io(path.display().to_string(), io))?;
                let secret_key = iroh::SecretKey::from_bytes(&raw);
                let gateway_id = GatewayId::from_bytes(*secret_key.public().as_bytes());
                Ok(Self {
                    secret_key,
                    gateway_id,
                })
            }
            Err(error) => Err(IdentityError::Io(path.display().to_string(), error)),
        }
    }

    /// Read this gateway's [`GatewayId`] from an existing `data_dir` without
    /// minting a new key.
    ///
    /// # Errors
    ///
    /// [`IdentityError`] if `endpoint.key` is missing or corrupt.
    pub fn read_gateway_id(data_dir: &Path) -> Result<GatewayId, IdentityError> {
        let path = data_dir.join(ENDPOINT_KEY_FILE);
        let bytes =
            std::fs::read(&path).map_err(|io| IdentityError::Io(path.display().to_string(), io))?;
        let raw: [u8; 32] = bytes
            .as_slice()
            .try_into()
            .map_err(|_| IdentityError::CorruptKey(bytes.len()))?;
        let secret_key = iroh::SecretKey::from_bytes(&raw);
        Ok(GatewayId::from_bytes(*secret_key.public().as_bytes()))
    }

    /// The iroh secret key.
    #[must_use]
    pub const fn secret_key(&self) -> &iroh::SecretKey {
        &self.secret_key
    }

    /// The iroh public `EndpointId`.
    #[must_use]
    pub fn endpoint_id(&self) -> iroh::EndpointId {
        self.secret_key.public()
    }

    /// The protocol [`GatewayId`] (the exact 32 bytes of `endpoint_id()`).
    #[must_use]
    pub const fn gateway_id(&self) -> GatewayId {
        self.gateway_id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_mints_once_with_0600_and_reloads_identically() {
        let dir = tempfile::tempdir().expect("temp dir");
        let first = Identity::load_or_mint(dir.path()).expect("mints");
        let second = Identity::load_or_mint(dir.path()).expect("reloads");
        assert_eq!(first.gateway_id(), second.gateway_id());
        assert_eq!(first.endpoint_id(), second.endpoint_id());
        assert_eq!(
            Identity::read_gateway_id(dir.path()).expect("reads"),
            first.gateway_id()
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(dir.path().join(ENDPOINT_KEY_FILE))
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn corrupt_endpoint_key_is_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join(ENDPOINT_KEY_FILE), b"too short").expect("writes");
        assert!(matches!(
            Identity::load_or_mint(dir.path()),
            Err(IdentityError::CorruptKey(9))
        ));
    }
}
