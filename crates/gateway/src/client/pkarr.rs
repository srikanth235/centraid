//! Pkarr rendezvous & 24-words-only encrypted discovery client helpers.
//!
//! - Short pairing codes (`XXXX-XXXX`): publish and resolve encrypted `CP1`
//!   [`PairPayload`] records via Pkarr, with a local mDNS fallback
//!   (`_centraid-pair._udp.local.`) for `--relay off` LANs.
//! - Vault gateway discovery (`CD2`): publish and resolve a compact
//!   [`DiscoverySlot`] (`0`) derived solely from
//!   `k_backup` (the member's 24 words), encoded as binary + base64url TXT
//!   records strictly under the 1,000-byte Pkarr `SignedPacket` budget.

use std::time::Duration;

use bytes::Bytes;
use pkarr::dns::Name as DnsName;
use pkarr::dns::rdata::{RData, TXT};
use pkarr::errors::ResolveError;
use pkarr::{Client as PkarrClient, Keypair, PublicKey, ResolvePolicy, SignedPacket, Timestamp};
use rand::TryRngCore as _;

use crate::rules::discovery::{
    DiscoveryError, DiscoverySlot, MAX_DISCOVERY_PACKET_BYTES, MAX_DISCOVERY_SLOTS,
    decode_base64url, encode_base64url, open_discovery_slot, seal_discovery_slot, slot_sign_seed,
};
use crate::rules::payload::PairPayload;
use crate::rules::short_code::{ShortCode, ShortCodeError, hour_of};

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
    #[error(
        "discovery packet is {size} bytes, exceeding the {limit}-byte Pkarr SignedPacket budget"
    )]
    PacketTooLarge { size: usize, limit: usize },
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
    let mut builder = PkarrClient::builder();
    builder.reqwest_client(embedded_roots_http_client()?);
    builder
        .build()
        .map_err(|error| PkarrError::Build(error.to_string()))
}

/// Use the configured relays exclusively, or fall back to the usual relays when DHT setup stalls.
///
/// # Errors
/// Returns a build error if the configured discovery client cannot be created.
pub async fn phone_pkarr_client(relays: Option<&[String]>) -> Result<PkarrClient, PkarrError> {
    if let Some(relays) = relays {
        let urls: Vec<_> = relays.iter().map(String::as_str).collect();
        return pkarr_client_with_relays(&urls);
    }

    // Mainline resolves its bootstrap hosts synchronously. Never hold up a phone or
    // its runtime's shutdown on the OS resolver. A stalled build owns the sole permit
    // until it exits, so retries can still use the default HTTPS relays.
    static BOOTSTRAP: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
    if let Some(Ok(client)) = bootstrap(&BOOTSTRAP, default_pkarr_client).await {
        return Ok(client);
    }
    let mut builder = PkarrClient::builder();
    builder
        .no_dht()
        .reqwest_client(embedded_roots_http_client()?);
    builder
        .build()
        .map_err(|error| PkarrError::Build(error.to_string()))
}

async fn bootstrap<T: Send + 'static>(
    slots: &'static tokio::sync::Semaphore,
    build: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let permit = slots.try_acquire().ok()?;
    let (send, ready) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("centraid-discovery".to_owned())
        .spawn(move || {
            let client = build();
            drop(permit);
            let _ = send.send(client);
        })
        .ok()?;
    tokio::time::timeout(Duration::from_secs(1), ready)
        .await
        .ok()?
        .ok()
}

/// The gateway's own Pkarr client, which verifies relays against its machine's trust store.
///
/// # Errors
///
/// [`PkarrError::Build`] if the client cannot be constructed.
pub fn gateway_pkarr_client() -> Result<PkarrClient, PkarrError> {
    PkarrClient::builder()
        .build()
        .map_err(|error| PkarrError::Build(error.to_string()))
}

// reqwest's default verifier is the platform's, which panics on Android unless Java
// initialises it; the phone therefore carries its own roots.
fn embedded_roots_http_client() -> Result<reqwest::Client, PkarrError> {
    let tls = iroh::tls::CaTlsConfig::embedded()
        .client_config(crate::pq_crypto_provider())
        .map_err(|error| PkarrError::Build(error.to_string()))?;
    reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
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
    builder.reqwest_client(embedded_roots_http_client()?);
    builder
        .relays(relays)
        .map_err(|error| PkarrError::Build(error.to_string()))?;
    builder
        .build()
        .map_err(|error| PkarrError::Build(error.to_string()))
}

