//! THE LISTENER, AND THE ONLY FILE IN THIS CRATE THAT ACCEPTS (#1080).
//!
//! The phone is the vault and a client: it dials, and accepts no inbound
//! connection. The gateway is the thing it dials, so this file binds its iroh
//! QUIC endpoint, advertises [`crate::rules::wire::ALPN`], accepts inbound
//! connections and bidirectional streams, and hands each stream to
//! [`crate::server::rpc::handle_stream`]. `cargo xtask rules`'
//! `no-listening-socket` allows this file by name and no other in the crate;
//! the test harness binds through [`GatewayEndpoint::bind`] here.
//!
//! The Bonjour advertisement lives here too: answering a LAN's queries is
//! listening, and every way in belongs in the one file a reader checks.

use std::future::Future;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use iroh::endpoint::{Connection, VarInt, WeakConnectionHandle, presets};
#[cfg(feature = "test-harness")]
use iroh::endpoint::{RecvStream, SendStream};
use iroh::{Endpoint, EndpointAddr, RelayMap, RelayMode, RelayUrl, SecretKey};

use crate::rules::ids::GatewayId;
use crate::rules::short_code::ShortCode;
use crate::rules::wire::ALPN;
use crate::server::{Handle, OpenError};

/// The Bonjour service type a gateway advertises and a phone browses.
pub const SERVICE_TYPE: &str = "_centraid-gateway._tcp.local.";

/// The Bonjour service type used for LAN short-code pairing when `--relay off`.
pub const PAIR_SERVICE_TYPE: &str = "_centraid-pair._udp.local.";

/// How the gateway uses iroh relays.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum RelayConfig {
    /// Use the default public iroh relays and Pkarr address publishing.
    #[default]
    Default,
    /// Use one explicit relay URL (`https://...` or `http://...`).
    Custom(String),
    /// Disable relays completely (LAN / direct-only mode).
    Off,
}

impl RelayConfig {
    /// Parse `--relay <url|default|off>`.
    ///
    /// # Errors
    ///
    /// Returns an error string when the value is neither `default`, `off`, nor
    /// a valid `http://` / `https://` URL.
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.eq_ignore_ascii_case("off") || trimmed.eq_ignore_ascii_case("none") {
            return Ok(Self::Off);
        }
        if trimmed.eq_ignore_ascii_case("default") {
            return Ok(Self::Default);
        }
        if !crate::rules::payload::is_relay_url(trimmed) {
            return Err(format!(
                "invalid --relay value {trimmed:?}; expected 'default', 'off', or an https:///http:// URL"
            ));
        }
        Ok(Self::Custom(trimmed.to_owned()))
    }

    /// String form persisted in `serve.json` and CLI arguments.
    #[must_use]
    pub fn as_arg(&self) -> &str {
        match self {
            Self::Default => "default",
            Self::Custom(url) => url.as_str(),
            Self::Off => "off",
        }
    }
}

/// A bound iroh QUIC endpoint accepting Centraid backup connections.
pub struct GatewayEndpoint {
    endpoint: Endpoint,
    cable: Arc<Cable>,
    relay: RelayConfig,
}

impl core::fmt::Debug for GatewayEndpoint {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("GatewayEndpoint")
            .field("endpoint_id", &self.endpoint_id())
            .field("local_addrs", &self.local_addrs())
            .field("relay", &self.relay)
            .finish_non_exhaustive()
    }
}

impl GatewayEndpoint {
    /// Bind an iroh endpoint with `secret_key`, optional `bind_addr`, `relay`
    /// policy, and [`ALPN`].
    ///
    /// # Errors
    ///
    /// [`OpenError`] if the relay URL is invalid or the UDP socket cannot bind.
    pub async fn bind(
        secret_key: SecretKey,
        bind_addr: Option<SocketAddr>,
        relay: RelayConfig,
        cable: Arc<Cable>,
    ) -> Result<Self, OpenError> {
        Self::bind_with_options(
            secret_key,
            bind_addr,
            relay,
            cable,
            vec![ALPN.to_vec()],
            false,
        )
        .await
    }

