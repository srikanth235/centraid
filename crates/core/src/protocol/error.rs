use centraid_api_proto::core_v1::ErrorCode;

pub type Result<T> = std::result::Result<T, ProtocolError>;

#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("the frame did not decode as the expected message: {0}")]
    Decode(#[from] prost::DecodeError),

    #[error("a message type this build does not know: {type_url}")]
    UnsupportedMessage { type_url: String },

    #[error("request id {0} is not usable: zero is the handshake and an id is never reused")]
    BadRequestId(u64),

    #[error("request {0} is a bounded read and bounded reads are not cancellable")]
    NotCancellable(u64),

    #[error("the request was cancelled")]
    Cancelled,

    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
}

impl ProtocolError {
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