/// Build a signed Pkarr packet carrying `sealed` bytes as chunked hex TXT
/// records under `record_name` (used by short-code pairing).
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
    let encoded = hex::encode(sealed);
    build_encoded_txt_packet(seed, record_name, &encoded, ttl, None)
}

fn build_encoded_txt_packet(
    seed: &[u8; 32],
    record_name: &str,
    encoded: &str,
    ttl: u32,
    timestamp: Option<Timestamp>,
) -> Result<SignedPacket, PkarrError> {
    let keypair = Keypair::from_secret_key(seed);
    let name = DnsName::new(record_name).map_err(|error| PkarrError::Packet(error.to_string()))?;
    let mut txt = TXT::new();
    for chunk in encoded.as_bytes().chunks(250) {
        let piece =
            std::str::from_utf8(chunk).map_err(|error| PkarrError::Packet(error.to_string()))?;
        txt = txt
            .with_string(piece)
            .map_err(|error| PkarrError::Packet(error.to_string()))?;
    }
    let mut builder = SignedPacket::builder().txt(name, txt, ttl);
    if let Some(ts) = timestamp {
        builder = builder.timestamp(ts);
    }
    builder
        .sign(&keypair)
        .map_err(|error| PkarrError::Packet(error.to_string()))
}

/// Extract concatenated raw TXT character strings under `record_name`.
fn extract_txt_string(packet: &SignedPacket, record_name: &str) -> Option<String> {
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
    Some(combined)
}

/// Extract and hex-decode the chunked TXT payload from a [`SignedPacket`].
fn extract_txt_bytes(packet: &SignedPacket, record_name: &str) -> Option<Vec<u8>> {
    let combined = extract_txt_string(packet, record_name)?;
    hex::decode(combined.trim()).ok()
}

/// Extract and base64url-decode the chunked TXT payload from a [`SignedPacket`].
fn extract_txt_base64url(packet: &SignedPacket, record_name: &str) -> Option<Vec<u8>> {
    let combined = extract_txt_string(packet, record_name)?;
    decode_base64url(combined.trim()).ok()
}

/// Parse and cryptographically verify raw [`SignedPacket::as_bytes`] bytes
/// (`<32 pubkey><64 sig><8 timestamp><dns packet>`) without needing any private
/// signing key.
///
/// # Errors
///
/// [`PkarrError::Packet`] if truncated, malformed, or signature verification fails.
pub fn parse_signed_packet_bytes(bytes: &[u8]) -> Result<SignedPacket, PkarrError> {
    if bytes.len() < 32 {
        return Err(PkarrError::Packet(
            "signed packet shorter than 32 bytes".to_owned(),
        ));
    }
    let pk_arr: &[u8; 32] = bytes[..32]
        .try_into()
        .map_err(|_| PkarrError::Packet("invalid public key slice".to_owned()))?;
    let public_key =
        PublicKey::try_from(pk_arr).map_err(|error| PkarrError::Packet(error.to_string()))?;
    let payload = Bytes::copy_from_slice(&bytes[32..]);
    SignedPacket::from_relay_payload(&public_key, &payload)
        .map_err(|error| PkarrError::Packet(error.to_string()))
}

/// The UTC hour number now, by the system clock: what a code issued now is salted with.
#[must_use]
pub fn current_hour() -> u64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
        });
    hour_of(now)
}

/// The hours a phone tries, newest first: a code issued late in an hour is read early in the next.
#[must_use]
pub fn hours_to_try() -> [u64; 2] {
    let now = current_hour();
    [now, now.saturating_sub(1)]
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
    publish_short_code_for_hour(code, payload, pkarr, current_hour()).await
}