    /// Bind with explicit ALPNs and optional IP-transport clearing (for relayed
    /// transport tests).
    ///
    /// # Errors
    ///
    /// [`OpenError`] if the relay URL is invalid or the endpoint cannot bind.
    pub async fn bind_with_options(
        secret_key: SecretKey,
        bind_addr: Option<SocketAddr>,
        relay: RelayConfig,
        cable: Arc<Cable>,
        alpns: Vec<Vec<u8>>,
        clear_ip: bool,
    ) -> Result<Self, OpenError> {
        let mut builder = match &relay {
            RelayConfig::Default => Endpoint::builder(presets::N0),
            RelayConfig::Custom(url) => {
                let relay_url: RelayUrl = url.parse().map_err(|error| {
                    OpenError::Transport(format!("invalid relay url {url}: {error}"))
                })?;
                Endpoint::builder(presets::Minimal)
                    .relay_mode(RelayMode::Custom(RelayMap::from(relay_url)))
            }
            RelayConfig::Off => Endpoint::builder(presets::Minimal)
                .relay_mode(RelayMode::Disabled)
                .portmapper_config(iroh::endpoint::PortmapperConfig::Disabled),
        };
        builder = builder
            .crypto_provider(crate::pq_crypto_provider())
            .secret_key(secret_key)
            .alpns(alpns);
        if clear_ip {
            builder = builder.clear_ip_transports();
        } else if let Some(addr) = bind_addr {
            builder = builder
                .clear_ip_transports()
                .bind_addr(addr)
                .map_err(|error| OpenError::Transport(format!("binding {addr}: {error}")))?;
        }
        let endpoint = builder
            .bind()
            .await
            .map_err(|error| OpenError::Transport(format!("binding iroh endpoint: {error}")))?;
        Ok(Self {
            endpoint,
            cable,
            relay,
        })
    }

    /// Underlying iroh endpoint.
    #[must_use]
    pub const fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// The gateway's 32-byte Ed25519 [`GatewayId`].
    #[must_use]
    pub fn endpoint_id(&self) -> GatewayId {
        GatewayId::from_bytes(*self.endpoint.id().as_bytes())
    }

    /// Bound local UDP socket addresses.
    #[must_use]
    pub fn local_addrs(&self) -> Vec<SocketAddr> {
        self.endpoint.bound_sockets()
    }

    /// The active home relay URL, if connected to a relay.
    #[must_use]
    pub fn relay_url(&self) -> Option<String> {
        self.endpoint
            .addr()
            .relay_urls()
            .next()
            .map(ToString::to_string)
    }

    /// Current full [`EndpointAddr`].
    #[must_use]
    pub fn endpoint_addr(&self) -> EndpointAddr {
        self.endpoint.addr()
    }

    /// The configured relay policy.
    #[must_use]
    pub const fn relay_config(&self) -> &RelayConfig {
        &self.relay
    }

    /// Wait until the endpoint has established a home relay (when relays are enabled).
    pub async fn online(&self) {
        if !matches!(self.relay, RelayConfig::Off) {
            self.endpoint.online().await;
        }
    }
}

// ─── the cable ──────────────────────────────────────────────────────────────

/// THE CONNECTIONS BETWEEN THIS GATEWAY AND ITS PHONES, AS A TEST CUTS THEM
/// (#1080, the adversarial sweep).
///
/// A cut closes every active QUIC connection and refuses every new one. A
/// stall holds every stream read/write silent forever until cut or dropped.
/// A budget lets that many more bytes cross one way and then cuts.
#[derive(Debug, Default)]
pub struct Cable {
    cut: AtomicBool,
    stalled: AtomicBool,
    budgeted: AtomicBool,
    budgets: Mutex<Budgets>,
    connections_list: Mutex<Vec<WeakConnectionHandle>>,
    sent: AtomicU64,
    connections: AtomicU64,
}

