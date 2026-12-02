//! The version window (#1020, D-1020-C6, Compatibility).
//!
//! Two constants and one function. The function is the version-window rule:
//!
//! ```text
//! ok iff peer.schema_version >= local.min_supported
//!      && local.schema_version >= peer.min_supported
//! ```
//!
//! It is symmetric, which is the property that makes "a gateway older than the
//! seat is allowed when the seat's `min_supported` admits it" fall out rather
//! than needing a special case.
//!
//! The product version is on the wire and is **display only**. v0 says so
//! explicitly — clients must not refuse to connect on it — and the reason is
//! that a seat which refuses an unfamiliar gateway version cannot be fixed from
//! the gateway side.

use centraid_api_proto::core_v1::Hello;

/// What this build speaks.
pub const SCHEMA_VERSION: u32 = 1;

/// The oldest peer this build speaks to. Equal to `SCHEMA_VERSION` because v1
/// has had no release yet: there is no older peer to admit, and a floor that
/// claimed to admit a version nobody ever shipped would be a promise with no
/// subject.
pub const MIN_SUPPORTED: u32 = 1;

/// How many minor releases a gateway supports seats from (open question 4's
/// ruling). The `buf` gate step reads the same number to pick the tags it
/// checks against.
pub const WINDOW_MINORS: u32 = 3;

/// This build's `Hello`.
pub fn local_hello(product_version: &str, capabilities: &[&str]) -> Hello {
    Hello {
        schema_version: SCHEMA_VERSION,
        min_supported: MIN_SUPPORTED,
        product_version: product_version.to_owned(),
        capabilities: capabilities.iter().map(|name| (*name).to_owned()).collect(),
        // NOT KNOWN HERE. The identity is the artifact's, and this crate is
        // linked into more than one; `crates/core`'s `Handle::hello` fills it
        // (#1020 wave 3, lane E finding 3). `None` is honest: a peer that
        // receives no identity has not been told, which is the branch
        // `require_digest` treats as unchecked and says so.
        identity: None,
    }
}

/// Capabilities the peer requires and this build does not offer.
pub fn missing_capabilities<'a>(local: &Hello, required: &'a [&'a str]) -> Vec<&'a str> {
    required
        .iter()
        .copied()
        .filter(|name| !local.capabilities.iter().any(|held| held == name))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_required_capability_this_build_lacks_is_reported() {
        let local = local_hello("1.0.0", &["replica", "commands"]);
        assert!(missing_capabilities(&local, &["replica"]).is_empty());
        assert_eq!(
            missing_capabilities(&local, &["replica", "media", "search"]),
            ["media", "search"]
        );
    }

    #[test]
    fn this_build_admits_itself() {
        let mine = local_hello("1.0.0-alpha.0", &[]);
        assert!(mine.min_supported <= mine.schema_version);
        const {
            assert!(
                MIN_SUPPORTED <= SCHEMA_VERSION,
                "a floor above the version this build speaks admits nobody, itself included"
            );
        }
        assert_eq!(WINDOW_MINORS, 3, "open question 4's ruling");
    }
}
