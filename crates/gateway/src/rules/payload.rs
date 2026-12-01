//! The pairing payload: what `pair` prints and the phone scans (#1080).
//!
//! # FORMAT DECISION — THE QR'S TEXT
//!
//! The QR carries exactly this JSON, UTF-8, keys in this order:
//!
//! ```text
//! {"v":3,"gw":"<64 hex>","relay":"<https://...>","addrs":["<host>:<port>",…],
//!  "secret":"<32 hex>","exp_ms":<integer>,"label":"<optional>"}
//! ```
//!
//! `gw` is the gateway's 32-byte Ed25519 iroh `EndpointId` (authenticated
//! directly by iroh's TLS 1.3 handshake and signed into every claim); `relay`
//! is the optional iroh relay URL (`None` when `--relay off`); `addrs` are
//! optional direct `host:port` hints (may be empty when `relay` is `Some`);
//! `secret` admits one new vault; `exp_ms` is when the secret stops working, on
//! the gateway's clock.
//!
//! Parsing refuses rather than half-accepts: an unknown `v`, neither a relay
//! nor a direct address, an invalid relay URL, an address that is not
//! `host:port`, or any identifier off its exact length is no payload at all.

use serde::{Deserialize, Serialize};

use crate::rules::ids::{GatewayId, Secret};
use crate::rules::limits::MAX_LABEL_BYTES;

/// The payload version this build mints and accepts.
pub const PAYLOAD_VERSION: u32 = 3;

/// The most addresses one payload carries; past this a QR stops being
/// scannable at a terminal's font size.
pub const MAX_ADDRS: usize = 8;

/// The QR's content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairPayload {
    pub v: u32,
    pub gw: GatewayId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_custom: Option<bool>,
    #[serde(default)]
    pub addrs: Vec<String>,
    pub secret: Secret,
    pub exp_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// A payload that is not one.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PayloadError {
    #[error("not a pairing payload: {0}")]
    Malformed(String),
    #[error("pairing payload version {0}; this build reads {PAYLOAD_VERSION}")]
    Version(u32),
    #[error("the pairing payload names no usable address or relay")]
    Addresses,
}

impl PairPayload {
    /// The text the QR encodes.
    #[must_use]
    pub fn to_json(&self) -> String {
        // A struct of plain fields always serialises.
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Read a scanned or pasted payload. Surrounding whitespace is tolerated;
    /// nothing else is.
    ///
    /// # Errors
    ///
    /// [`PayloadError`] for anything that is not a version-3 payload with a
    /// valid relay URL and/or up to [`MAX_ADDRS`] well-formed addresses.
    pub fn parse(text: &str) -> Result<Self, PayloadError> {
        let payload: Self = serde_json::from_str(text.trim())
            .map_err(|error| PayloadError::Malformed(error.to_string()))?;
        if payload.v != PAYLOAD_VERSION {
            return Err(PayloadError::Version(payload.v));
        }
        if let Some(relay) = &payload.relay
            && !is_relay_url(relay)
        {
            return Err(PayloadError::Addresses);
        }
        if (payload.relay.is_none() && payload.addrs.is_empty())
            || payload.addrs.len() > MAX_ADDRS
            || !payload.addrs.iter().all(|addr| is_host_port(addr))
        {
            return Err(PayloadError::Addresses);
        }
        if let Some(label) = &payload.label
            && (label.len() > MAX_LABEL_BYTES || label.chars().any(char::is_control))
        {
            return Err(PayloadError::Malformed("invalid gateway label".to_owned()));
        }
        Ok(payload)
    }

    /// Has the secret's day passed? Exclusive at the edge, matching the
    /// gateway's own check, so the two cannot disagree by a millisecond.
    #[must_use]
    pub const fn is_expired(&self, now_ms: i64) -> bool {
        now_ms >= self.exp_ms
    }
}

/// An `https://` or `http://` relay URL with a non-empty host and no
/// whitespace or control characters.
#[must_use]
pub fn is_relay_url(url: &str) -> bool {
    if url.len() > 255 || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let Some(rest) = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
    else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    if let Some(bracketed) = authority.strip_prefix('[') {
        let Some((ip, tail)) = bracketed.split_once(']') else {
            return false;
        };
        if ip.parse::<core::net::Ipv6Addr>().is_err() {
            return false;
        }
        match tail {
            "" => true,
            port_part => port_part
                .strip_prefix(':')
                .and_then(|p| p.parse::<u16>().ok())
                .is_some_and(|p| p != 0),
        }
    } else if let Some((host, port)) = authority.rsplit_once(':') {
        !host.is_empty() && !host.contains(':') && port.parse::<u16>().is_ok_and(|p| p != 0)
    } else {
        !authority.is_empty()
    }
}

/// `host:port`, where host is a name, an IPv4 address or a bracketed IPv6
/// address, and the port is not zero.
#[must_use]
pub fn is_host_port(addr: &str) -> bool {
    if addr.len() > 255 || addr.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    let Some((host, port)) = addr.rsplit_once(':') else {
        return false;
    };
    let port_ok = port.parse::<u16>().is_ok_and(|port| port != 0);
    let host_ok = if let Some(inner) = host.strip_prefix('[') {
        inner
            .strip_suffix(']')
            .is_some_and(|ip| ip.parse::<core::net::Ipv6Addr>().is_ok())
    } else {
        !host.is_empty() && !host.contains(':')
    };
    port_ok && host_ok
}

#[cfg(test)]
mod tests {
    use super::*;

