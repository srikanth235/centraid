#![forbid(unsafe_code)]
//! The gateway stores sealed backups. The phone authenticates the gateway's
//! Ed25519 endpoint identity over iroh QUIC, directly or through a relay.
//!
//! The pure [`rules`] are shared by the in-memory and on-disk implementations.
//! The phone builds with `client` alone. The `server` feature adds the listener,
//! persistent storage and operator tools. Both paths run the same conformance suite.

pub mod rules;

#[cfg(feature = "client")]
pub mod client;

#[cfg(feature = "server")]
pub mod mark;

#[cfg(feature = "server")]
pub mod server;

#[cfg(feature = "client")]
pub(crate) fn pq_crypto_provider() -> std::sync::Arc<rustls::crypto::CryptoProvider> {
    let mut provider = rustls::crypto::aws_lc_rs::default_provider();
    provider.kx_groups = vec![
        rustls::crypto::aws_lc_rs::kx_group::X25519MLKEM768,
        rustls::crypto::aws_lc_rs::kx_group::X25519,
        rustls::crypto::aws_lc_rs::kx_group::SECP256R1,
        rustls::crypto::aws_lc_rs::kx_group::SECP384R1,
    ];
    std::sync::Arc::new(provider)
}

#[cfg(all(test, feature = "client"))]
mod tests {
    #[test]
    fn pq_provider_prefers_x25519mlkem768_with_classical_fallbacks() {
        let provider = super::pq_crypto_provider();
        let names: Vec<_> = provider
            .kx_groups
            .iter()
            .map(|group| group.name())
            .collect();
        assert_eq!(
            names,
            vec![
                rustls::NamedGroup::X25519MLKEM768,
                rustls::NamedGroup::X25519,
                rustls::NamedGroup::secp256r1,
                rustls::NamedGroup::secp384r1,
            ]
        );
    }
}
