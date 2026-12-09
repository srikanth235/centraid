//! THE PHONE'S OUTBOUND-ONLY IROH CLIENT (#1080).
//!
//! Connects over QUIC (`iroh 1.5.0`) to a gateway authenticated directly by its
//! 32-byte Ed25519 [`GatewayId`] (`iroh::EndpointId`). The client uses a fresh
//! ephemeral [`iroh::SecretKey`] per session (never tracked across sessions by
//! relays) and NEVER binds an inbound listener or offers any ALPN.

pub mod pkarr;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use iroh::endpoint::{Connection, RecvStream, SendStream, presets};
use iroh::{
    Endpoint, EndpointAddr, EndpointId, RelayMap, RelayMode, RelayUrl, SecretKey, TransportAddr,
};
use rand::TryRngCore as _;
use serde::de::DeserializeOwned;
use tokio::io::AsyncReadExt as _;

use crate::rules::bundle::{Decoder, Frame, HEADER_LEN, Step, header as frame_header};
use crate::rules::code::{Code, Refusal};
use crate::rules::ids::{Digest, GatewayId, Name, Token, VaultId};
use crate::rules::limits::{LIST_LIMIT, MAX_BUNDLE_BYTES, MAX_OBJECT_BYTES, REQUIRED_PROTOCOL};
use crate::rules::payload::PairPayload;
use crate::rules::range::ByteRange;
use crate::rules::signing::{HeadFields, verify_claim, verify_head};
use crate::rules::wire::{
    ALPN, BundleAnswer, CheckRequest, Checked, DeleteAnswer, DeleteRequest, HeadView, HeldEntry,
    Info, Missing, NonceAnswer, ObjectEntry, PairRequest, Paired, Revoked, RpcOp, RpcRequest,
    RpcResponse, SetHead, SnapshotView, UndoRequest, Undone,
};

/// How many times an idempotent call is repeated after its connection dropped
/// or the gateway said `BUSY`: three, counted, never timed.
pub const MAX_RETRIES: usize = 3;

/// The longest a `BUSY`'s `retry_after_ms` is waited in one go.
pub const BUSY_CAP: Duration = Duration::from_secs(120);

/// How long establishing a QUIC connection gets.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

/// How long a request may go without the gateway answering its header.
pub const HEADER_TIMEOUT: Duration = Duration::from_secs(60);

/// How long a body read may go without one more byte arriving.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

/// How often a waiting call looks at the stop it was given.
const STOP_POLL: Duration = Duration::from_millis(250);

/// The largest JSON answer header read.
const MAX_ANSWER_BYTES: usize = 16 * 1024 * 1024;

/// How much of a file is read for one piece of a bundle upload.
const FILE_CHUNK: usize = 256 * 1024;

/// Whether the active iroh QUIC connection is flowing directly (UDP/IP) or via
/// an iroh relay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionPath {
    Direct,
    Relayed,
}

/// Explicit transport path currently selected by iroh on the live connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectedPath {
    Unknown,
    Direct,
    PublicRelay,
    CustomRelay,
}

/// Draw a fresh 32-byte random bearer [`Token`] from OS entropy on the client.
///
/// # Errors
///
/// [`ClientError::Io`] if OS randomness fails.
pub fn generate_token() -> Result<Token, ClientError> {
    let mut raw = [0_u8; 32];
    rand::rngs::OsRng
        .try_fill_bytes(&mut raw)
        .map_err(|error| {
            ClientError::Io(std::io::Error::other(format!("OS RNG failed: {error}")))
        })?;
    Ok(Token::from_bytes(raw))
}

/// Where a gateway is and how to authenticate it: its 32-byte Ed25519
/// [`GatewayId`] (`iroh::EndpointId`), optional relay URL, and optional direct
/// `host:port` hints. Carries no secret credentials.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Destination {
    pub gateway_id: GatewayId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay_url: Option<String>,
    #[serde(default)]
    pub addrs: Vec<String>,
    #[serde(default)]
    pub custom_relay: bool,
}

impl Destination {
    /// Build a [`Destination`] from a scanned or resolved [`PairPayload`].
    #[must_use]
    pub fn from_payload(payload: &PairPayload) -> Self {
        Self {
            gateway_id: payload.gw,
            relay_url: payload.relay.clone(),
            addrs: payload.addrs.clone(),
            custom_relay: payload.relay_custom.unwrap_or(false),
        }
    }
}

/// Why a call did not succeed.
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// The gateway said no, with this code and these companions.
    #[error("refused: {0}")]
    Refused(Refusal),
    /// The gateway's store failed (`INTERNAL`). Retry later.
    #[error("the gateway failed internally")]
    GatewayFault,
    /// The gateway could not be reached or the connection dropped.
    #[error("the gateway could not be reached: {0}")]
    Unreachable(String),
    /// The peer did not authenticate as the expected [`GatewayId`].
    #[error("the gateway's EndpointId could not be authenticated")]
    Untrusted,
    /// An answer that does not parse or breaks the protocol.
    #[error("the gateway's answer broke the protocol: {0}")]
    Protocol(String),
    /// Bytes that do not hash to the digest they came with.
    #[error("the gateway's copy is damaged: {0}")]
    Damaged(String),
    /// The gateway speaks an older protocol than this phone requires.
    #[error("the gateway runs protocol {found}, and this phone needs {required}")]
    GatewayTooOld { found: u32, required: u32 },
    /// An answer's signature does not verify against the vault's key and the
    /// gateway's id the phone knows.
    #[error("{0} is not signed by this vault for this gateway")]
    Unverified(&'static str),
    /// A route that needs a token, on a client that has none.
    #[error("this client has no token")]
    NoToken,
    /// A local file could not be read.
    #[error("a local file: {0}")]
    Io(#[from] std::io::Error),
}

impl From<Refusal> for ClientError {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(refusal)
    }
}

/// An object's size and digest, as `HeadObject` answers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ObjectStat {
    pub size: u64,
    pub digest: Digest,
}

/// The head as a restoring phone needs it: the writer epoch always, the head
/// when there is one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeadState {
    /// Writer credential fingerprint in the verified standing claim.
    pub writer: Option<crate::rules::ids::TokenHash>,
    pub epoch: u64,
    pub head: Option<HeadView>,
}

/// What a call found out about the gateway, in the words the Backup screen uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Ok,
    Unreachable,
    Untrusted,
    TooOld,
    PairAgain,
    Moved,
    Frozen,
    Busy,
}