#[derive(Debug, Default)]
struct Budgets {
    sent: Option<u64>,
    answered: Option<u64>,
}

#[derive(Debug, Clone, Copy)]
enum Way {
    Sent,
    Answered,
}

impl Budgets {
    const fn of(&mut self, way: Way) -> &mut Option<u64> {
        match way {
            Way::Sent => &mut self.sent,
            Way::Answered => &mut self.answered,
        }
    }
}

impl Cable {
    /// Cut every active connection now, and refuse every new one.
    pub fn cut(&self) {
        self.cut.store(true, Ordering::SeqCst);
        let handles = std::mem::take(
            &mut *self
                .connections_list
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        for handle in handles {
            if let Some(conn) = handle.upgrade() {
                conn.close(VarInt::from_u32(1), b"cable cut");
            }
        }
    }

    /// Hold every stream open and silent: reads and writes never complete.
    pub fn stall(&self) {
        self.stalled.store(true, Ordering::SeqCst);
    }

    /// Let `bytes` more of what the phones send through, then cut.
    pub fn cut_after(&self, bytes: u64) {
        self.budget(Way::Sent, bytes);
    }

    /// Let `bytes` more of this gateway's answers through, then cut.
    pub fn cut_after_answers(&self, bytes: u64) {
        self.budget(Way::Answered, bytes);
    }

    /// Join the cable again: no cut, no stall, and no budget either way.
    pub fn mend(&self) {
        *self.budgets() = Budgets::default();
        self.budgeted.store(false, Ordering::SeqCst);
        self.cut.store(false, Ordering::SeqCst);
        self.stalled.store(false, Ordering::SeqCst);
    }

    /// Every QUIC connection accepted so far.
    #[must_use]
    pub fn connections(&self) -> u64 {
        self.connections.load(Ordering::SeqCst)
    }

    /// Every byte the phones have sent so far.
    #[must_use]
    pub fn sent(&self) -> u64 {
        self.sent.load(Ordering::SeqCst)
    }

    pub(crate) fn is_cut(&self) -> bool {
        self.cut.load(Ordering::SeqCst)
    }

    pub(crate) fn is_stalled(&self) -> bool {
        self.stalled.load(Ordering::SeqCst)
    }

    pub(crate) fn track(&self, conn: &Connection) {
        let mut list = self
            .connections_list
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        list.retain(|weak| weak.upgrade().is_some());
        list.push(conn.weak_handle());
    }

    /// Account for `count` bytes received from a phone; cuts the cable and
    /// returns `false` if the budget was exhausted.
    pub(crate) fn record_sent(&self, count: u64) -> bool {
        self.sent.fetch_add(count, Ordering::SeqCst);
        if self.is_cut() {
            return false;
        }
        if !self.budgeted.load(Ordering::SeqCst) {
            return true;
        }
        let mut budgets = self.budgets();
        let Some(left) = *budgets.of(Way::Sent) else {
            return true;
        };
        if left <= count {
            *budgets.of(Way::Sent) = Some(0);
            drop(budgets);
            self.cut();
            return false;
        }
        *budgets.of(Way::Sent) = Some(left - count);
        true
    }

    /// How many bytes may still be read from a phone right now (`None` = unbounded).
    pub(crate) fn sent_room(&self) -> Option<usize> {
        if !self.budgeted.load(Ordering::SeqCst) {
            return None;
        }
        let mut budgets = self.budgets();
        (*budgets.of(Way::Sent)).map(|left| usize::try_from(left).unwrap_or(usize::MAX))
    }

    /// Account for `count` bytes sent to a phone; cuts the cable and returns
    /// `false` if the answer budget was exhausted.
    pub(crate) fn consume_answered(&self, count: u64) -> Option<usize> {
        if self.is_cut() {
            return Some(0);
        }
        if !self.budgeted.load(Ordering::SeqCst) {
            return None;
        }
        let mut budgets = self.budgets();
        let left = (*budgets.of(Way::Answered))?;
        if left == 0 {
            drop(budgets);
            self.cut();
            return Some(0);
        }
        let allow = count.min(left);
        let after = left - allow;
        *budgets.of(Way::Answered) = Some(after);
        let cut_now = after == 0;
        drop(budgets);
        if cut_now {
            // Caller writes `allow` bytes then cable cuts.
            return Some(usize::try_from(allow).unwrap_or(usize::MAX));
        }
        Some(usize::try_from(allow).unwrap_or(usize::MAX))
    }

    pub(crate) fn maybe_cut_answered(&self) {
        if !self.budgeted.load(Ordering::SeqCst) {
            return;
        }
        let zero = {
            let mut budgets = self.budgets();
            *budgets.of(Way::Answered) == Some(0)
        };
        if zero {
            self.cut();
        }
    }

    fn budget(&self, way: Way, bytes: u64) {
        *self.budgets().of(way) = Some(bytes);
        self.budgeted.store(true, Ordering::SeqCst);
    }

    fn budgets(&self) -> std::sync::MutexGuard<'_, Budgets> {
        self.budgets.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Serve the Centraid RPC protocol on `gateway` until `shutdown` resolves.
///
/// # Errors
///
/// Currently always returns `Ok(())` on graceful shutdown.
pub async fn run(
    gateway: GatewayEndpoint,
    shared: Handle,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let endpoint = gateway.endpoint;
    let cable = gateway.cable;
    tokio::pin!(shutdown);
    let mut connections = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            () = &mut shutdown => {
                endpoint.close().await;
                break;
            }
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else {
                    break;
                };
                if cable.is_cut() {
                    incoming.refuse();
                    continue;
                }
                let shared = Arc::clone(&shared);
                let cable = Arc::clone(&cable);
                connections.spawn(async move {
                    let conn = match incoming.await {
                        Ok(conn) => conn,
                        Err(error) => {
                            tracing::debug!(%error, "incoming iroh handshake failed");
                            return;
                        }
                    };
                    if cable.is_cut() {
                        conn.close(VarInt::from_u32(1), b"cable cut");
                        return;
                    }
                    cable.connections.fetch_add(1, Ordering::SeqCst);
                    cable.track(&conn);
                    let mut streams = tokio::task::JoinSet::new();
                    loop {
                        tokio::select! {
                            Some(_) = streams.join_next(), if !streams.is_empty() => {}
                            accepted = conn.accept_bi() => {
                                let Ok((send, recv)) = accepted else { break };
                                let shared = Arc::clone(&shared);
                                let cable = Arc::clone(&cable);
                                streams.spawn(async move {
                                    crate::server::rpc::handle_stream(shared, cable, send, recv).await;
                                });
                            }
                        }
                    }
                    while streams.join_next().await.is_some() {}
                });
            }
        }
    }
    // A stopped gateway has finished every request it took: nothing of its own is still
    // writing or deleting in its data directory when this returns.
    while connections.join_next().await.is_some() {}
    Ok(())
}

