//! Pkarr rendezvous & 24-words-only encrypted discovery client helpers.
//!
//! - Short pairing codes (`XXXX-XXXX`): publish and resolve encrypted `CP1`
//!   [`PairPayload`] records via Pkarr, with a local mDNS fallback
//!   (`_centraid-pair._udp.local.`) for `--relay off` LANs.
//! - Vault gateway discovery (`CD1`): publish and resolve encrypted
//!   [`DiscoveryRecord`]s derived solely from `k_backup` (the member's 24
//!   words).

use std::time::Duration;

use pkarr::dns::Name as DnsName;
use pkarr::dns::rdata::{RData, TXT};
use pkarr::errors::ResolveError;
use pkarr::{Client as PkarrClient, Keypair, ResolvePolicy, SignedPacket};
use rand::TryRngCore as _;

use crate::rules::discovery::{
    DiscoveryError, DiscoveryRecord, discovery_sign_seed, open_discovery, seal_discovery,
};
use crate::rules::payload::PairPayload;
use crate::rules::short_code::{ShortCode, ShortCodeError};

const SHORT_CODE_RECORD_NAME: &str = "_centraid-pair";
const DISCOVERY_RECORD_NAME: &str = "_centraid-discovery";
const SHORT_CODE_TTL_SECS: u32 = 300;
const DISCOVERY_TTL_SECS: u32 = 3600;
const PAIR_MDNS_TYPE: &str = "_centraid-pair._udp.local.";