impl ClientError {
    /// This error as a [`Reach`].
    #[must_use]
    pub fn reach(&self) -> Reach {
        match self {
            Self::Unreachable(_) | Self::GatewayFault | Self::Protocol(_) | Self::Io(_) => {
                Reach::Unreachable
            }
            Self::Untrusted | Self::Unverified(_) => Reach::Untrusted,
            Self::GatewayTooOld { .. } => Reach::TooOld,
            Self::NoToken | Self::Refused(Refusal::Unauthorized) => Reach::PairAgain,
            Self::Refused(Refusal::Moved { .. }) => Reach::Moved,
            Self::Refused(Refusal::Frozen { .. }) => Reach::Frozen,
            Self::Refused(Refusal::Busy { .. }) => Reach::Busy,
            Self::Refused(_) | Self::Damaged(_) => Reach::Ok,
        }
    }
}

/// Where a bundled part's bytes come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Bytes already in memory: a sealed range, a thumbnail.
    Bytes(Bytes),
    /// A spool file, opened when its turn comes and read as the body is sent.
    File(PathBuf),
}

/// One part of a bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub name: Name,
    /// BLAKE3 of the part's bytes.
    pub digest: Digest,
    pub source: Source,
}

/// A stop the caller can raise while a call waits: true means give up now.
pub type Stop = Arc<dyn Fn() -> bool + Send + Sync>;

/// How long a call may wait without progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Until the answer's header, from the last progress of the request.
    pub header: Duration,
    /// Between two chunks of an answer's body.
    pub idle: Duration,
    /// How often a waiting call looks at its stop.
    pub poll: Duration,
    /// The most of a `BUSY`'s `retry_after_ms` one wait takes ([`BUSY_CAP`]).
    pub busy_cap: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            header: HEADER_TIMEOUT,
            idle: IDLE_TIMEOUT,
            poll: STOP_POLL,
            busy_cap: BUSY_CAP,
        }
    }
}

struct LiveConn {
    endpoint: Endpoint,
    conn: Connection,
}

/// The outbound-only iroh QUIC client for one gateway.
pub struct Client {
    destination: Destination,
    token: Mutex<Option<Token>>,
    live: Arc<tokio::sync::Mutex<Option<LiveConn>>>,
    dials: Arc<AtomicUsize>,
    retries: Arc<AtomicUsize>,
    dropped: Arc<AtomicUsize>,
    busy_waits: Arc<Mutex<Vec<u64>>>,
    limits: Mutex<Limits>,
    stop: Mutex<Option<Stop>>,
    progress: Arc<AtomicU64>,
    relay_only: Arc<AtomicBool>,
}

impl core::fmt::Debug for Client {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("Client")
            .field("destination", &self.destination)
            .finish_non_exhaustive()
    }
}

impl Client {
    /// Connect to `destination` without a bearer token (first contact, health,
    /// pairing, claiming, or read grants).
    #[must_use]
    pub fn first_contact(destination: &Destination) -> Self {
        Self::with_token(destination.clone(), None)
    }

    /// Connect to a gateway described by a [`PairPayload`].
    #[must_use]
    pub fn from_payload(payload: &PairPayload) -> Self {
        Self::first_contact(&Destination::from_payload(payload))
    }

    /// Connect to a paired `destination` holding `token`.
    #[must_use]
    pub fn new(destination: &Destination, token: Token) -> Self {
        Self::with_token(destination.clone(), Some(token))
    }

    fn with_token(destination: Destination, token: Option<Token>) -> Self {
        Self {
            destination,
            token: Mutex::new(token),
            live: Arc::new(tokio::sync::Mutex::new(None)),
            dials: Arc::new(AtomicUsize::new(0)),
            retries: Arc::new(AtomicUsize::new(0)),
            dropped: Arc::new(AtomicUsize::new(0)),
            busy_waits: Arc::new(Mutex::new(Vec::new())),
            limits: Mutex::new(Limits::default()),
            stop: Mutex::new(None),
            progress: Arc::new(AtomicU64::new(0)),
            relay_only: Arc::new(AtomicBool::new(false)),
        }
    }

    /// A client for the same gateway with **its own token** and the same QUIC
    /// connection: handshakes once across many vaults.
    #[must_use]
    pub fn sibling(&self) -> Self {
        Self {
            destination: self.destination.clone(),
            token: Mutex::new(None),
            live: Arc::clone(&self.live),
            dials: Arc::clone(&self.dials),
            retries: Arc::clone(&self.retries),
            dropped: Arc::clone(&self.dropped),
            busy_waits: Arc::clone(&self.busy_waits),
            limits: Mutex::new(self.limits()),
            stop: Mutex::new(self.stop.lock().ok().and_then(|held| held.clone())),
            progress: Arc::clone(&self.progress),
            relay_only: Arc::clone(&self.relay_only),
        }
    }

    /// Disable direct IP transports on this client so all traffic flows through
    /// the configured relay (used in relayed-path tests).
    pub fn set_relay_only(&self, relay_only: bool) {
        self.relay_only.store(relay_only, Ordering::SeqCst);
    }

    /// Inspect whether the current active QUIC connection has an explicitly
    /// selected direct IP path or relayed path. Returns `None` if not currently
    /// connected or if no path is currently marked `is_selected()`.
    #[must_use]
    pub fn connection_path(&self) -> Option<ConnectionPath> {
        match self.selected_path() {
            SelectedPath::Direct => Some(ConnectionPath::Direct),
            SelectedPath::CustomRelay | SelectedPath::PublicRelay => Some(ConnectionPath::Relayed),
            SelectedPath::Unknown => None,
        }
    }

    /// Explicit selected transport path on the active connection, derived
    /// strictly from `is_selected()` and `self.destination.custom_relay`.
    #[must_use]
    pub fn selected_path(&self) -> SelectedPath {
        let Ok(guard) = self.live.try_lock() else {
            return SelectedPath::Unknown;
        };
        let Some(live) = guard
            .as_ref()
            .filter(|live| live.conn.close_reason().is_none())
        else {
            return SelectedPath::Unknown;
        };
        let paths = live.conn.paths();
        let Some(selected) = paths.iter().find(|p| p.is_selected()) else {
            return SelectedPath::Unknown;
        };
        match selected.remote_addr() {
            iroh::TransportAddr::Ip(_) => SelectedPath::Direct,
            iroh::TransportAddr::Relay(actual) => {
                let approved = self.destination.custom_relay
                    && self
                        .destination
                        .relay_url
                        .as_deref()
                        .and_then(|url| url.parse::<iroh::RelayUrl>().ok())
                        .as_ref()
                        == Some(actual);
                if approved {
                    SelectedPath::CustomRelay
                } else {
                    SelectedPath::PublicRelay
                }
            }
            _ => SelectedPath::Unknown,
        }
    }

    /// How many QUIC connections this client (and its siblings) have opened.
    #[must_use]
    pub fn dials(&self) -> usize {
        self.dials.load(Ordering::Relaxed)
    }

