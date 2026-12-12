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

/// What `pair` prints: the code first and large, which is the way to pair, then the QR for when
/// the code does not work, the pairing text it stands for, and when it stops working.
#[must_use]
pub fn payload_lines(payload: &PairPayload, code: &ShortCode) -> Vec<String> {
    let text = payload.to_json();
    let spaced: String = code
        .format()
        .chars()
        .map(|c| c.to_string())
        .collect::<Vec<_>>()
        .join(" ");
    let width = spaced.chars().count() + 6;
    let rule = "─".repeat(width);
    let mut lines = vec![
        format!("┌{rule}┐"),
        format!("│   {spaced}   │"),
        format!("└{rule}┘"),
        "Type this code on your phone. If it does not work, scan the QR code below.".to_owned(),
    ];
    if let Some(label) = &payload.label {
        lines.push(format!("name      {label}"));
    }
    match qr::render(&text) {
        Ok(rendered) => lines.push(rendered),
        Err(error) => lines.push(format!("(no QR: {error}; paste the `pair` line instead)")),
    }
    lines.push(format!("pair      {text}"));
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
    fn the_code_prints_first_and_large_and_the_qr_after_it_with_one_line_saying_which_to_use() {
        use crate::rules::ids::{GatewayId, Secret};
        use crate::rules::payload::PAYLOAD_VERSION;
        let payload = PairPayload {
            relay_custom: None,
            v: PAYLOAD_VERSION,
            gw: GatewayId::from_bytes([0x42; 32]),
            relay: None,
            addrs: vec!["192.168.1.10:8443".to_owned()],
            secret: Secret::from_bytes([0x77; 16]),
            exp_ms: 1_800_000_000_000,
            label: Some("Home Box".to_owned()),
        };
        let code = ShortCode::generate([0x01, 0x23, 0x45, 0x67, 0x89]);
        let lines = payload_lines(&payload, &code);
        let spaced = code
            .format()
            .chars()
            .map(|c| c.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(lines[1].contains(&spaced), "{lines:?}");
        let use_line = lines
            .iter()
            .position(|line| line.starts_with("Type this code on your phone"))
            .expect("one line says which to use");
        let qr_at = lines
            .iter()
            .position(|line| line.contains('█') || line.contains('▀') || line.contains('▄'))
            .expect("the QR is printed");
        assert!(
            lines[1..3].len() == 2 && use_line == 3 && qr_at > use_line,
            "{lines:?}"
        );
        assert!(lines.iter().any(|line| line.starts_with("pair      {")));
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