/// Why a Pkarr or mDNS rendezvous/discovery call failed.
#[derive(Debug, thiserror::Error)]
pub enum PkarrError {
    #[error("building Pkarr client: {0}")]
    Build(String),
    #[error("building Pkarr signed packet: {0}")]
    Packet(String),
    #[error("publishing Pkarr record: {0}")]
    Publish(String),
    #[error("resolving Pkarr record: {0}")]
    Resolve(String),
    #[error("short code payload not found")]
    NotFound,
    #[error(transparent)]
    ShortCode(#[from] ShortCodeError),
    #[error(transparent)]
    Discovery(#[from] DiscoveryError),
    #[error("mDNS browse failed: {0}")]
    Mdns(String),
    #[error("OS randomness failed: {0}")]
    Random(String),
}

/// Build the default Pkarr client (Mainline DHT + default Pkarr relays).
///
/// # Errors
///
/// [`PkarrError::Build`] if the client cannot be constructed.
pub fn default_pkarr_client() -> Result<PkarrClient, PkarrError> {
    PkarrClient::builder()
        .build()
        .map_err(|error| PkarrError::Build(error.to_string()))
}

/// Build a relay-only Pkarr client targeting explicit relay URL(s) with DHT
/// disabled (ideal for custom relays and deterministic offline tests).
///
/// # Errors
///
/// [`PkarrError::Build`] if any relay URL is invalid or the client cannot be
/// constructed.
pub fn pkarr_client_with_relays(relays: &[&str]) -> Result<PkarrClient, PkarrError> {
    let mut builder = PkarrClient::builder();
    builder.no_dht();
    builder
        .relays(relays)
        .map_err(|error| PkarrError::Build(error.to_string()))?;
    builder
        .build()
        .map_err(|error| PkarrError::Build(error.to_string()))
}

/// Build a signed Pkarr packet carrying `sealed` bytes as chunked hex TXT
/// records under `record_name`.
///
/// # Errors
///
/// [`PkarrError::Packet`] if the DNS packet cannot be signed.
pub fn build_txt_packet(
    seed: &[u8; 32],
    record_name: &str,
    sealed: &[u8],
    ttl: u32,
) -> Result<SignedPacket, PkarrError> {
    let keypair = Keypair::from_secret_key(seed);
    let name = DnsName::new(record_name).map_err(|error| PkarrError::Packet(error.to_string()))?;
    let encoded = hex::encode(sealed);
    let mut txt = TXT::new();
    for chunk in encoded.as_bytes().chunks(200) {
        let piece =
            std::str::from_utf8(chunk).map_err(|error| PkarrError::Packet(error.to_string()))?;
        txt = txt
            .with_string(piece)
            .map_err(|error| PkarrError::Packet(error.to_string()))?;
    }
    SignedPacket::builder()
        .txt(name, txt, ttl)
        .sign(&keypair)
        .map_err(|error| PkarrError::Packet(error.to_string()))
}

/// Extract and hex-decode the chunked TXT payload from a [`SignedPacket`].
fn extract_txt_bytes(packet: &SignedPacket, record_name: &str) -> Option<Vec<u8>> {
    let mut combined = String::new();
    for rr in packet.resource_records(record_name) {
        if let RData::TXT(txt) = &rr.rdata {
            for (key, val) in txt.iter_raw() {
                if let Ok(text) = std::str::from_utf8(key) {
                    combined.push_str(text);
                }
                if let Some(val) = val
                    && let Ok(text) = std::str::from_utf8(val)
                {
                    combined.push('=');
                    combined.push_str(text);
                }
            }
        }
    }
    if combined.is_empty() {
        return None;
    }
    hex::decode(combined.trim()).ok()
}

/// Publish an encrypted [`PairPayload`] to Pkarr under `code`'s deterministic
/// rendezvous keypair.
///
/// # Errors
///
/// [`PkarrError`] if packet construction or publishing fails.
pub async fn publish_short_code(
    code: &ShortCode,
    payload: &PairPayload,
    pkarr: &PkarrClient,
) -> Result<(), PkarrError> {
    let sealed = code.seal_pair_payload(payload);
    let seed = code.rendezvous_sign_seed();
    let packet = build_txt_packet(&seed, SHORT_CODE_RECORD_NAME, &sealed, SHORT_CODE_TTL_SECS)?;
    pkarr
        .publish(&packet)
        .await
        .map_err(|error| PkarrError::Publish(error.to_string()))?;
    Ok(())
}

/// Resolve and decrypt a [`PairPayload`] from Pkarr using `code`.
///
/// # Errors
///
/// [`PkarrError::NotFound`] if no packet exists yet, or another [`PkarrError`]
/// on network/decryption failure.
pub async fn resolve_short_code(
    code: &ShortCode,
    pkarr: &PkarrClient,
) -> Result<PairPayload, PkarrError> {
    let keypair = Keypair::from_secret_key(&code.rendezvous_sign_seed());
    let packet = match pkarr
        .resolve(&keypair.public_key(), ResolvePolicy::NetworkOnly)
        .await
    {
        Ok(packet) => packet,
        Err(ResolveError::NotFound) => return Err(PkarrError::NotFound),
        Err(error) => return Err(PkarrError::Resolve(error.to_string())),
    };
    let sealed = extract_txt_bytes(&packet, SHORT_CODE_RECORD_NAME)
        .ok_or(ShortCodeError::MalformedEnvelope)?;
    Ok(code.open_pair_payload(&sealed)?)
}

/// LAN fallback for `--relay off`: browse `_centraid-pair._udp.local.` for a
/// matching short-code TXT record and decrypt it.
///
/// # Errors
///
/// [`PkarrError`] if mDNS browsing fails or the discovered envelope is invalid.
pub fn resolve_short_code_mdns(
    code: &ShortCode,
    timeout: Duration,
) -> Result<Option<PairPayload>, PkarrError> {
    let daemon =
        mdns_sd::ServiceDaemon::new().map_err(|error| PkarrError::Mdns(error.to_string()))?;
    let receiver = daemon
        .browse(PAIR_MDNS_TYPE)
        .map_err(|error| PkarrError::Mdns(error.to_string()))?;
    let target_pk = hex::encode(code.rendezvous_public_key());
    let deadline = std::time::Instant::now() + timeout;
    let mut found = None;
    while let Some(remaining) = deadline.checked_duration_since(std::time::Instant::now()) {
        if remaining.is_zero() {
            break;
        }
        match receiver.recv_timeout(remaining) {
            Ok(mdns_sd::ServiceEvent::ServiceResolved(info)) => {
                let props = info.get_properties();
                if props.get_property_val_str("pk") != Some(target_pk.as_str()) {
                    continue;
                }
                let mut hex_data = String::new();
                for idx in 0..32 {
                    let key = format!("d{idx}");
                    match props.get_property_val_str(&key) {
                        Some(chunk) => hex_data.push_str(chunk),
                        None => break,
                    }
                }
                if let Ok(sealed) = hex::decode(hex_data) {
                    found = Some(code.open_pair_payload(&sealed)?);
                    break;
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let _ = daemon.shutdown();
    Ok(found)
}

/// Publish an encrypted [`DiscoveryRecord`] to Pkarr under the vault's
/// `k_backup`-derived keypair.
///
/// # Errors
///
/// [`PkarrError`] if randomness, packet signing, or publishing fails.
pub async fn publish_discovery(
    k_backup: &[u8; 32],
    record: &DiscoveryRecord,
    pkarr: &PkarrClient,
) -> Result<(), PkarrError> {
    let mut nonce = [0_u8; 24];
    rand::rngs::OsRng
        .try_fill_bytes(&mut nonce)
        .map_err(|error| PkarrError::Random(error.to_string()))?;
    let sealed = seal_discovery(k_backup, nonce, record);
    let seed = discovery_sign_seed(k_backup);
    let packet = build_txt_packet(&seed, DISCOVERY_RECORD_NAME, &sealed, DISCOVERY_TTL_SECS)?;
    pkarr
        .publish(&packet)
        .await
        .map_err(|error| PkarrError::Publish(error.to_string()))?;
    Ok(())
}

/// Resolve and decrypt the vault's [`DiscoveryRecord`] from Pkarr using only
/// `k_backup` (derived from the member's 24 words). Returns `Ok(None)` when no
/// discovery record has been published yet.
///
/// # Errors
///
/// [`PkarrError`] on network or decryption failure.
pub async fn resolve_discovery(
    k_backup: &[u8; 32],
    pkarr: &PkarrClient,
) -> Result<Option<DiscoveryRecord>, PkarrError> {
    let keypair = Keypair::from_secret_key(&discovery_sign_seed(k_backup));
    let packet = match pkarr
        .resolve(&keypair.public_key(), ResolvePolicy::NetworkOnly)
        .await
    {
        Ok(packet) => packet,
        Err(ResolveError::NotFound) => return Ok(None),
        Err(error) => return Err(PkarrError::Resolve(error.to_string())),
    };
    let sealed = extract_txt_bytes(&packet, DISCOVERY_RECORD_NAME)
        .ok_or(DiscoveryError::MalformedEnvelope)?;
    Ok(Some(open_discovery(k_backup, &sealed)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::discovery::{DISCOVERY_VERSION, DiscoveryGateway};
    use crate::rules::ids::{GatewayId, Secret};
    use crate::rules::payload::PAYLOAD_VERSION;

    #[test]
    fn signed_packet_round_trips_short_code_and_discovery_envelopes() {
        let code = ShortCode::generate([1, 2, 3, 4, 5]);
        let payload = PairPayload {
            v: PAYLOAD_VERSION,
            gw: GatewayId::from_bytes([0xaa; 32]),
            relay: Some("https://relay.example.com/".to_owned()),
            addrs: vec!["192.168.1.20:8443".to_owned()],
            secret: Secret::from_bytes([0xbb; 16]),
            exp_ms: 1_800_000_000_000,
            label: Some("Home NAS".to_owned()),
        };
        let sealed = code.seal_pair_payload(&payload);
        let packet = build_txt_packet(
            &code.rendezvous_sign_seed(),
            SHORT_CODE_RECORD_NAME,
            &sealed,
            SHORT_CODE_TTL_SECS,
        )
        .expect("builds packet");
        let extracted = extract_txt_bytes(&packet, SHORT_CODE_RECORD_NAME).expect("extracts TXT");
        assert_eq!(code.open_pair_payload(&extracted), Ok(payload));

        let k_backup = [0x44; 32];
        let record = DiscoveryRecord {
            v: DISCOVERY_VERSION,
            updated_ms: 1_800_000_000_000,
            gateways: vec![DiscoveryGateway {
                gw: GatewayId::from_bytes([0xcc; 32]),
                relay: Some("https://relay.example.com/".to_owned()),
                addrs: vec!["10.0.0.2:8443".to_owned()],
                label: Some("Studio".to_owned()),
            }],
        };
        let sealed_disc = seal_discovery(&k_backup, [0x77; 24], &record);
        let disc_packet = build_txt_packet(
            &discovery_sign_seed(&k_backup),
            DISCOVERY_RECORD_NAME,
            &sealed_disc,
            DISCOVERY_TTL_SECS,
        )
        .expect("builds discovery packet");
        let extracted_disc =
            extract_txt_bytes(&disc_packet, DISCOVERY_RECORD_NAME).expect("extracts discovery");
        assert_eq!(open_discovery(&k_backup, &extracted_disc), Ok(record));
    }
}
