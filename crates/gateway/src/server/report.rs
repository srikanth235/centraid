//! What the gateway's terminal says (#1080).
//!
//! Strings only; the binary prints them. A headless gateway has a terminal
//! and nothing else, so these lines are its whole interface to the member:
//! the pairing payload, its QR and short code, the safety number when a phone
//! pairs, and what `pairings` lists.
//!
//! # THE SAFETY NUMBER
//!
//! The digits a member may compare between the phone and the gateway are
//! `centraid_identity::safety_number_of_bytes` over the vault's identity key
//! (its id) and the gateway's 32-byte Ed25519 `EndpointId` ([`GatewayId`]),
//! the one function both screens render with.

use crate::rules::engine::Pairing;
use crate::rules::ids::{GatewayId, TokenHash, VaultId};
use crate::rules::payload::PairPayload;
use crate::rules::short_code::ShortCode;
use crate::rules::wire::PairKind;
use crate::server::Event;
use crate::server::qr;

/// A moment as the terminal prints it: UTC, to the minute.
#[must_use]
pub fn utc(ms: i64) -> String {
    jiff::Timestamp::from_millisecond(ms).map_or_else(
        |_| format!("{ms} ms"),
        |at| at.strftime("%Y-%m-%d %H:%M UTC").to_string(),
    )
}

/// A vault as the terminal names it: the first eight hex of its id.
#[must_use]
pub fn short(vault: &VaultId) -> String {
    format!("{}…", &vault.hex()[..8])
}

/// The safety number's digits for this vault on this gateway, twelve groups
/// of five.
#[must_use]
pub fn safety_digits(vault: &VaultId, gateway: &GatewayId) -> String {
    centraid_identity::safety_number_of_bytes(vault.as_bytes(), gateway.as_bytes()).grouped()
}

/// The `safety` line.
#[must_use]
pub fn safety_line(vault: &VaultId, gateway: &GatewayId) -> String {
    format!("safety    {}", safety_digits(vault, gateway))
}

/// What `serve` prints when a pairing lands.
#[must_use]
pub fn event_lines(event: &Event, gateway: &GatewayId) -> Vec<String> {
    match event {
        Event::Paired {
            vault,
            kind,
            epoch,
            label,
        } => {
            let how = match kind {
                PairKind::Secret => "paired with a pairing secret",
                PairKind::Claim => "claimed by its identity key",
                PairKind::Read => "granted reads by its identity key",
            };
            vec![
                format!(
                    "paired    vault {} {how}, epoch {epoch}, {:?}",
                    short(vault),
                    label
                ),
                safety_line(vault, gateway),
            ]
        }
    }
}

/// What `pairings` prints for one vault.
#[must_use]
pub fn pairing_lines(pairing: &Pairing, gateway: &GatewayId) -> Vec<String> {
    let vault = &pairing.vault;
    let mut lines = vec![format!(
        "vault     {}  writer epoch {}  paired {}{}",
        short(&vault.vault),
        vault.writer_epoch,
        utc(vault.paired_at_ms),
        vault
            .moved_at_ms
            .map(|at| format!("  moved {}", utc(at)))
            .unwrap_or_default()
    )];
    lines.push(format!("  {}", safety_line(&vault.vault, gateway)));
    if let Some(since) = vault.frozen_at_ms {
        lines.push(format!(
            "  frozen  since {}: writes are refused and nothing is purged",
            utc(since)
        ));
    }
    match &pairing.head {
        Some(head) => lines.push(format!(
            "  head    {}…  taken {}  set {}",
            &head.name.hex()[..8],
            utc(head.taken_at_ms),
            utc(head.set_at_ms)
        )),
        None => lines.push("  head    none yet".to_owned()),
    }
    for token in &pairing.tokens {
        let standing = if token.epoch == vault.writer_epoch {
            "writes"
        } else {
            "reads only"
        };
        lines.push(format!(
            "  token   {}  epoch {}  {}  {:?}  {}  ({standing})",
            token_id(&token.hash),
            token.epoch,
            token.kind.as_str(),
            token.label,
            utc(token.created_at_ms)
        ));
    }
    lines
}

/// The id `pairings` prints for a token and `pairings revoke` takes: the first
/// 12 hex characters of its hash.
#[must_use]
pub fn token_id(hash: &TokenHash) -> String {
    hash.hex()[..TOKEN_ID_HEX].to_owned()
}

/// How many hex characters of a token's hash name it to an operator.
pub const TOKEN_ID_HEX: usize = 12;

/// What `pair` prints: the payload, its QR and when it stops working.
#[must_use]
pub fn payload_lines(payload: &PairPayload) -> Vec<String> {
    payload_lines_with_code(payload, None)
}

/// What `pair` prints when a short code was also minted: the payload, the
/// short code `XXXX-XXXX`, its QR and when it stops working.
#[must_use]
pub fn payload_lines_with_code(
    payload: &PairPayload,
    short_code: Option<&ShortCode>,
) -> Vec<String> {
    let text = payload.to_json();
    let mut lines = vec![format!("pair      {text}")];
    if let Some(code) = short_code {
        lines.push(format!("code      {}", code.format()));
    }
    if let Some(label) = &payload.label {
        lines.push(format!("name      {label}"));
    }
    match qr::render(&text) {
        Ok(rendered) => lines.push(rendered),
        Err(error) => lines.push(format!("(no QR: {error}; paste the `pair` line instead)")),
    }
    lines.push(format!(
        "Good for one phone, once, until {}. The phone authenticates the gateway's EndpointId directly.",
        utc(payload.exp_ms)
    ));
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(seed: u8) -> [u8; 32] {
        ed25519_dalek::SigningKey::from_bytes(&[seed; 32])
            .verifying_key()
            .to_bytes()
    }

    #[test]
    fn the_printed_safety_number_is_the_one_both_ends_compute() {
        let vault = VaultId::from_bytes(key(3));
        let gw = GatewayId::from_bytes(key(7));
        let expected =
            centraid_identity::safety_number_of_bytes(vault.as_bytes(), gw.as_bytes()).grouped();
        assert_eq!(safety_line(&vault, &gw), format!("safety    {expected}"));
        assert_eq!(
            centraid_identity::safety_number_of_bytes(gw.as_bytes(), vault.as_bytes()).grouped(),
            expected,
            "the number does not depend on which side is first"
        );
        assert_eq!(expected.len(), 12 * 5 + 11, "twelve groups of five");
    }

    #[test]
    fn a_moment_prints_in_utc_words() {
        assert_eq!(utc(1_790_674_539_189), "2026-09-29 09:35 UTC");
    }
}