/// Serve a custom stream handler on `gateway` until `shutdown` resolves: how a
/// test plays a gateway of another protocol or scripted refusal over real iroh
/// QUIC through the one file that accepts.
///
/// # Errors
///
/// Currently always returns `Ok(())` on graceful shutdown.
#[cfg(feature = "test-harness")]
pub async fn run_custom<F, Fut>(
    gateway: GatewayEndpoint,
    handler: Arc<F>,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()>
where
    F: Fn(SendStream, RecvStream) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let endpoint = gateway.endpoint;
    let cable = gateway.cable;
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            () = &mut shutdown => {
                endpoint.close().await;
                return Ok(());
            }
            incoming = endpoint.accept() => {
                let Some(incoming) = incoming else {
                    return Ok(());
                };
                if cable.is_cut() {
                    incoming.refuse();
                    continue;
                }
                let handler = Arc::clone(&handler);
                let cable = Arc::clone(&cable);
                tokio::spawn(async move {
                    let Ok(conn) = incoming.await else {
                        return;
                    };
                    cable.connections.fetch_add(1, Ordering::SeqCst);
                    cable.track(&conn);
                    while let Ok((send, recv)) = conn.accept_bi().await {
                        let handler = Arc::clone(&handler);
                        tokio::spawn(async move {
                            handler(send, recv).await;
                        });
                    }
                });
            }
        }
    }
}

