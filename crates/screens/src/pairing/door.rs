//! The core's doors, as pairing uses them: `pair_phone` and
//! `refresh_destination` dial a gateway, so they run off the runtime's lock
//! (`Ctx::vault_async`) and answer the asking screen as `OffThreadDone`;
//! `pins` reads the device's ledger and is quick (`Ctx::vault`).

use centraid_api_proto::core_v1 as wire;
use centraid_core::screens::VaultRequest;
use prost::Message;

use crate::screen::Ctx;

/// WHY A PAIRING DID NOT HAPPEN, by the core's code (`ErrorCode`) and never by
/// its logs-only detail (D-1025-S7-82).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// `PEER_UNREACHABLE` and everything unrecognised: the gateway did not
    /// answer. The one refusal whose remedy, try again, is never harmful.
    Unreachable,
    /// `INVALID_REQUEST`: not a pairing code, or a version this build cannot read.
    NotACode,
    /// `PAIRING_CODE_NOT_FOUND`: nothing answered to the code, by either way of looking.
    NotFound,
    /// The code does not work: `PAIRING_CODE_EXPIRED`, its hour ran out; `UNAUTHORIZED`, the gateway
    /// did not take it (spent, or never minted).
    NotTaken,
    /// `CANCELLED`: the member stopped the attempt.
    Stopped,
    /// `VAULT_MOVED`: another phone holds this vault now, and pairing would
    /// have taken it over with this phone's older copy. The way back is a
    /// restore from the words, never a pairing.
    Moved,
}

/// What a pairing answered: the gateway's label and address and the safety
/// number the core computed (A7), and the token the pairing minted, which the
/// screen hands to the device store (#1191 E12). It has no `Debug`.
#[derive(Clone, Default, PartialEq)]
pub struct Answer {
    pub gateway_id: String,
    pub safety_number: String,
    pub label: String,
    pub address: String,
    /// The tokens the pairing minted. Never printed.
    pub tokens: Vec<wire::GatewayToken>,
}

impl std::fmt::Debug for Answer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Answer({}, tokens={})", self.label, self.tokens.len())
    }
}

pub enum Verdict {
    Prepare(Vec<wire::GatewayToken>),
    Paired(Answer),
    Refused(Refusal),
}

/// What the member gave the screen: the 8-character short code, resolved by the core over
/// discovery, or the full pairing text.
#[derive(Clone)]
pub enum Source {
    Code(String),
    Text(String),
}

/// Ask the core to pair with the gateway the code names. Answered as
/// `OffThreadDone` under [`super::laptop::PAIR_TAG`].
pub fn pair(ctx: &Ctx, attempt: u64, source: &Source, saved: Vec<wire::GatewayToken>) {
    let (payload, short_code) = match source {
        Source::Code(code) => (String::new(), code.clone()),
        Source::Text(text) => (text.clone(), String::new()),
    };
    ctx.vault_async(
        super::laptop::PAIR_TAG,
        VaultRequest::PairPhone(wire::PairRequest {
            credentials: Some(wire::WriterCredentials { saved }),
            payload,
            short_code,
            attempt,
            stop: false,
        }),
    );
}

/// Stop a pairing. Its own answer comes back under [`super::laptop::PAIR_TAG`]: cancelled, or
/// paired when the code had already been sent.
pub fn stop(attempt: u64) -> VaultRequest {
    VaultRequest::PairPhone(wire::PairRequest {
        attempt,
        stop: true,
        ..Default::default()
    })
}

/// The verdict in a pairing's off-thread answer. Anything this build does not
/// name, and an answer that does not decode, is silence.
pub fn verdict(done: &wire::OffThreadDone) -> Verdict {
    let Some(response) = response_of(done) else {
        return Verdict::Refused(refusal_of(done));
    };
    let Some(wire::response::Kind::PairPhone(paired)) = response.kind else {
        return Verdict::Refused(Refusal::Unreachable);
    };
    if !paired.credentials_to_store.is_empty() {
        return Verdict::Prepare(paired.credentials_to_store);
    }
    let destination = paired.destination.unwrap_or_default();
    Verdict::Paired(Answer {
        gateway_id: destination.gateway_id,
        safety_number: paired.safety_number,
        label: destination.label,
        address: destination.addrs.into_iter().next().unwrap_or_default(),
        tokens: paired.tokens,
    })
}

