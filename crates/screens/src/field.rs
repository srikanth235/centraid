//! The hand-written half of the generated catalogue (`catalog.rs`): how an
//! input becomes a core `Value`, and how an `ActRequest` gets its key.
//!
//! Nothing here names an app, an action or a query; those are the manifests',
//! and only the generated file spells them.

use centraid_api_proto::core_v1 as wire;

/// An `ActRequest` under the key that tells this gesture from another. The
/// core runs one key once, so a screen mints a fresh key per tap.
pub trait Keyed {
    #[must_use]
    fn keyed(self, key: impl Into<String>) -> Self;
}

impl Keyed for wire::ActRequest {
    fn keyed(mut self, key: impl Into<String>) -> Self {
        self.invoke_key = key.into();
        self
    }
}