    /// Close and forget the kept connection so the next call dials fresh.
    pub async fn drop_connection(&self) {
        if let Some(live) = self.live.lock().await.take() {
            live.endpoint.close().await;
        }
    }

    /// How many times an idempotent call was repeated (`BUSY` waits included).
    #[must_use]
    pub fn retries(&self) -> usize {
        self.retries.load(Ordering::Relaxed)
    }

    /// What each `BUSY` answer told this client to wait, in milliseconds.
    #[must_use]
    pub fn busy_waits(&self) -> Vec<u64> {
        self.busy_waits
            .lock()
            .map(|waits| waits.clone())
            .unwrap_or_default()
    }

    /// Replace the header, idle, poll and busy-cap limits.
    pub fn set_limits(&self, limits: Limits) {
        if let Ok(mut held) = self.limits.lock() {
            *held = limits;
        }
    }

    /// Give calls a stop predicate to watch while waiting on the gateway.
    pub fn set_stop(&self, stop: Option<Stop>) {
        if let Ok(mut held) = self.stop.lock() {
            *held = stop;
        }
    }

    /// Use `token` from now on.
    pub fn set_token(&self, token: Token) {
        if let Ok(mut held) = self.token.lock() {
            *held = Some(token);
        }
    }

    /// The current [`Destination`].
    #[must_use]
    pub fn destination(&self) -> Destination {
        self.destination.clone()
    }

    /// The current bearer token, if set.
    #[must_use]
    pub fn token(&self) -> Option<Token> {
        self.token.lock().ok().and_then(|token| *token)
    }

    fn limits(&self) -> Limits {
        self.limits.lock().map(|held| *held).unwrap_or_default()
    }

    fn stopped(&self) -> bool {
        self.stop
            .lock()
            .ok()
            .and_then(|held| held.clone())
            .is_some_and(|stop| stop())
    }