fn called(done: &wire::OffThreadDone) -> Option<wire::VaultCalled> {
    wire::VaultCalled::decode(done.bytes.as_slice()).ok()
}

fn response_of(done: &wire::OffThreadDone) -> Option<wire::Response> {
    let called = called(done)?;
    if called.error.is_some() {
        return None;
    }
    wire::Response::decode(called.response.as_slice()).ok()
}

fn refusal_of(done: &wire::OffThreadDone) -> Refusal {
    // THE CODE SAYS WHICH REFUSAL (#1047 E5); the detail stays in the logs.
    let Some(error) = called(done).and_then(|called| called.error) else {
        return Refusal::Unreachable;
    };
    match error.code() {
        wire::ErrorCode::InvalidRequest => Refusal::NotACode,
        wire::ErrorCode::PairingCodeNotFound => Refusal::NotFound,
        wire::ErrorCode::PairingCodeExpired | wire::ErrorCode::Unauthorized => Refusal::NotTaken,
        wire::ErrorCode::Cancelled => Refusal::Stopped,
        wire::ErrorCode::VaultMoved => Refusal::Moved,
        _ => Refusal::Unreachable,
    }
}

/// A paired gateway as the ledger records it.
pub struct Recorded {
    pub gateway_id: String,
    pub addrs: Vec<String>,
}

/// Every gateway the device's ledger records. Nothing is dialled; a refusal is
/// no gateways.
pub fn recorded(ctx: &Ctx) -> Vec<Recorded> {
    match ctx.vault(VaultRequest::Pins(wire::PinsRequest {})) {
        Ok(wire::Response {
            kind: Some(wire::response::Kind::Pins(pins)),
        }) => pins
            .destinations
            .into_iter()
            .map(|destination| Recorded {
                gateway_id: destination.gateway_id,
                addrs: destination.addrs,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// Offer the core `candidates` for one gateway; it dials each with the pinned
/// certificate and keeps only the ones that answer as that gateway. Answered
/// as `OffThreadDone` under `tag`.
pub fn refresh(ctx: &Ctx, tag: &str, gateway_id: &str, candidates: Vec<String>) {
    ctx.vault_async(
        tag,
        VaultRequest::RefreshDestination(wire::RefreshDestinationRequest {
            gateway_id: gateway_id.to_owned(),
            candidates,
        }),
    );
}

/// Whether a refresh kept at least one address.
pub fn refreshed(done: &wire::OffThreadDone) -> bool {
    matches!(
        response_of(done).and_then(|response| response.kind),
        Some(wire::response::Kind::RefreshDestination(answer)) if answer.refreshed
    )
}

/// What forgetting a device the member did not recognise came to.
pub struct Forgot {
    pub forgotten: bool,
    pub revoked: bool,
    pub forget_token: Option<(String, String)>,
}

/// Forget this pairing on the phone, and revoke its token on the device when it answers. Answered
/// as `OffThreadDone` under [`super::laptop::FORGET_TAG`].
pub fn forget(ctx: &Ctx, gateway_id: &str) {
    ctx.vault_async(
        super::laptop::FORGET_TAG,
        VaultRequest::ForgetDestination(wire::ForgetDestinationRequest {
            gateway_id: gateway_id.to_owned(),
        }),
    );
}

/// No answer, or a refusal, is not forgotten.
pub fn forgot(done: &wire::OffThreadDone) -> Forgot {
    let answer = response_of(done).and_then(|response| match response.kind {
        Some(wire::response::Kind::ForgetDestination(answer)) => Some(answer),
        _ => None,
    });
    Forgot {
        forgotten: answer.as_ref().is_some_and(|a| a.forgotten),
        revoked: answer.as_ref().is_some_and(|a| a.revoked),
        forget_token: answer
            .and_then(|a| a.forget_token)
            .map(|token| (token.vault_id, token.gateway_id)),
    }
}