/// The Bonjour advertisement of one gateway: `_centraid-gateway._tcp` on the
/// LAN, with `gw=<gateway id>` and `v=1` in its TXT record, so a phone at home
/// refreshes a destination's addresses by browsing. Stopped when dropped.
pub struct Advertisement {
    daemon: mdns_sd::ServiceDaemon,
}

impl core::fmt::Debug for Advertisement {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter.write_str("Advertisement")
    }
}

impl Advertisement {
    /// Advertise `port` under `host` (a bare host name; `.local.` is added).
    ///
    /// # Errors
    ///
    /// If the responder cannot start or the record is malformed.
    pub fn start(gateway_id: GatewayId, host: &str, port: u16) -> Result<Self, mdns_sd::Error> {
        Self::start_with_label(gateway_id, host, port, None)
    }

    /// [`Self::start`], also carrying an optional gateway `label` in TXT (`label=<name>`).
    ///
    /// # Errors
    ///
    /// If the responder cannot start or the record is malformed.
    pub fn start_with_label(
        gateway_id: GatewayId,
        host: &str,
        port: u16,
        label: Option<&str>,
    ) -> Result<Self, mdns_sd::Error> {
        let daemon = mdns_sd::ServiceDaemon::new()?;
        let id = gateway_id.hex();
        let protocol = crate::rules::limits::PROTOCOL.to_string();
        let mut properties = vec![("gw", id.as_str()), ("v", protocol.as_str())];
        if let Some(label) = valid_txt_label(label) {
            properties.push(("label", label));
        }
        let service = mdns_sd::ServiceInfo::new(
            SERVICE_TYPE,
            &format!("centraid-gateway-{}", &id[..8]),
            &format!("{host}.local."),
            "",
            port,
            properties.as_slice(),
        )?
        .enable_addr_auto();
        daemon.register(service)?;
        Ok(Self { daemon })
    }

    /// Advertise an encrypted short-code pairing payload on the LAN (`--relay off`
    /// fallback) under `_centraid-pair._udp.local.`.
    ///
    /// # Errors
    ///
    /// If the responder cannot start or the record is malformed.
    pub fn start_short_code(
        code: &ShortCode,
        sealed: &[u8],
        host: &str,
        port: u16,
    ) -> Result<Self, mdns_sd::Error> {
        let daemon = mdns_sd::ServiceDaemon::new()?;
        let pub_hex = hex::encode(code.rendezvous_public_key(crate::client::pkarr::current_hour()));
        let encoded = hex::encode(sealed);
        let mut owned: Vec<(String, String)> = vec![("pk".to_owned(), pub_hex.clone())];
        for (idx, chunk) in encoded.as_bytes().chunks(200).enumerate() {
            owned.push((
                format!("d{idx}"),
                String::from_utf8_lossy(chunk).into_owned(),
            ));
        }
        let props: Vec<(&str, &str)> = owned
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let service = mdns_sd::ServiceInfo::new(
            PAIR_SERVICE_TYPE,
            &format!("centraid-pair-{}", &pub_hex[..12]),
            &format!("{host}.local."),
            "",
            port,
            props.as_slice(),
        )?
        .enable_addr_auto();
        daemon.register(service)?;
        Ok(Self { daemon })
    }
}

fn valid_txt_label(label: Option<&str>) -> Option<&str> {
    label.filter(|label| !label.is_empty() && label.len() <= 128)
}

impl Drop for Advertisement {
    fn drop(&mut self) {
        let _ = self.daemon.shutdown();
    }
}