    fn payload() -> PairPayload {
        PairPayload {
            relay_custom: None,
            v: PAYLOAD_VERSION,
            gw: GatewayId::from_bytes([0xa1; 32]),
            relay: Some("https://use1-1.relay.n0.iroh-canary.iroh.link/".to_owned()),
            addrs: vec![
                "192.168.1.20:8443".to_owned(),
                "[fd00::20]:8443".to_owned(),
                "ada-laptop.local:8443".to_owned(),
            ],
            secret: Secret::from_bytes([0xc3; 16]),
            exp_ms: 1_790_000_000_000,
            label: None,
        }
    }

    #[test]
    fn a_payload_round_trips_through_its_text() {
        let text = payload().to_json();
        assert!(text.starts_with(r#"{"v":3,"gw":""#), "{text}");
        assert!(!text.contains("\"label\""), "{text}");
        assert_eq!(PairPayload::parse(&format!("  {text}\n")), Ok(payload()));

        let mut named = payload();
        named.label = Some("Home NAS".to_owned());
        let named_text = named.to_json();
        assert!(named_text.contains(r#""label":"Home NAS""#), "{named_text}");
        assert_eq!(PairPayload::parse(&named_text), Ok(named));

        // Relay-only (empty addrs) is valid.
        let mut relay_only = payload();
        relay_only.addrs.clear();
        assert_eq!(PairPayload::parse(&relay_only.to_json()), Ok(relay_only));

        // Direct-only (no relay) is valid.
        let mut direct_only = payload();
        direct_only.relay = None;
        assert_eq!(PairPayload::parse(&direct_only.to_json()), Ok(direct_only));
    }

    /// Each of these is a payload a lenient parser would half-accept.
    #[test]
    fn every_malformed_payload_is_refused() {
        let good = serde_json::to_value(payload()).expect("serialises");
        let with = |key: &str, value: serde_json::Value| {
            let mut changed = good.clone();
            changed[key] = value;
            changed.to_string()
        };
        assert_eq!(
            PairPayload::parse(&with("v", 2.into())),
            Err(PayloadError::Version(2))
        );
        // Neither relay nor addrs.
        let mut neither = good.clone();
        neither["relay"] = serde_json::Value::Null;
        neither["addrs"] = serde_json::json!([]);
        assert_eq!(
            PairPayload::parse(&neither.to_string()),
            Err(PayloadError::Addresses)
        );
        for bad_relay in [
            "ftp://relay.example.com",
            "https://",
            "https://relay.example.com:0",
            "https://bad host/",
            "http://[::1:8080/",
        ] {
            assert_eq!(
                PairPayload::parse(&with("relay", serde_json::json!(bad_relay))),
                Err(PayloadError::Addresses),
                "{bad_relay}"
            );
        }
        for bad in [
            "192.168.1.20",
            "host:0",
            ":8443",
            "[fd00::20:8443",
            "a b:1",
            "fd00::1:80",
        ] {
            assert_eq!(
                PairPayload::parse(&with("addrs", serde_json::json!([bad]))),
                Err(PayloadError::Addresses),
                "{bad}"
            );
        }
        for (key, value) in [
            ("gw", serde_json::json!("a1".repeat(16))),
            ("secret", serde_json::json!(null)),
        ] {
            assert!(
                matches!(
                    PairPayload::parse(&with(key, value)),
                    Err(PayloadError::Malformed(_))
                ),
                "{key}"
            );
        }
        assert!(PairPayload::parse("not json").is_err());
    }

    #[test]
    fn expiry_is_exclusive_at_the_edge() {
        let payload = payload();
        assert!(!payload.is_expired(payload.exp_ms - 1));
        assert!(payload.is_expired(payload.exp_ms));
    }

    /// The secret is a credential, and a payload's `Debug` does not print it.
    #[test]
    fn a_payload_debug_hides_its_secret() {
        let printed = format!("{:?}", payload());
        assert!(!printed.contains(&"c3".repeat(16)), "{printed}");
    }
}