    async fn guarded<T>(
        &self,
        limit: Duration,
        what: &str,
        future: impl std::future::Future<Output = T>,
    ) -> Result<T, ClientError> {
        let poll = self.limits().poll;
        let mut future = Box::pin(future);
        let mut seen = self.progress.load(Ordering::Relaxed);
        let mut since = tokio::time::Instant::now();
        loop {
            if self.stopped() {
                return Err(ClientError::Io(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "stopped by the caller",
                )));
            }
            match tokio::time::timeout(poll.min(limit), &mut future).await {
                Ok(value) => return Ok(value),
                Err(_) => {
                    let now = self.progress.load(Ordering::Relaxed);
                    if now != seen {
                        seen = now;
                        since = tokio::time::Instant::now();
                    } else if since.elapsed() >= limit {
                        return Err(ClientError::Unreachable(format!(
                            "the gateway stopped answering ({what}: no progress for {}s)",
                            limit.as_secs()
                        )));
                    }
                }
            }
        }
    }

    // ─── the routes ──────────────────────────────────────────────────────────

    pub async fn catalog(
        &self,
        vault: &VaultId,
        known: Option<crate::rules::wire::CatalogVersion>,
    ) -> Result<crate::rules::wire::CatalogView, ClientError> {
        self.call_idem(
            RpcOp::Catalog {
                vault: *vault,
                known,
            },
            true,
        )
        .await
    }

    /// `Info`. Needs no token. Refuses gateways below [`REQUIRED_PROTOCOL`].
    ///
    /// # Errors
    ///
    /// [`ClientError`], [`ClientError::GatewayTooOld`] included.
    pub async fn info(&self) -> Result<Info, ClientError> {
        let answer = self.call_idem(RpcOp::Info, false).await;
        handshake(answer)
    }

    /// `Nonce`: a nonce for one pair request. No token, no vault.
    ///
    /// # Errors
    ///
    /// [`ClientError`].
    pub async fn nonce(&self) -> Result<NonceAnswer, ClientError> {
        self.call_json(RpcOp::Nonce, false).await
    }

    /// `Pair`. The client generates the bearer token and signs its `token_hash`
    /// into `request`; an exact retry after a dropped reply is status-aware and
    /// idempotent.
    ///
    /// # Errors
    ///
    /// [`ClientError`].
    pub async fn pair(&self, request: &PairRequest) -> Result<Paired, ClientError> {
        self.call_idem(
            RpcOp::Pair {
                request: request.clone(),
            },
            false,
        )
        .await
    }

    /// `Pair`, storing `token` on this client upon confirmation.
    ///
    /// # Errors
    ///
    /// [`ClientError`].
    pub async fn pair_with_token(
        &self,
        request: &PairRequest,
        token: Token,
    ) -> Result<Paired, ClientError> {
        let paired = self.pair(request).await?;
        self.set_token(token);
        Ok(paired)
    }

    /// `Head`. `NO_HEAD` is a refusal carrying the writer epoch.
    ///
    /// # Errors
    ///
    /// [`ClientError`].
    pub async fn head(&self, vault: &VaultId) -> Result<HeadView, ClientError> {
        self.call_idem(RpcOp::Head { vault: *vault }, true).await
    }

    /// `Head`, with `NO_HEAD` folded into a verified [`HeadState`].
    ///
    /// # Errors
    ///
    /// [`ClientError`]; [`ClientError::Unverified`] if a signature is invalid.
    pub async fn head_state(
        &self,
        vault: &VaultId,
        gateway: &GatewayId,
    ) -> Result<HeadState, ClientError> {
        let (head, claim) = match self.head(vault).await {
            Ok(head) => (Some(head), head.claim),
            Err(ClientError::Refused(Refusal::NoHead { claim, .. })) => (None, claim.map(|c| *c)),
            Err(error) => return Err(error),
        };
        let mut epoch = 1;
        if let Some(head) = &head {
            let fields = HeadFields {
                epoch: head.epoch,
                generation: head.generation,
                writes: head.writes,
                taken_at_ms: head.taken_at_ms,
                manifest: head.name,
                prev: head.prev,
            };
            if !verify_head(gateway, vault, &fields, &head.signature) {
                return Err(ClientError::Unverified("the head"));
            }
            epoch = epoch.max(head.epoch);
        }
        if let Some(claim) = &claim {
            if !verify_claim(
                gateway,
                vault,
                claim.epoch,
                claim.head_seen.as_ref(),
                &claim.nonce,
                &claim.token_hash,
                &claim.signature,
            ) {
                return Err(ClientError::Unverified("the standing claim"));
            }
            epoch = epoch.max(claim.epoch);
        }
        Ok(HeadState {
            epoch,
            head,
            writer: claim.map(|c| c.token_hash),
        })
    }

    /// `SetHead`: compare-and-set on `prev`.
    ///
    /// # Errors
    ///
    /// [`ClientError`].
    pub async fn set_head(
        &self,
        vault: &VaultId,
        request: &SetHead,
    ) -> Result<HeadView, ClientError> {
        self.call_json(
            RpcOp::SetHead {
                vault: *vault,
                request: *request,
            },
            true,
        )
        .await
    }

    /// `Snapshots`: one page, by name.
    ///
    /// # Errors
    ///
    /// [`ClientError`].
    pub async fn snapshots(
        &self,
        vault: &VaultId,
        after: Option<&Name>,
        limit: usize,
    ) -> Result<Vec<SnapshotView>, ClientError> {
        self.call_idem(
            RpcOp::Snapshots {
                vault: *vault,
                after: after.copied(),
                limit,
            },
            true,
        )
        .await
    }

    /// Every snapshot, paged by name and sorted by `taken_at_ms`.
    ///
    /// # Errors
    ///
    /// [`ClientError`].
    pub async fn snapshots_all(&self, vault: &VaultId) -> Result<Vec<SnapshotView>, ClientError> {
        let mut all: Vec<SnapshotView> = Vec::new();
        loop {
            let after = all.last().map(|last| last.name);
            let page = self.snapshots(vault, after.as_ref(), LIST_LIMIT).await?;
            let done = page.len() < LIST_LIMIT;
            all.extend(page);
            if done {
                all.sort_by_key(|snapshot| (snapshot.taken_at_ms, snapshot.name));
                return Ok(all);
            }
        }
    }

    /// `Held`: one page of held deletes.
    ///
    /// # Errors
    ///
    /// [`ClientError`].
    pub async fn held(
        &self,
        vault: &VaultId,
        after: Option<&Name>,
        limit: usize,
    ) -> Result<Vec<HeldEntry>, ClientError> {
        self.call_idem(
            RpcOp::Held {
                vault: *vault,
                after: after.copied(),
                limit,
            },
            true,
        )
        .await
    }

    /// `Objects`: one page, sorted by name.
    ///
    /// # Errors
    ///
    /// [`ClientError`].
    pub async fn objects(
        &self,
        vault: &VaultId,
        after: Option<&Name>,
        limit: usize,
    ) -> Result<Vec<ObjectEntry>, ClientError> {
        self.call_idem(
            RpcOp::Objects {
                vault: *vault,
                after: after.copied(),
                limit,
            },
            true,
        )
        .await
    }

    /// `Exists`: which of `names` the gateway does not hold.
    ///
    /// # Errors
    ///
    /// [`ClientError`].
    pub async fn exists(&self, vault: &VaultId, names: &[Name]) -> Result<Vec<Name>, ClientError> {
        let missing: Missing = self
            .call_idem(
                RpcOp::Exists {
                    vault: *vault,
                    names: names.to_vec(),
                },
                true,
            )
            .await?;
        Ok(missing.missing)
    }

    /// `Get`, whole or one range. Whole objects are checked against their digest.
    ///
    /// # Errors
    ///
    /// [`ClientError`]; [`ClientError::Damaged`] on digest mismatch.
    pub async fn get(
        &self,
        vault: &VaultId,
        name: &Name,
        range: Option<ByteRange>,
    ) -> Result<Vec<u8>, ClientError> {
        self.retrying(|| self.get_once(vault, name, range, MAX_OBJECT_BYTES))
            .await
    }

    pub async fn get_bounded(
        &self,
        vault: &VaultId,
        name: &Name,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClientError> {
        self.retrying(|| self.get_once(vault, name, None, max_bytes.min(MAX_OBJECT_BYTES)))
            .await
    }

    /// Convenience alias for ranged `get`.
    ///
    /// # Errors
    ///
    /// As [`Self::get`].
    pub async fn get_range(
        &self,
        vault: &VaultId,
        name: &Name,
        range: ByteRange,
    ) -> Result<Vec<u8>, ClientError> {
        self.get(vault, name, Some(range)).await
    }

    async fn get_once(
        &self,
        vault: &VaultId,
        name: &Name,
        range: Option<ByteRange>,
        max_bytes: u64,
    ) -> Result<Vec<u8>, ClientError> {
        let token = self.require_token()?;
        let (mut send, mut recv) = self.open_stream().await?;
        let req = RpcRequest {
            op: RpcOp::Get {
                vault: *vault,
                name: *name,
                range: range.map(|r| r.header()),
            },
            token: Some(token),
        };
        self.write_request_header(&mut send, &req).await?;
        let _ = send.finish();
        let response = self.read_response_header(&mut recv).await?;
        match response {
            RpcResponse::Object {
                size,
                digest,
                partial,
                ..
            } => {
                if size > max_bytes {
                    return Err(ClientError::Protocol(format!(
                        "an object over the {max_bytes}-byte read limit"
                    )));
                }
                let bytes = self.read_stream_exact(&mut recv, size).await?;
                if !partial
                    && let Some(declared) = digest
                    && Digest::of(&bytes) != declared
                {
                    return Err(ClientError::Damaged(format!(
                        "{name} does not hash to the digest it came with"
                    )));
                }
                Ok(bytes)
            }
            RpcResponse::Refused { refusal } => Err(refusal_from_body(&refusal)),
            _ => Err(ClientError::Protocol(
                "unexpected RPC response for Get".to_owned(),
            )),
        }
    }

    /// `HeadObject` (`stat`).
    ///
    /// # Errors
    ///
    /// [`ClientError`].
    pub async fn stat(&self, vault: &VaultId, name: &Name) -> Result<ObjectStat, ClientError> {
        self.retrying(|| self.stat_once(vault, name)).await
    }

    async fn stat_once(&self, vault: &VaultId, name: &Name) -> Result<ObjectStat, ClientError> {
        let token = self.require_token()?;
        let (mut send, mut recv) = self.open_stream().await?;
        let req = RpcRequest {
            op: RpcOp::HeadObject {
                vault: *vault,
                name: *name,
            },
            token: Some(token),
        };
        self.write_request_header(&mut send, &req).await?;
        let _ = send.finish();
        match self.read_response_header(&mut recv).await? {
            RpcResponse::ObjectStat { size, digest } => Ok(ObjectStat { size, digest }),
            RpcResponse::Refused { refusal } => Err(refusal_from_body(&refusal)),
            _ => Err(ClientError::Protocol(
                "unexpected RPC response for HeadObject".to_owned(),
            )),
        }
    }

    /// `Bundle` of frames already in memory.
    ///
    /// # Errors
    ///
    /// As [`Self::bundle_parts`].
    pub async fn bundle(
        &self,
        vault: &VaultId,
        frames: &[Frame],
    ) -> Result<BundleAnswer, ClientError> {
        let parts = frames
            .iter()
            .map(|frame| Part {
                name: frame.name,
                digest: frame.digest,
                source: Source::Bytes(Bytes::copy_from_slice(&frame.bytes)),
            })
            .collect();
        self.bundle_parts(vault, parts).await
    }

    /// `Bundle`: stream parts from memory or files over one QUIC stream.
    ///
    /// # Errors
    ///
    /// [`ClientError`].
    pub async fn bundle_parts(
        &self,
        vault: &VaultId,
        parts: Vec<Part>,
    ) -> Result<BundleAnswer, ClientError> {
        self.retrying(|| self.bundle_once(vault, parts.clone()))
            .await
    }

    async fn bundle_once(
        &self,
        vault: &VaultId,
        parts: Vec<Part>,
    ) -> Result<BundleAnswer, ClientError> {
        let token = self.require_token()?;
        let mut measured = Vec::with_capacity(parts.len());
        let mut length = 0_u64;
        for part in parts {
            let len = match &part.source {
                Source::Bytes(bytes) => bytes.len() as u64,
                Source::File(path) => tokio::fs::metadata(path).await?.len(),
            };
            length = length.saturating_add(HEADER_LEN as u64).saturating_add(len);
            measured.push((part, len));
        }
        if length > MAX_BUNDLE_BYTES {
            return Err(Refusal::TooLarge {
                limit: MAX_BUNDLE_BYTES,
            }
            .into());
        }
        let (mut send, mut recv) = self.open_stream().await?;
        let req = RpcRequest {
            op: RpcOp::Bundle {
                vault: *vault,
                content_length: length,
            },
            token: Some(token),
        };
        self.write_request_header(&mut send, &req).await?;

        // Stream each frame header + bytes without holding the bundle in RAM.
        // If the server refuses early (e.g. UNAUTHORIZED/MOVED/FROZEN), it
        // writes the refusal and finishes/stops the stream; check `recv` when
        // a write fails so we surface the typed refusal instead of Unreachable!
        let write_outcome: Result<(), ClientError> = async {
            for (part, len) in measured {
                let hdr = frame_header(&part.name, &part.digest, len);
                self.write_chunk(&mut send, &hdr).await?;
                match part.source {
                    Source::Bytes(bytes) => {
                        if !bytes.is_empty() {
                            self.write_chunk(&mut send, &bytes).await?;
                        }
                    }
                    Source::File(path) => {
                        let mut file = tokio::fs::File::open(&path).await?;
                        let mut remaining = len;
                        let mut buf = vec![0_u8; FILE_CHUNK];
                        while remaining > 0 {
                            let want = usize::try_from(remaining.min(FILE_CHUNK as u64))
                                .unwrap_or(FILE_CHUNK);
                            let n = file.read(&mut buf[..want]).await?;
                            if n == 0 {
                                return Err(ClientError::Io(std::io::Error::new(
                                    std::io::ErrorKind::UnexpectedEof,
                                    format!("{} ended {remaining} bytes early", path.display()),
                                )));
                            }
                            self.write_chunk(&mut send, &buf[..n]).await?;
                            remaining -= n as u64;
                        }
                    }
                }
            }
            let _ = send.finish();
            Ok(())
        }
        .await;

        if let Err(write_err) = write_outcome {
            if matches!(write_err, ClientError::Io(_)) {
                return Err(write_err);
            }
            // Check if the server already sent a typed refusal (e.g. UNAUTHORIZED).
            if let Ok(RpcResponse::Refused { refusal }) = self.read_response_header(&mut recv).await
            {
                return Err(refusal_from_body(&refusal));
            }
            return Err(write_err);
        }

        self.decode_json_response(self.read_response_header(&mut recv).await?)
    }

    /// `Fetch`, collected into a `Vec<Frame>`.
    ///
    /// # Errors
    ///
    /// As [`Self::fetch_each`].
    pub async fn fetch(&self, vault: &VaultId, names: &[Name]) -> Result<Vec<Frame>, ClientError> {
        let mut frames = Vec::new();
        self.fetch_each(vault, names, |frame| {
            frames.push(frame);
            Ok(())
        })
        .await?;
        Ok(frames)
    }

    /// `Fetch`, streaming frame by frame.
    ///
    /// # Errors
    ///
    /// [`ClientError`].
    pub async fn fetch_each(
        &self,
        vault: &VaultId,
        names: &[Name],
        each: impl FnMut(Frame) -> std::io::Result<()>,
    ) -> Result<usize, ClientError> {
        self.fetch_each_bounded(vault, names, MAX_OBJECT_BYTES, each)
            .await
    }

    pub async fn fetch_each_bounded(
        &self,
        vault: &VaultId,
        names: &[Name],
        max_object_bytes: u64,
        mut each: impl FnMut(Frame) -> std::io::Result<()>,
    ) -> Result<usize, ClientError> {
        let max_object_bytes = max_object_bytes.min(MAX_OBJECT_BYTES);
        let mut tried = 0;
        loop {
            let before = self.dropped.load(Ordering::Relaxed);
            let mut delivered = 0;
            let outcome = Box::pin(
                self.fetch_once(vault, names, max_object_bytes, &mut |frame| {
                    delivered += 1;
                    each(frame)
                }),
            )
            .await;
            match outcome {
                Err(error) if delivered == 0 && self.again(&error, &mut tried, before).await? => {}
                other => return other,
            }
        }
    }

    async fn fetch_once(
        &self,
        vault: &VaultId,
        names: &[Name],
        max_object_bytes: u64,
        each: &mut impl FnMut(Frame) -> std::io::Result<()>,
    ) -> Result<usize, ClientError> {
        let token = self.require_token()?;
        let (mut send, mut recv) = self.open_stream().await?;
        let req = RpcRequest {
            op: RpcOp::Fetch {
                vault: *vault,
                names: names.to_vec(),
            },
            token: Some(token),
        };
        self.write_request_header(&mut send, &req).await?;
        let _ = send.finish();
        match self.read_response_header(&mut recv).await? {
            RpcResponse::FetchStream { .. } => {}
            RpcResponse::Refused { refusal } => return Err(refusal_from_body(&refusal)),
            _ => {
                return Err(ClientError::Protocol(
                    "unexpected RPC response for Fetch".to_owned(),
                ));
            }
        }
        let mut decoder = Decoder::new();
        let mut current = None;
        let mut count = 0;
        let mut buf = vec![0_u8; 64 * 1024];
        loop {
            let n = self.read_chunk(&mut recv, &mut buf).await?;
            if n == 0 {
                break;
            }
            let mut rest = &buf[..n];
            loop {
                let (step, used) = decoder.step(rest).map_err(not_a_bundle)?;
                rest = &rest[used..];
                let Some(step) = step else { break };
                count += usize::from(take(step, &mut current, max_object_bytes, each)?);
            }
        }
        while let (Some(step), _) = decoder.step(&[]).map_err(not_a_bundle)? {
            count += usize::from(take(step, &mut current, max_object_bytes, each)?);
        }
        decoder.finish().map_err(not_a_bundle)?;
        Ok(count)
    }

    /// `Delete`.
    ///
    /// # Errors
    ///
    /// [`ClientError`].
    pub async fn delete(
        &self,
        vault: &VaultId,
        request: &DeleteRequest,
    ) -> Result<DeleteAnswer, ClientError> {
        self.call_json(
            RpcOp::Delete {
                vault: *vault,
                request: request.clone(),
            },
            true,
        )
        .await
    }

    /// `Check`.
    ///
    /// # Errors
    ///
    /// [`ClientError`].
    pub async fn check(
        &self,
        vault: &VaultId,
        request: &CheckRequest,
    ) -> Result<Checked, ClientError> {
        self.call_json(
            RpcOp::Check {
                vault: *vault,
                request: request.clone(),
            },
            true,
        )
        .await
    }

    /// `Undo`.
    ///
    /// # Errors
    ///
    /// [`ClientError`].
    pub async fn undo(
        &self,
        vault: &VaultId,
        request: &UndoRequest,
    ) -> Result<Undone, ClientError> {
        self.call_json(
            RpcOp::Undo {
                vault: *vault,
                request: request.clone(),
            },
            true,
        )
        .await
    }

    /// `Revoke`.
    ///
    /// # Errors
    ///
    /// [`ClientError`].
    pub async fn revoke(&self, vault: &VaultId) -> Result<Revoked, ClientError> {
        self.call_json(RpcOp::Revoke { vault: *vault }, true).await
    }

    /// `PutDiscoveryPacket`: upload an opaque signed Pkarr discovery packet
    /// (`SignedPacket::as_bytes()`) for the gateway to re-announce hourly.
    ///
    /// # Errors
    ///
    /// [`ClientError`].
    pub async fn put_discovery_packet(
        &self,
        vault: &VaultId,
        slot: u8,
        packet: Vec<u8>,
    ) -> Result<(), ClientError> {
        self.call_idem(
            RpcOp::PutDiscoveryPacket {
                vault: *vault,
                slot,
                packet,
            },
            true,
        )
        .await
    }

    /// What the gateway is, to this phone, right now.
    pub async fn reach(&self, vault: Option<&VaultId>) -> Reach {
        if let Err(error) = self.info().await {
            return error.reach();
        }
        let Some(vault) = vault else {
            return Reach::Ok;
        };
        match self.head(vault).await {
            Ok(_) | Err(ClientError::Refused(Refusal::NoHead { .. })) => Reach::Ok,
            Err(error) => error.reach(),
        }
    }

    // ─── the plumbing ────────────────────────────────────────────────────────

    fn require_token(&self) -> Result<Token, ClientError> {
        self.token().ok_or(ClientError::NoToken)
    }

    async fn call_json<T: DeserializeOwned>(
        &self,
        op: RpcOp,
        authorized: bool,
    ) -> Result<T, ClientError> {
        let token = if authorized {
            Some(self.require_token()?)
        } else {
            None
        };
        let (mut send, mut recv) = self.open_stream().await?;
        let req = RpcRequest { op, token };
        self.write_request_header(&mut send, &req).await?;
        let _ = send.finish();
        let response = self.read_response_header(&mut recv).await?;
        self.decode_json_response(response)
    }

    async fn call_idem<T: DeserializeOwned>(
        &self,
        op: RpcOp,
        authorized: bool,
    ) -> Result<T, ClientError> {
        self.retrying(|| self.call_json(op.clone(), authorized))
            .await
    }

    fn decode_json_response<T: DeserializeOwned>(
        &self,
        response: RpcResponse,
    ) -> Result<T, ClientError> {
        match response {
            RpcResponse::Ok { body } => {
                let value = body.unwrap_or(serde_json::Value::Null);
                serde_json::from_value(value)
                    .map_err(|error| ClientError::Protocol(error.to_string()))
            }
            RpcResponse::Refused { refusal } => Err(refusal_from_body(&refusal)),
            _ => Err(ClientError::Protocol(
                "unexpected RPC response shape".to_owned(),
            )),
        }
    }

    async fn retrying<T, Fut>(&self, mut attempt: impl FnMut() -> Fut) -> Result<T, ClientError>
    where
        Fut: std::future::Future<Output = Result<T, ClientError>>,
    {
        let mut tried = 0;
        loop {
            let before = self.dropped.load(Ordering::Relaxed);
            match Box::pin(attempt()).await {
                Err(error) if self.again(&error, &mut tried, before).await? => {}
                other => return other,
            }
        }
    }

    async fn again(
        &self,
        error: &ClientError,
        tried: &mut usize,
        dropped_before: usize,
    ) -> Result<bool, ClientError> {
        if *tried >= MAX_RETRIES {
            return Ok(false);
        }
        match error {
            ClientError::Refused(Refusal::Busy { retry_after_ms }) => {
                *tried += 1;
                self.retries.fetch_add(1, Ordering::Relaxed);
                self.pause(*retry_after_ms).await?;
                Ok(true)
            }
            ClientError::Unreachable(_)
                if self.dropped.load(Ordering::Relaxed) != dropped_before =>
            {
                *tried += 1;
                self.retries.fetch_add(1, Ordering::Relaxed);
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    async fn pause(&self, ms: u64) -> Result<(), ClientError> {
        if let Ok(mut waits) = self.busy_waits.lock() {
            waits.push(ms);
        }
        let limits = self.limits();
        let mut left = Duration::from_millis(ms).min(limits.busy_cap);
        while !left.is_zero() {
            if self.stopped() {
                return Err(ClientError::Io(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "stopped by the caller",
                )));
            }
            let step = left.min(limits.poll);
            tokio::time::sleep(step).await;
            left -= step;
        }
        Ok(())
    }

    async fn open_stream(&self) -> Result<(SendStream, RecvStream), ClientError> {
        let mut live = self.live.lock().await;
        for attempt in 0..2 {
            if live
                .as_ref()
                .is_none_or(|active| active.conn.close_reason().is_some())
            {
                if let Some(old) = live.take() {
                    old.endpoint.close().await;
                }
                let conn = self
                    .guarded(CONNECT_TIMEOUT, "dialling", self.connect())
                    .await??;
                *live = Some(conn);
            }
            let Some(active) = live.as_ref() else {
                continue;
            };
            match self
                .guarded(
                    self.limits().header,
                    "opening stream",
                    active.conn.open_bi(),
                )
                .await
            {
                Ok(Ok(streams)) => return Ok(streams),
                Ok(Err(_)) if attempt == 0 => {
                    if let Some(old) = live.take() {
                        old.endpoint.close().await;
                    }
                }
                Ok(Err(error)) => {
                    if let Some(old) = live.take() {
                        old.endpoint.close().await;
                    }
                    self.dropped.fetch_add(1, Ordering::Relaxed);
                    return Err(ClientError::Unreachable(error.to_string()));
                }
                Err(error) => {
                    if let Some(old) = live.take() {
                        old.endpoint.close().await;
                    }
                    return Err(error);
                }
            }
        }
        Err(ClientError::Unreachable(
            "the connection closed before a stream could open".to_owned(),
        ))
    }

    /// Build an ephemeral outbound-only iroh endpoint (NO `.alpns()`, NO
    /// `.accept()`) and dial `self.destination`.
    async fn connect(&self) -> Result<LiveConn, ClientError> {
        let mut raw_key = [0_u8; 32];
        rand::rngs::OsRng
            .try_fill_bytes(&mut raw_key)
            .map_err(|error| ClientError::Unreachable(format!("OS RNG failed: {error}")))?;
        let secret_key = SecretKey::from_bytes(&raw_key);

        let endpoint_id = EndpointId::from_bytes(self.destination.gateway_id.as_bytes())
            .map_err(|_| ClientError::Untrusted)?;

        let relay_url: Option<RelayUrl> = match &self.destination.relay_url {
            Some(url) => Some(url.parse().map_err(|error| {
                ClientError::Unreachable(format!("invalid relay url: {error}"))
            })?),
            None => None,
        };

        let mut addrs: Vec<TransportAddr> = Vec::new();
        if let Some(ref url) = relay_url {
            addrs.push(TransportAddr::Relay(url.clone()));
        }
        if !self.relay_only.load(Ordering::SeqCst) {
            for raw in &self.destination.addrs {
                if let Ok(sock) = raw.parse::<SocketAddr>() {
                    addrs.push(TransportAddr::Ip(sock));
                } else if let Ok(resolved) = tokio::net::lookup_host(raw).await {
                    for sock in resolved {
                        addrs.push(TransportAddr::Ip(sock));
                    }
                }
            }
        }

        if addrs.is_empty() {
            return Err(ClientError::Unreachable(
                "no usable address or relay for gateway".to_owned(),
            ));
        }

        let mut builder = match (&relay_url, self.destination.custom_relay) {
            (Some(url), true) => Endpoint::builder(presets::Minimal)
                .relay_mode(RelayMode::Custom(RelayMap::from(url.clone()))),
            (Some(url), false) => {
                // Support both public n0 relays and explicit relay URLs cleanly.
                let is_local_http = url.as_str().starts_with("http://");
                if is_local_http {
                    Endpoint::builder(presets::Minimal)
                        .relay_mode(RelayMode::Custom(RelayMap::from(url.clone())))
                } else {
                    Endpoint::builder(presets::N0)
                }
            }
            (None, _) => Endpoint::builder(presets::Minimal).relay_mode(RelayMode::Disabled),
        };

        builder = builder
            .crypto_provider(crate::pq_crypto_provider())
            .secret_key(secret_key)
            .portmapper_config(iroh::endpoint::PortmapperConfig::Disabled)
            .transport_config(
                iroh::endpoint::QuicTransportConfig::builder()
                    .enable_segmentation_offload(false)
                    .build(),
            );
        if self.relay_only.load(Ordering::SeqCst) {
            builder = builder.clear_ip_transports();
        }

        let endpoint = builder.bind().await.map_err(|error| {
            ClientError::Unreachable(format!("binding client endpoint: {error}"))
        })?;

        let target = EndpointAddr::from_parts(endpoint_id, addrs);
        self.dials.fetch_add(1, Ordering::Relaxed);
        let conn = endpoint.connect(target, ALPN).await.map_err(|error| {
            let msg = format!("{error:#}");
            if is_untrusted_connect_error(&msg) {
                ClientError::Untrusted
            } else {
                ClientError::Unreachable(msg)
            }
        })?;

        Ok(LiveConn { endpoint, conn })
    }

    async fn write_request_header(
        &self,
        send: &mut SendStream,
        request: &RpcRequest,
    ) -> Result<(), ClientError> {
        let bytes = serde_json::to_vec(request)
            .map_err(|error| ClientError::Protocol(error.to_string()))?;
        let len = u32::try_from(bytes.len())
            .map_err(|_| ClientError::Protocol("request header too large".to_owned()))?;
        let mut framed = Vec::with_capacity(4 + bytes.len());
        framed.extend_from_slice(&len.to_be_bytes());
        framed.extend_from_slice(&bytes);
        self.write_chunk(send, &framed).await
    }

    async fn write_chunk(&self, send: &mut SendStream, bytes: &[u8]) -> Result<(), ClientError> {
        let outcome = self
            .guarded(
                self.limits().header,
                "sending request",
                send.write_all(bytes),
            )
            .await;
        match outcome {
            Ok(Ok(())) => {
                self.progress.fetch_add(1, Ordering::Relaxed);
                Ok(())
            }
            Ok(Err(error)) => {
                self.mark_dropped().await;
                Err(ClientError::Unreachable(error.to_string()))
            }
            Err(error) => {
                self.drop_connection().await;
                Err(error)
            }
        }
    }

    async fn read_response_header(
        &self,
        recv: &mut RecvStream,
    ) -> Result<RpcResponse, ClientError> {
        let mut len_buf = [0_u8; 4];
        self.read_exact_stream(
            recv,
            &mut len_buf,
            self.limits().header,
            "waiting for the answer",
        )
        .await?;
        let len = u32::from_be_bytes(len_buf) as usize;
        if len > MAX_ANSWER_BYTES {
            return Err(ClientError::Protocol(format!(
                "an answer header over {MAX_ANSWER_BYTES} bytes"
            )));
        }
        let mut buf = vec![0_u8; len];
        self.read_exact_stream(
            recv,
            &mut buf,
            self.limits().idle,
            "reading the answer header",
        )
        .await?;
        serde_json::from_slice(&buf).map_err(|error| ClientError::Protocol(error.to_string()))
    }

    async fn read_exact_stream(
        &self,
        recv: &mut RecvStream,
        mut buf: &mut [u8],
        limit: Duration,
        what: &str,
    ) -> Result<(), ClientError> {
        while !buf.is_empty() {
            let outcome = self.guarded(limit, what, recv.read(buf)).await;
            match outcome {
                Ok(Ok(Some(n))) if n > 0 => {
                    self.progress.fetch_add(1, Ordering::Relaxed);
                    buf = &mut buf[n..];
                }
                Ok(Ok(_)) => {
                    self.mark_dropped().await;
                    return Err(ClientError::Unreachable(
                        "the gateway closed the stream before answering".to_owned(),
                    ));
                }
                Ok(Err(error)) => {
                    self.mark_dropped().await;
                    return Err(ClientError::Unreachable(error.to_string()));
                }
                Err(error) => {
                    self.drop_connection().await;
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    async fn read_chunk(
        &self,
        recv: &mut RecvStream,
        buf: &mut [u8],
    ) -> Result<usize, ClientError> {
        let outcome = self
            .guarded(self.limits().idle, "reading the answer", recv.read(buf))
            .await;
        match outcome {
            Ok(Ok(Some(n))) => {
                self.progress.fetch_add(1, Ordering::Relaxed);
                Ok(n)
            }
            Ok(Ok(None)) => Ok(0),
            Ok(Err(error)) => {
                self.mark_dropped().await;
                Err(ClientError::Unreachable(error.to_string()))
            }
            Err(error) => {
                self.drop_connection().await;
                Err(error)
            }
        }
    }

    async fn read_stream_exact(
        &self,
        recv: &mut RecvStream,
        len: u64,
    ) -> Result<Vec<u8>, ClientError> {
        let mut out = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
        let mut remaining = len;
        let mut buf = vec![0_u8; 64 * 1024];
        while remaining > 0 {
            let want = usize::try_from(remaining.min(buf.len() as u64)).unwrap_or(buf.len());
            let n = self.read_chunk(recv, &mut buf[..want]).await?;
            if n == 0 {
                self.mark_dropped().await;
                return Err(ClientError::Unreachable(
                    "the gateway cut the object stream short".to_owned(),
                ));
            }
            out.extend_from_slice(&buf[..n]);
            remaining -= n as u64;
        }
        Ok(out)
    }

    async fn mark_dropped(&self) {
        self.dropped.fetch_add(1, Ordering::Relaxed);
        self.drop_connection().await;
    }
}

fn is_untrusted_connect_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("certificate")
        || lower.contains("crypto")
        || lower.contains("invalid peer")
        || lower.contains("peer id")
        || lower.contains("public key")
}

fn handshake(answer: Result<serde_json::Value, ClientError>) -> Result<Info, ClientError> {
    let value = answer?;
    let protocol: u32 = serde_json::from_value(value.get("protocol").cloned().unwrap_or_default())
        .map_err(|error| ClientError::Protocol(error.to_string()))?;
    if protocol < REQUIRED_PROTOCOL {
        return Err(ClientError::GatewayTooOld {
            found: protocol,
            required: REQUIRED_PROTOCOL,
        });
    }
    serde_json::from_value(value).map_err(|error| ClientError::Protocol(error.to_string()))
}

fn refusal_from_body(body: &crate::rules::code::RefusalBody) -> ClientError {
    if body.code == Code::Internal {
        return ClientError::GatewayFault;
    }
    Refusal::from_body(body).map_or_else(
        || {
            ClientError::Protocol(format!(
                "a {} refusal without the companion its code requires",
                body.code
            ))
        },
        ClientError::Refused,
    )
}

fn take(
    step: Step<'_>,
    current: &mut Option<Frame>,
    max_object_bytes: u64,
    each: &mut impl FnMut(Frame) -> std::io::Result<()>,
) -> Result<bool, ClientError> {
    match step {
        Step::Header(header) => {
            if header.len > max_object_bytes {
                return Err(ClientError::Protocol(format!(
                    "a fetched frame of {} bytes, over the {max_object_bytes}-byte read limit",
                    header.len
                )));
            }
            *current = Some(Frame {
                name: header.name,
                digest: header.digest,
                bytes: Vec::with_capacity(usize::try_from(header.len).unwrap_or(0)),
            });
            Ok(false)
        }
        Step::Body(bytes) => {
            if let Some(frame) = current {
                frame.bytes.extend_from_slice(bytes);
            }
            Ok(false)
        }
        Step::End => {
            let Some(frame) = current.take() else {
                return Ok(false);
            };
            if Digest::of(&frame.bytes) != frame.digest {
                return Err(ClientError::Damaged(format!(
                    "{} does not hash to its digest",
                    frame.name
                )));
            }
            each(frame)?;
            Ok(true)
        }
    }
}

fn not_a_bundle(refusal: Refusal) -> ClientError {
    ClientError::Protocol(format!("a fetch answer that is not a bundle: {refusal}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::ids::GatewayId;

    fn info(protocol: u32) -> serde_json::Value {
        serde_json::to_value(Info {
            gateway_id: GatewayId::from_bytes([1; 32]),
            incarnation: crate::rules::ids::Incarnation::from_bytes([2; 16]),
            protocol,
            time_ms: 0,
            label: None,
        })
        .expect("Info JSON")
    }

    #[test]
    fn an_older_gateway_is_too_old_and_never_spoken_to() {
        assert!(matches!(
            handshake(Ok(info(0))),
            Err(ClientError::GatewayTooOld {
                found: 0,
                required: REQUIRED_PROTOCOL
            })
        ));
        assert!(matches!(
            handshake(Err(ClientError::Refused(Refusal::NotFound { name: None }))),
            Err(ClientError::Refused(Refusal::NotFound { .. }))
        ));
        assert!(handshake(Ok(info(REQUIRED_PROTOCOL))).is_ok());
    }

    #[test]
    fn current_protocol_requires_an_incarnation_and_older_protocols_do_not_parse_it() {
        let mut body = info(REQUIRED_PROTOCOL);
        body.as_object_mut()
            .expect("Info object")
            .remove("incarnation");
        assert!(matches!(
            handshake(Ok(body.clone())),
            Err(ClientError::Protocol(_))
        ));
        body["protocol"] = serde_json::json!(REQUIRED_PROTOCOL - 1);
        assert!(matches!(
            handshake(Ok(body)),
            Err(ClientError::GatewayTooOld {
                found: 2,
                required: 3
            })
        ));
    }

    #[test]
    fn a_bounded_fetch_header_is_refused_before_allocating_its_frame() {
        let header = crate::rules::bundle::FrameHeader {
            name: Name::from_bytes([3; 32]),
            digest: Digest::from_bytes([4; 32]),
            len: MAX_OBJECT_BYTES,
        };
        let mut current = None;
        let mut delivered = 0;
        let result = take(Step::Header(header), &mut current, 128 * 1024, &mut |_| {
            delivered += 1;
            Ok(())
        });
        assert!(matches!(result, Err(ClientError::Protocol(_))));
        assert!(current.is_none());
        assert_eq!(delivered, 0);
    }
}