/// [`publish_short_code`] salted with an explicit hour: a code issued in the hour before the phone
/// reads it.
///
/// # Errors
///
/// [`PkarrError`] if packet construction or publishing fails.
pub async fn publish_short_code_for_hour(
    code: &ShortCode,
    payload: &PairPayload,
    pkarr: &PkarrClient,
    hour: u64,
) -> Result<(), PkarrError> {
    let sealed = code.seal_pair_payload(payload, hour);
    let seed = code.rendezvous_sign_seed(hour);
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
    let mut last = PkarrError::NotFound;
    for hour in hours_to_try() {
        let keypair = Keypair::from_secret_key(&code.rendezvous_sign_seed(hour));
        let packet = match pkarr
            .resolve(&keypair.public_key(), ResolvePolicy::NetworkOnly)
            .await
        {
            Ok(packet) => packet,
            Err(ResolveError::NotFound) => continue,
            Err(error) => {
                last = PkarrError::Resolve(error.to_string());
                continue;
            }
        };
        let sealed = extract_txt_bytes(&packet, SHORT_CODE_RECORD_NAME)
            .ok_or(ShortCodeError::MalformedEnvelope)?;
        return Ok(code.open_pair_payload(&sealed, hour)?);
    }
    Err(last)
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
    let targets = hours_to_try().map(|hour| (hour, hex::encode(code.rendezvous_public_key(hour))));
    let deadline = std::time::Instant::now() + timeout;
    let mut found = None;
    while let Some(remaining) = deadline.checked_duration_since(std::time::Instant::now()) {
        if remaining.is_zero() {
            break;
        }
        match receiver.recv_timeout(remaining) {
            Ok(mdns_sd::ServiceEvent::ServiceResolved(info)) => {
                let props = info.get_properties();
                let Some((hour, _)) = targets
                    .iter()
                    .find(|(_, key)| props.get_property_val_str("pk") == Some(key.as_str()))
                else {
                    continue;
                };
                let mut hex_data = String::new();
                for idx in 0..32 {
                    let key = format!("d{idx}");
                    match props.get_property_val_str(&key) {
                        Some(chunk) => hex_data.push_str(chunk),
                        None => break,
                    }
                }
                if let Ok(sealed) = hex::decode(hex_data) {
                    found = Some(code.open_pair_payload(&sealed, *hour)?);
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

/// Build and sign a `CD2` [`SignedPacket`] for one [`DiscoverySlot`], enforcing
/// the strict `< 1,000`-byte `SignedPacket` wire budget.
///
/// # Errors
///
/// [`PkarrError::PacketTooLarge`] if the signed packet reaches or exceeds 1,000 bytes.
pub fn build_discovery_slot_packet(
    k_backup: &[u8; 32],
    slot: &DiscoverySlot,
) -> Result<SignedPacket, PkarrError> {
    let mut nonce = [0_u8; 24];
    rand::rngs::OsRng
        .try_fill_bytes(&mut nonce)
        .map_err(|error| PkarrError::Random(error.to_string()))?;
    build_discovery_slot_packet_with_nonce(k_backup, nonce, slot, None)
}

/// Build a `CD2` [`SignedPacket`] with explicit nonce and optional timestamp
/// (used for deterministic tests and backdated re-announcement checks).
///
/// # Errors
///
/// [`PkarrError::PacketTooLarge`] if the signed packet reaches or exceeds 1,000 bytes.
pub fn build_discovery_slot_packet_with_nonce(
    k_backup: &[u8; 32],
    nonce: [u8; 24],
    slot: &DiscoverySlot,
    timestamp: Option<Timestamp>,
) -> Result<SignedPacket, PkarrError> {
    let sealed = seal_discovery_slot(k_backup, nonce, slot)?;
    let encoded = encode_base64url(&sealed);
    if encoded.len() >= MAX_DISCOVERY_PACKET_BYTES {
        return Err(PkarrError::PacketTooLarge {
            size: encoded.len(),
            limit: MAX_DISCOVERY_PACKET_BYTES,
        });
    }
    let seed = slot_sign_seed(k_backup, slot.slot);
    let packet = build_encoded_txt_packet(
        &seed,
        DISCOVERY_RECORD_NAME,
        &encoded,
        DISCOVERY_TTL_SECS,
        timestamp,
    )?;
    let wire_len = packet.as_bytes().len();
    if wire_len >= MAX_DISCOVERY_PACKET_BYTES {
        return Err(PkarrError::PacketTooLarge {
            size: wire_len,
            limit: MAX_DISCOVERY_PACKET_BYTES,
        });
    }
    Ok(packet)
}

/// Build, sign, and publish one [`DiscoverySlot`] to Pkarr, returning the
/// signed packet so the phone can upload its opaque bytes to the gateway for
/// hourly re-announcement.
///
/// # Errors
///
/// [`PkarrError`] if randomness, signing, budget enforcement, or publishing fails.
pub async fn publish_discovery_slot(
    k_backup: &[u8; 32],
    slot: &DiscoverySlot,
    pkarr: &PkarrClient,
) -> Result<SignedPacket, PkarrError> {
    let packet = build_discovery_slot_packet(k_backup, slot)?;
    pkarr
        .publish(&packet)
        .await
        .map_err(|error| PkarrError::Publish(error.to_string()))?;
    Ok(packet)
}

/// Re-announce opaque [`SignedPacket::as_bytes`] bytes via Pkarr without any
/// signing or decryption key.
///
/// # Errors
///
/// [`PkarrError`] if the bytes are not a valid signed packet or publishing fails.
pub async fn publish_raw_discovery_packet(
    packet_bytes: &[u8],
    pkarr: &PkarrClient,
) -> Result<(), PkarrError> {
    let packet = parse_signed_packet_bytes(packet_bytes)?;
    pkarr
        .publish(&packet)
        .await
        .map_err(|error| PkarrError::Publish(error.to_string()))?;
    Ok(())
}

/// Resolve and decrypt one [`DiscoverySlot`] (`0`) from Pkarr using only
/// `k_backup`. Returns `Ok(None)` when the slot has no published packet.
///
/// # Errors
///
/// [`PkarrError`] on invalid slot, network, or decryption failure.
pub async fn resolve_discovery_slot(
    k_backup: &[u8; 32],
    slot: u8,
    pkarr: &PkarrClient,
) -> Result<Option<DiscoverySlot>, PkarrError> {
    if slot >= MAX_DISCOVERY_SLOTS {
        return Err(DiscoveryError::InvalidSlot(slot).into());
    }
    let keypair = Keypair::from_secret_key(&slot_sign_seed(k_backup, slot));
    let packet = match pkarr
        .resolve(&keypair.public_key(), ResolvePolicy::NetworkOnly)
        .await
    {
        Ok(packet) => packet,
        Err(ResolveError::NotFound) => return Ok(None),
        Err(error) => return Err(PkarrError::Resolve(error.to_string())),
    };
    let sealed = extract_txt_base64url(&packet, DISCOVERY_RECORD_NAME)
        .ok_or(DiscoveryError::MalformedEnvelope)?;
    Ok(Some(open_discovery_slot(k_backup, slot, &sealed)?))
}

/// Resolve and decrypt the vault's `CD2` discovery slot (`0`) using only `k_backup`.
///
/// # Errors
///
/// [`PkarrError`] on network or decryption failure.
pub async fn resolve_all_discovery_slots(
    k_backup: &[u8; 32],
    pkarr: &PkarrClient,
) -> Result<Vec<DiscoverySlot>, PkarrError> {
    Ok(resolve_discovery_slot(k_backup, 0, pkarr)
        .await?
        .into_iter()
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::discovery::DISCOVERY_VERSION;
    use crate::rules::ids::{GatewayId, Secret};
    use crate::rules::payload::PAYLOAD_VERSION;

    #[tokio::test]
    async fn a_cancelled_discovery_cannot_pile_up_blocked_dns_workers() {
        static SLOT: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);
        let (release, blocked) = std::sync::mpsc::channel();
        let mut first = Box::pin(bootstrap(&SLOT, move || blocked.recv()));
        tokio::select! {
            biased;
            _ = &mut first => panic!("the resolver is still blocked"),
            () = std::future::ready(()) => {}
        }
        drop(first);
        let retry = bootstrap(&SLOT, || panic!("a second worker started")).await;
        assert!(retry.is_none());
        release.send(()).expect("the resolver is waiting");
        drop(
            SLOT.acquire()
                .await
                .expect("the worker returned its permit"),
        );
        assert_eq!(bootstrap(&SLOT, || 42).await, Some(42));
    }

    #[test]
    fn signed_packet_round_trips_short_code_and_cd2_discovery_slot() {
        let code = ShortCode::generate([1, 2, 3, 4, 5]);
        let payload = PairPayload {
            relay_custom: None,
            v: PAYLOAD_VERSION,
            gw: GatewayId::from_bytes([0xaa; 32]),
            relay: Some("https://relay.example.com/".to_owned()),
            addrs: vec!["192.168.1.20:8443".to_owned()],
            secret: Secret::from_bytes([0xbb; 16]),
            exp_ms: 1_800_000_000_000,
            label: Some("Home NAS".to_owned()),
        };
        let sealed = code.seal_pair_payload(&payload, 7);
        let packet = build_txt_packet(
            &code.rendezvous_sign_seed(7),
            SHORT_CODE_RECORD_NAME,
            &sealed,
            SHORT_CODE_TTL_SECS,
        )
        .expect("builds packet");
        let extracted = extract_txt_bytes(&packet, SHORT_CODE_RECORD_NAME).expect("extracts TXT");
        assert_eq!(code.open_pair_payload(&extracted, 7), Ok(payload));

        let k_backup = [0x44; 32];
        let slot = DiscoverySlot {
            v: DISCOVERY_VERSION,
            slot: 0,
            updated_ms: 1_800_000_000_000,
            active: true,
            gw: GatewayId::from_bytes([0xcc; 32]),
            relay_custom: false,
            relay: Some("https://relay.example.com/".to_owned()),
            addrs: vec!["10.0.0.2:8443".to_owned()],
        };
        let disc_packet =
            build_discovery_slot_packet_with_nonce(&k_backup, [0x77; 24], &slot, None)
                .expect("builds CD2 discovery packet");
        assert!(disc_packet.as_bytes().len() < MAX_DISCOVERY_PACKET_BYTES);
        let reparsed = parse_signed_packet_bytes(disc_packet.as_bytes()).expect("reparses");
        let extracted_disc =
            extract_txt_base64url(&reparsed, DISCOVERY_RECORD_NAME).expect("extracts discovery");
        assert_eq!(open_discovery_slot(&k_backup, 0, &extracted_disc), Ok(slot));
    }

    #[test]
    fn worst_case_relay_and_announce_hints_fit_under_1000_byte_budget() {
        let k_backup = [0x91; 32];
        let slot = DiscoverySlot {
            v: DISCOVERY_VERSION,
            slot: 0,
            updated_ms: 1_800_000_000_000,
            active: true,
            gw: GatewayId::from_bytes([0xde; 32]),
            relay_custom: true,
            relay: Some(
                "https://relay-us-east-1.home-backup-gateway.centraid.example.com:8443/v1/relay"
                    .to_owned(),
            ),
            addrs: vec![
                "gateway-home-nas-01.tailnet-abc123.ts.net:8443".to_owned(),
                "[2001:0db8:85a3:0000:0000:8a2e:0370:7334]:8443".to_owned(),
                "192.168.100.250:8443".to_owned(),
                "10.20.30.40:8443".to_owned(),
                "backup.my-personal-domain.example.org:443".to_owned(),
            ],
        };
        let packet = build_discovery_slot_packet_with_nonce(&k_backup, [0x22; 24], &slot, None)
            .expect("worst-case realistic slot must fit under 1000 bytes");
        assert!(
            packet.as_bytes().len() < MAX_DISCOVERY_PACKET_BYTES,
            "packet len {} >= {}",
            packet.as_bytes().len(),
            MAX_DISCOVERY_PACKET_BYTES
        );
        let extracted =
            extract_txt_base64url(&packet, DISCOVERY_RECORD_NAME).expect("extracts TXT");
        assert_eq!(open_discovery_slot(&k_backup, 0, &extracted), Ok(slot));
    }

    #[test]
    fn oversized_discovery_slot_is_rejected_by_packet_budget() {
        let k_backup = [0x92; 32];
        let huge = DiscoverySlot {
            v: DISCOVERY_VERSION,
            slot: 0,
            updated_ms: 1_800_000_000_000,
            active: true,
            gw: GatewayId::from_bytes([0xab; 32]),
            relay_custom: true,
            relay: Some(format!("https://{}.example.com/", "a".repeat(200))),
            addrs: (0..12)
                .map(|i| format!("very-long-gateway-hostname-{i:02}.internal.example.com:8443"))
                .collect(),
        };
        let err = build_discovery_slot_packet_with_nonce(&k_backup, [0x33; 24], &huge, None)
            .expect_err("oversized slot must be rejected");
        assert!(matches!(err, PkarrError::PacketTooLarge { .. }), "{err:?}");
    }
}
