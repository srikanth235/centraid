//! Typed protocol errors, and the one mapping onto the wire's `ErrorCode`.
//!
//! Every variant here is either a local fault (a bad frame, a closed stream) or
//! a peer's refusal. None of them carries a sentence for a member: the wire's
//! `Error.detail` is for logs, and the member-facing sentence comes from the
//! shell or from a command's author (see `error.proto`).

use centraid_api_proto::core_v1::ErrorCode;

pub type Result<T> = std::result::Result<T, ProtocolError>;

#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("the frame did not decode as the expected message: {0}")]
    Decode(#[from] prost::DecodeError),

    /// A `Request`/`Response`/`Event` whose `oneof` is a variant this build
    /// does not know, or is unset. The answer is `Unsupported{type_url}`, never
    /// a dropped message (#1020 Compatibility).
    #[error("a message type this build does not know: {type_url}")]
    UnsupportedMessage { type_url: String },

    /// A request id that is zero (reserved for the handshake) or already in
    /// flight. Ids are per connection, monotonic and never reused, so either
    /// is a bug on this side of the wire rather than a peer's fault.
    #[error("request id {0} is not usable: zero is the handshake and an id is never reused")]
    BadRequestId(u64),

    /// A `Cancel` naming a bounded read. Bounded reads are never cancellable
    /// and are bounded instead (#1020 Execution model).
    #[error("request {0} is a bounded read and bounded reads are not cancellable")]
    NotCancellable(u64),

    #[error("the request was cancelled")]
    Cancelled,

    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
}

impl ProtocolError {
    /// The wire code a peer is told. A shell switches on this and never on the
    /// `Display` text.
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::Decode(_) => ErrorCode::MalformedFrame,
            Self::UnsupportedMessage { .. } => ErrorCode::UnsupportedMessage,
            Self::BadRequestId(_) | Self::NotCancellable(_) => ErrorCode::InvalidRequest,
            Self::Cancelled => ErrorCode::Cancelled,
            Self::Io(_) => ErrorCode::PeerUnreachable,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_error_maps_onto_a_named_wire_code() {
        assert_eq!(ProtocolError::Cancelled.code(), ErrorCode::Cancelled);
        assert_eq!(
            ProtocolError::BadRequestId(0).code(),
            ErrorCode::InvalidRequest
        );
        assert_eq!(
            ProtocolError::UnsupportedMessage {
                type_url: "x".to_owned()
            }
            .code(),
            ErrorCode::UnsupportedMessage
        );
    }
}
