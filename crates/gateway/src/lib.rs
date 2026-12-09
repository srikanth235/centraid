#![forbid(unsafe_code)]
//! THE GATEWAY PROTOCOL 2 (#1080, #1191).
//!
//! A gateway is any machine the member controls that runs `centraid-gateway`:
//! the laptop at home, a VPS, a NAS. The phone opens a TLS connection straight
//! to it and pins the certificate the gateway minted for itself; there is no
//! certificate authority, no relay and no DNS service in between. The gateway
//! holds a complete, sealed copy of each paired vault and can neither read it
//! nor recognise a known file in it.
//!
//! # ONE CRATE, FOUR MODULES, TWO FEATURES
//!
//! | Module | Feature | What it is |
//! | --- | --- | --- |
//! | [`rules`] | always | the protocol as pure functions over a [`rules::state::State`], and the conformance suite |
//! | [`client`] | `client` | the phone's HTTPS client, pinned to one certificate |
//! | [`mark`] | `server` | the Centraid mark as terminal colour blocks, printed above the pairing QR |
//! | [`server`] | `server` | the gateway a member runs: TLS, the SQLite state, the object directory, the sweeps, the CLI's pieces |
//!
//! The rules are the reference, not the server: the conformance suite in
//! [`rules::conformance`] runs over the in-memory state and over the real
//! server through the real client, and the two must agree case for case.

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