/// In-memory HTTP/1.1 Pkarr relay for offline integration tests. Lives in `serve.rs` because
/// `serve.rs` is the sole listener file permitted by `no-listening-socket`.
#[cfg(feature = "test-harness")]
pub struct LocalPkarrRelay {
    pub url: String,
    calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    _runtime: tokio::runtime::Runtime,
}

#[cfg(feature = "test-harness")]
#[derive(Clone, Copy)]
enum Answers {
    Records,
    Refusal,
    Nothing,
}

#[cfg(feature = "test-harness")]
impl LocalPkarrRelay {
    /// Start an ephemeral loopback Pkarr HTTP relay (`GET /{id}`, `PUT /{id}`).
    ///
    /// # Panics
    /// If the test runtime or loopback listener cannot be created.
    #[must_use]
    pub fn spawn() -> Self {
        Self::start(Answers::Records)
    }

    /// A relay that answers every call with an error.
    ///
    /// # Panics
    /// As [`Self::spawn`].
    #[must_use]
    pub fn refusing() -> Self {
        Self::start(Answers::Refusal)
    }

    /// A relay that takes every call and never answers it.
    ///
    /// # Panics
    /// As [`Self::spawn`].
    #[must_use]
    pub fn silent() -> Self {
        Self::start(Answers::Nothing)
    }

    /// How many calls have reached this relay.
    #[must_use]
    pub fn calls(&self) -> usize {
        self.calls.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn start(answers: Answers) -> Self {
        use axum::Router;
        use axum::body::Bytes;
        use axum::extract::{Path as AxumPath, State};
        use axum::http::StatusCode;
        use axum::routing::get;
        use std::collections::HashMap;
        use std::sync::{Arc, Mutex};

        type Store = Arc<Mutex<HashMap<String, Bytes>>>;

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("a runtime");
        let store: Store = Arc::default();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&calls);
        let url = runtime.block_on(async {
            let app = Router::new()
                .route(
                    "/{id}",
                    get(
                        |AxumPath(id): AxumPath<String>, State(store): State<Store>| async move {
                            match store.lock().expect("store").get(&id).cloned() {
                                Some(bytes) => (StatusCode::OK, bytes),
                                None => (StatusCode::NOT_FOUND, Bytes::new()),
                            }
                        },
                    )
                    .put(
                        |AxumPath(id): AxumPath<String>,
                         State(store): State<Store>,
                         body: Bytes| async move {
                            store.lock().expect("store").insert(id, body);
                            StatusCode::OK
                        },
                    ),
                )
                .with_state(store)
                .layer(axum::middleware::from_fn(
                    move |request: axum::extract::Request, next: axum::middleware::Next| {
                        counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        async move {
                            match answers {
                                Answers::Records => Ok(next.run(request).await),
                                Answers::Refusal => Err(StatusCode::SERVICE_UNAVAILABLE),
                                Answers::Nothing => std::future::pending().await,
                            }
                        }
                    },
                ));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("binds pkarr relay");
            let addr = listener.local_addr().expect("local addr");
            tokio::spawn(async move {
                let _ = axum::serve(listener, app).await;
            });
            format!("http://{addr}")
        });
        Self {
            url,
            calls,
            _runtime: runtime,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn txt_label_preserves_equals_signs() {
        assert_eq!(valid_txt_label(Some("a=b")), Some("a=b"));
        assert_eq!(valid_txt_label(Some("")), None);
        assert_eq!(valid_txt_label(None), None);
    }

    #[test]
    fn relay_config_parses_default_off_and_urls() {
        assert_eq!(RelayConfig::parse("default"), Ok(RelayConfig::Default));
        assert_eq!(RelayConfig::parse("off"), Ok(RelayConfig::Off));
        assert_eq!(RelayConfig::parse("NONE"), Ok(RelayConfig::Off));
        assert_eq!(
            RelayConfig::parse("https://relay.example.com/"),
            Ok(RelayConfig::Custom("https://relay.example.com/".to_owned()))
        );
        assert!(RelayConfig::parse("ftp://bad").is_err());
    }
}
