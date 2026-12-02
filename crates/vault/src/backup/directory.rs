//! The sealed gateway directory (#1191, E8; a records chunk in #1209): the member's gateways, written as a sealed
//! chunk the root names, so a restoring phone that reaches one gateway learns the rest.
//!
//! The plaintext is JSON `{"v":2,"gateways":[{gateway_id, relay_url, addrs, label}]}`, at most
//! [`MAX_GATEWAYS`] entries sorted by `gateway_id`; its name is the keyed name of its plaintext, so it is unique to the vault, unguessable, and **immutable**: a change to the
//! set writes a new directory under a new name. It holds gateway endpoint ids, optional relay URLs,
//! direct address hints and labels, never a token or secret, and no other vault's id.

use serde::{Deserialize, Serialize};

use super::{Result, invariant};
use centraid_media::sealed::{self, BackupKeys, Class, Name, Sealed};

/// The directory format this build writes and reads.
pub const DIRECTORY_VERSION: u32 = 2;

/// The most gateways one directory lists.
pub const MAX_GATEWAYS: usize = 16;

/// One gateway the vault is backed up to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    /// The gateway's 32-byte Ed25519 endpoint id, 64 lowercase hex characters.
    pub gateway_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_custom: Option<bool>,
    pub addrs: Vec<String>,
    pub label: String,
}

fn valid_gateway_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn validate_entry(entry: &Entry) -> Result<()> {
    if !valid_gateway_id(&entry.gateway_id) {
        return Err(invariant(
            "a directory entry's gateway_id must be 64 lowercase hex characters",
        ));
    }
    if entry.relay_url.as_deref().is_some_and(str::is_empty) {
        return Err(invariant("a directory entry's relay_url must not be empty"));
    }
    Ok(())
}

/// The directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Directory {
    pub v: u32,
    pub gateways: Vec<Entry>,
}

impl Directory {
    /// A directory of `entries`, sorted and deduplicated by gateway id.
    ///
    /// # Errors
    /// More than [`MAX_GATEWAYS`] gateways, or an invalid entry.
    pub fn new(mut entries: Vec<Entry>) -> Result<Self> {
        for entry in &entries {
            validate_entry(entry)?;
        }
        entries.sort_by(|left, right| left.gateway_id.cmp(&right.gateway_id));
        entries.dedup_by(|left, right| left.gateway_id == right.gateway_id);
        if entries.len() > MAX_GATEWAYS {
            return Err(invariant("a directory lists at most 16 gateways"));
        }
        Ok(Self {
            v: DIRECTORY_VERSION,
            gateways: entries,
        })
    }

    /// The plaintext that is sealed.
    ///
    /// # Errors
    /// Never in practice: plain fields always serialise.
    pub fn to_json(&self) -> Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(|error| invariant(format!("the directory: {error}")))
    }

    /// The name the directory is stored under.
    ///
    /// # Errors
    /// As [`Directory::to_json`].
    pub fn name(&self, keys: &BackupKeys) -> Result<Name> {
        Ok(sealed::name_of(keys, Class::Records, &self.to_json()?))
    }

    /// The directory as one sealed chunk of class `records`: a node the root names.
    ///
    /// # Errors
    /// As [`Directory::to_json`].
    pub fn seal(&self, keys: &BackupKeys) -> Result<Sealed> {
        Ok(sealed::seal(keys, Class::Records, &self.to_json()?)?)
    }

    /// Read a directory back, refusing a version this build does not read, more gateways than a
    /// directory holds, invalid entries, or entries out of order.
    ///
    /// # Errors
    /// Malformed JSON or one of the above.
    pub fn from_json(bytes: &[u8]) -> Result<Self> {
        let directory: Self = serde_json::from_slice(bytes)
            .map_err(|error| invariant(format!("the directory is not readable: {error}")))?;
        if directory.v != DIRECTORY_VERSION {
            return Err(invariant(format!(
                "the directory is version {}; this build reads {DIRECTORY_VERSION}",
                directory.v
            )));
        }
        if directory.gateways.len() > MAX_GATEWAYS
            || directory
                .gateways
                .windows(2)
                .any(|pair| pair[0].gateway_id >= pair[1].gateway_id)
        {
            return Err(invariant(
                "the directory is not sorted, one entry a gateway",
            ));
        }
        for entry in &directory.gateways {
            validate_entry(entry)?;
        }
        Ok(directory)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex_id(byte: u8) -> String {
        format!("{byte:02x}").repeat(32)
    }

    fn entry(byte: u8) -> Entry {
        Entry {
            relay_custom: None,
            gateway_id: hex_id(byte),
            relay_url: Some("https://relay.example.com".to_owned()),
            addrs: vec![format!("192.168.1.{byte}:7000")],
            label: format!("gw-{byte:02x}"),
        }
    }

    #[test]
    fn a_directory_is_sorted_named_by_its_content_and_reads_back() {
        let keys = BackupKeys::from_root(&[4; 32]);
        let one = Directory::new(vec![entry(0xbb), entry(0xaa)]).expect("builds");
        assert_eq!(one.gateways[0].gateway_id, hex_id(0xaa));
        let again = Directory::new(vec![entry(0xaa), entry(0xbb), entry(0xaa)]).expect("builds");
        assert_eq!(one, again, "order and repeats do not matter");
        assert_eq!(one.name(&keys).unwrap(), again.name(&keys).unwrap());
        let other = Directory::new(vec![entry(0xaa)]).expect("builds");
        assert_ne!(one.name(&keys).unwrap(), other.name(&keys).unwrap());
        assert_eq!(Directory::from_json(&one.to_json().unwrap()).unwrap(), one);

        let no_relay = Directory::new(vec![Entry {
            relay_custom: None,
            gateway_id: hex_id(0xcc),
            relay_url: None,
            addrs: vec!["10.0.0.2:7000".to_owned()],
            label: "lan".to_owned(),
        }])
        .expect("builds without relay");
        let json = no_relay.to_json().unwrap();
        assert!(!String::from_utf8_lossy(&json).contains("relay_url"));
        assert_eq!(Directory::from_json(&json).unwrap(), no_relay);
    }

    #[test]
    fn a_directory_this_build_would_not_write_is_refused() {
        let too_many: Vec<Entry> = (0_u8..17).map(entry).collect();
        assert!(Directory::new(too_many).is_err());

        let bad_id = Entry {
            relay_custom: None,
            gateway_id: "not-64-hex".to_owned(),
            relay_url: None,
            addrs: Vec::new(),
            label: "bad".to_owned(),
        };
        assert!(Directory::new(vec![bad_id]).is_err());

        let empty_relay = Entry {
            relay_custom: None,
            gateway_id: hex_id(0x01),
            relay_url: Some(String::new()),
            addrs: Vec::new(),
            label: "bad".to_owned(),
        };
        assert!(Directory::new(vec![empty_relay]).is_err());

        let unsorted = format!(
            r#"{{"v":2,"gateways":[{{"gateway_id":"{}","addrs":[],"label":""}},{{"gateway_id":"{}","addrs":[],"label":""}}]}}"#,
            hex_id(0xbb),
            hex_id(0xaa)
        );
        assert!(Directory::from_json(unsorted.as_bytes()).is_err());
        assert!(Directory::from_json(br#"{"v":1,"gateways":[]}"#).is_err());
        let with_pin = format!(
            r#"{{"v":2,"gateways":[{{"gateway_id":"{}","addrs":[],"pin":"{}","label":""}}]}}"#,
            hex_id(0xaa),
            hex_id(0x11)
        );
        assert!(Directory::from_json(with_pin.as_bytes()).is_err());
    }
}
