//! A REAL GATEWAY ON AN EPHEMERAL PORT, FOR TESTS IN ANY CRATE (#1080).
//!
//! [`spawn`] opens a data directory exactly as `serve` does — minting the
//! Ed25519 identity (`endpoint.key`), opening `state.db` and the object
//! directory — binds an iroh QUIC endpoint on `127.0.0.1:0` with
//! `RelayConfig::Off` through [`crate::server::serve::GatewayEndpoint::bind`],
//! and serves on the caller's tokio runtime.
//!
//! [`spawn_relayed`] binds a gateway with `clear_ip = true` pointed at a local
//! `iroh-relay` server so tests can prove real relayed QUIC connections and
//! `ConnectionPath::Relayed`.

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use iroh::EndpointAddr;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::client::{Client, Destination};
use crate::rules::engine::ScrubCounts;
use crate::rules::ids::{GatewayId, Name, Secret, Token, VaultId};
use crate::rules::payload::PairPayload;
use crate::rules::short_code::ShortCode;
use crate::rules::state::{Fault, StoreFault};
use crate::rules::wire::ALPN;
pub use crate::server::serve::LocalPkarrRelay;
use crate::server::serve::{Cable, GatewayEndpoint, RelayConfig, run};
use crate::server::sweeps::scrub_once;
use crate::server::{Announcer, Handle, OpenError, Shared, system_now_ms};

/// One object as a bundle of one frame: the only way in, so a test that
/// stores one thing says so here. `digest` is what the frame declares, which a
/// test may make a lie.
///
/// # Errors
///
/// As [`Client::bundle_parts`].
pub async fn put(
    client: &Client,
    vault: &VaultId,
    name: &Name,
    digest: &crate::rules::ids::Digest,
    bytes: impl Into<bytes::Bytes>,
) -> Result<crate::rules::wire::FrameResult, crate::client::ClientError> {
    let part = crate::client::Part {
        name: *name,
        digest: *digest,
        source: crate::client::Source::Bytes(bytes.into()),
    };
    let mut answer = client.bundle_parts(vault, vec![part]).await?;
    match (answer.results.pop(), answer.results.is_empty()) {
        (Some(result), true) => Ok(result),
        _ => Err(crate::client::ClientError::Protocol(
            "a one-frame bundle was not answered with one result".to_owned(),
        )),
    }
}

/// A gateway serving over iroh QUIC, and the handles a test needs.
#[derive(Debug)]
pub struct Spawned {
    /// Its primary bound address (if IP transports are enabled).
    pub addr: SocketAddr,
    /// All bound local UDP addresses.
    pub addrs: Vec<SocketAddr>,
    /// Active home relay URL, if any.
    pub relay_url: Option<String>,
    /// Its 32-byte Ed25519 EndpointId.
    pub endpoint_id: GatewayId,
    /// Alias for `endpoint_id`: what claims are signed to.
    pub gateway_id: GatewayId,
    custom_relay: bool,
    endpoint_addr: EndpointAddr,
    shared: Handle,
    clock: Arc<AtomicI64>,
    cable: Arc<Cable>,
    stop: Option<oneshot::Sender<()>>,
    task: Option<JoinHandle<std::io::Result<()>>>,
}

/// Start an offline direct-only gateway on `127.0.0.1:0` over `data_dir`.
///
/// # Errors
///
/// [`OpenError`] if the directory will not open or the endpoint will not bind.
pub async fn spawn(data_dir: &Path) -> Result<Spawned, OpenError> {
    spawn_with(data_dir, None).await
}

/// [`spawn`], telling `announcer` about each [`crate::server::Event`].
///
/// # Errors
///
/// As [`spawn`].
pub async fn spawn_with(
    data_dir: &Path,
    announcer: Option<Announcer>,
) -> Result<Spawned, OpenError> {
    let bind: SocketAddr = "127.0.0.1:0".parse().expect("valid loopback addr");
    serve_with(
        data_dir,
        announcer,
        Some(bind),
        RelayConfig::Off,
        false,
        false,
        None,
    )
    .await
}

/// A gateway a person can pair a phone with: bound on `bind`, its clock running from `start_ms`
/// (the real one, or a gateway whose clock is wrong), telling `announcer` of each event. The
/// other spawns freeze their clock until a test moves it.
///
/// # Errors
///
/// As [`spawn`].
pub async fn spawn_running(
    data_dir: &Path,
    announcer: Option<Announcer>,
    bind: SocketAddr,
    start_ms: i64,
) -> Result<Spawned, OpenError> {
    serve_with(
        data_dir,
        announcer,
        Some(bind),
        RelayConfig::Off,
        false,
        false,
        Some(start_ms),
    )
    .await
}

/// [`spawn`] on `address`, where a gateway that stopped was listening.
///
/// # Errors
///
/// As [`spawn`].
pub async fn spawn_on(data_dir: &Path, address: SocketAddr) -> Result<Spawned, OpenError> {
    serve_with(
        data_dir,
        None,
        Some(address),
        RelayConfig::Off,
        true,
        false,
        None,
    )
    .await
}

/// Spawn a gateway that connects ONLY via `relay_url` (IP transports cleared),
/// waiting until the gateway is online on the relay.
///
/// # Errors
///
/// As [`spawn`].
pub async fn spawn_relayed(data_dir: &Path, relay_url: String) -> Result<Spawned, OpenError> {
    serve_with(
        data_dir,
        None,
        None,
        RelayConfig::Custom(relay_url),
        false,
        true,
        None,
    )
    .await
}

async fn serve_with(
    data_dir: &Path,
    announcer: Option<Announcer>,
    bind_addr: Option<SocketAddr>,
    relay: RelayConfig,
    again: bool,
    clear_ip: bool,
    running_from: Option<i64>,
) -> Result<Spawned, OpenError> {
    let time = Arc::new(AtomicI64::new(running_from.unwrap_or_else(system_now_ms)));
    let reading = Arc::clone(&time);
    let began = system_now_ms();
    let clock = Arc::new(move || {
        let elapsed = if running_from.is_some() {
            system_now_ms() - began
        } else {
            0
        };
        reading.load(Ordering::SeqCst) + elapsed
    });
    let opened = Shared::open(data_dir, clock)?;
    let shared = Arc::new(match announcer {
        Some(announcer) => opened.with_announcer(announcer),
        None => opened,
    });
    shared
        .store()
        .clear_staged()
        .map_err(|error| OpenError::Io(data_dir.display().to_string(), error))?;

    let cable = Arc::new(Cable::default());
    let custom_relay = matches!(relay, RelayConfig::Custom(_));
    let mut tries = 0;
    let endpoint = loop {
        match GatewayEndpoint::bind_with_options(
            shared.identity().secret_key().clone(),
            bind_addr,
            relay.clone(),
            Arc::clone(&cable),
            vec![ALPN.to_vec()],
            clear_ip,
        )
        .await
        {
            Ok(ep) => break ep,
            Err(_) if again && tries < 50 => {
                tries += 1;
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            Err(error) => return Err(error),
        }
    };
    if !matches!(relay, RelayConfig::Off) {
        endpoint.online().await;
    }

    let addrs = endpoint.local_addrs();
    let addr = addrs
        .first()
        .copied()
        .unwrap_or_else(|| "127.0.0.1:0".parse().expect("valid fallback addr"));
    let relay_url = endpoint.relay_url().or_else(|| match &relay {
        RelayConfig::Custom(url) => Some(url.clone()),
        _ => None,
    });
    let endpoint_addr = endpoint.endpoint_addr();
    let endpoint_id = endpoint.endpoint_id();

    crate::server::sweeps::Finished::load_or_start(data_dir, shared.now())
        .map_err(|error| OpenError::Io(data_dir.display().to_string(), error))?;

    let (stop, stopped) = oneshot::channel::<()>();
    let task = tokio::spawn(run(endpoint, Arc::clone(&shared), async {
        let _ = stopped.await;
    }));
    Ok(Spawned {
        addr,
        addrs,
        relay_url,
        endpoint_id,
        gateway_id: endpoint_id,
        custom_relay,
        endpoint_addr,
        shared,
        clock: time,
        cable,
        stop: Some(stop),
        task: Some(task),
    })
}

impl Spawned {
    /// Full iroh [`EndpointAddr`] of this gateway.
    #[must_use]
    pub fn endpoint_addr(&self) -> EndpointAddr {
        self.endpoint_addr.clone()
    }

    /// A [`Destination`] pointing at this gateway; an address it listens on as every interface is
    /// dialled as the loopback, which is what a client in this process can reach.
    #[must_use]
    pub fn destination(&self) -> Destination {
        Destination {
            gateway_id: self.endpoint_id,
            relay_url: self.relay_url.clone(),
            addrs: self
                .addrs
                .iter()
                .map(|addr| {
                    let mut dialled = *addr;
                    if addr.ip().is_unspecified() {
                        dialled.set_ip(if addr.is_ipv4() {
                            std::net::Ipv4Addr::LOCALHOST.into()
                        } else {
                            std::net::Ipv6Addr::LOCALHOST.into()
                        });
                    }
                    dialled.to_string()
                })
                .collect(),
            custom_relay: self.custom_relay,
        }
    }

    /// The operator's `pair` verb: one fresh pairing secret.
    ///
    /// # Panics
    ///
    /// If the gateway's state cannot be written.
    #[must_use]
    pub fn mint_pairing_secret(&self) -> Secret {
        self.shared
            .mint_secret()
            .unwrap_or_else(|fault| panic!("the harness could not mint a secret: {fault}"))
    }

    /// A fresh secret as the v3 QR payload `pair` would print for this gateway.
    ///
    /// # Panics
    ///
    /// As [`Self::mint_pairing_secret`].
    #[must_use]
    pub fn pair_payload(&self) -> PairPayload {
        self.shared
            .payload(
                self.addrs.iter().map(ToString::to_string).collect(),
                self.relay_url.clone(),
            )
            .unwrap_or_else(|fault| panic!("the harness could not mint a payload: {fault}"))
    }

    /// Alias for [`Self::pair_payload`].
    #[must_use]
    pub fn payload(&self) -> PairPayload {
        self.pair_payload()
    }

    /// Mint a fresh pairing payload and seal it under a freshly drawn
    /// [`ShortCode`].
    ///
    /// # Panics
    ///
    /// If the gateway's state or OS RNG fails.
    #[must_use]
    pub fn short_code_payload(&self) -> (ShortCode, Vec<u8>) {
        let payload = self.pair_payload();
        let code = self
            .shared
            .mint_short_code()
            .unwrap_or_else(|fault| panic!("the harness could not mint a short code: {fault}"));
        let sealed = code.seal_pair_payload(&payload, crate::client::pkarr::current_hour());
        (code, sealed)
    }

    /// A client on first contact (no token yet).
    #[must_use]
    pub fn first_contact(&self) -> Client {
        Client::first_contact(&self.destination())
    }

    /// A client for a paired phone holding `token`.
    #[must_use]
    pub fn client(&self, token: Token) -> Client {
        Client::new(&self.destination(), token)
    }

    /// Move the gateway's clock `ms` forward.
    pub fn advance_clock(&self, ms: i64) {
        self.clock.fetch_add(ms, Ordering::SeqCst);
    }

    /// Set the gateway's clock to `ms` since the Unix epoch.
    pub fn set_clock(&self, ms: i64) {
        self.clock.store(ms, Ordering::SeqCst);
    }

    /// The cable every connection to this gateway runs through.
    #[must_use]
    pub fn cable(&self) -> &Cable {
        &self.cable
    }

    /// Cut the gateway's cable immediately.
    pub fn cut_cable(&self) {
        self.cable.cut();
    }

    /// The data directory.
    #[must_use]
    pub fn data_dir(&self) -> &Path {
        self.shared.data_dir()
    }

    /// The running gateway.
    #[must_use]
    pub const fn shared(&self) -> &Handle {
        &self.shared
    }

    /// Run the purge sweep now.
    ///
    /// # Errors
    ///
    /// A store fault.
    pub async fn purge_now(&self) -> Result<u64, Fault> {
        let shared = Arc::clone(&self.shared);
        tokio::task::spawn_blocking(move || crate::server::operator::sweep(&shared))
            .await
            .map_err(|error| StoreFault::new(error.to_string()))?
    }

    /// Run the scrub sweep now.
    ///
    /// # Errors
    ///
    /// A store fault.
    pub async fn scrub_now(&self) -> Result<ScrubCounts, Fault> {
        let shared = Arc::clone(&self.shared);
        tokio::task::spawn_blocking(move || scrub_once(&shared))
            .await
            .map_err(|error| StoreFault::new(error.to_string()))?
    }

    /// Flip the first bit of a stored object's slice inside its `.pack` file.
    ///
    /// # Errors
    ///
    /// If the object is not in the index or its packfile slice cannot be rewritten.
    pub fn corrupt(&self, vault: &VaultId, name: &Name) -> std::io::Result<()> {
        let found = self
            .shared
            .rules(|gateway| Ok(gateway.state.object_with_location(vault, name)?))
            .map_err(|fault| std::io::Error::other(fault.to_string()))?;
        let Some((record, loc)) = found else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no such object in index",
            ));
        };
        self.shared.store().flip_bit(vault, loc, record.size)
    }

    /// Return `(pack_path, pack_offset, size)` for a stored object in the index.
    ///
    /// # Errors
    ///
    /// If the object is not in the index.
    pub fn object_slice(
        &self,
        vault: &VaultId,
        name: &Name,
    ) -> std::io::Result<(std::path::PathBuf, u64, u64)> {
        let found = self
            .shared
            .rules(|gateway| Ok(gateway.state.object_with_location(vault, name)?))
            .map_err(|fault| std::io::Error::other(fault.to_string()))?;
        let Some((record, loc)) = found else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no such object in index",
            ));
        };
        Ok((
            self.shared.store().pack_path(vault, &loc.pack_id),
            loc.pack_offset,
            record.size,
        ))
    }

    /// Make the gateway's disk read as full or having room again.
    pub fn fill_disk(&self, full: bool) {
        self.shared.store().knobs().pretend_full(full);
    }

    /// `(calls, names)` this gateway has been asked by `exists` since it started.
    #[must_use]
    pub fn exists_asked(&self) -> (u64, u64) {
        self.shared.store().knobs().exists_asked()
    }

    /// Commit order counter for multi-gateway tests.
    #[must_use]
    pub fn commit_order(&self) -> Vec<u64> {
        self.shared.store().knobs().commit_order()
    }

    /// Make every upload be refused `TOO_LARGE`, or accepted again.
    pub fn refuse_as_too_large(&self, refusing: bool) {
        self.shared.store().knobs().pretend_too_large(refusing);
    }

    /// Make `exists` answer that everything is held, or answer honestly.
    pub fn lie_about_exists(&self, lying: bool) {
        self.shared
            .store()
            .knobs()
            .pretend_to_hold_everything(lying);
    }

    /// Lose one stored object's backing bytes on disk while leaving its
    /// `ObjectRecord` in the index untouched.
    ///
    /// # Errors
    ///
    /// If the object is not in the index or its packfile cannot be removed.
    pub fn lose(&self, vault: &VaultId, name: &Name) -> std::io::Result<()> {
        use crate::rules::state::State as _;
        use crate::server::store::{PackId, PackLocation};

        let store = self.shared.store();
        let outcome = self.shared.rules(|gateway| {
            let Some((_, loc)) = gateway.state.object_with_location(vault, name)? else {
                return Ok(None);
            };
            let (rows_in_pack, _) = gateway.state.pack_stats(vault, &loc.pack_id)?;
            if rows_in_pack <= 1 {
                return Ok(Some(Some(loc.pack_id)));
            }
            let missing_loc = PackLocation {
                pack_id: PackId::random(),
                pack_offset: 0,
            };
            gateway.state.atomically(|state| {
                state.remap_object_pack(vault, name, loc, missing_loc)?;
                Ok(())
            })?;
            Ok(Some(None))
        });
        match outcome {
            Ok(Some(Some(sole_pack_id))) => {
                std::fs::remove_file(store.pack_path(vault, &sole_pack_id))
            }
            Ok(Some(None)) => Ok(()),
            Ok(None) => Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "no such object in index",
            )),
            Err(fault) => Err(std::io::Error::other(fault.to_string())),
        }
    }

    /// Stop serving and wait for the server to finish.
    pub async fn shutdown(mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for Spawned {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

/// A completed pairing or claim together with the client-generated bearer token
/// (the raw token never crosses the wire in `Paired`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PairedWithToken {
    pub token: Token,
    pub epoch: u64,
    pub gateway_id: GatewayId,
}

/// Pair by secret the way a phone does: generate a 32-byte random token on the
/// client, sign its `TokenHash`, and store the token on `client` once admitted.
///
/// # Errors
///
/// Whatever the gateway refuses with.
pub async fn pair_secret(
    client: &Client,
    identity: &ed25519_dalek::SigningKey,
    label: impl AsRef<str>,
    secret: Secret,
) -> Result<PairedWithToken, crate::client::ClientError> {
    use crate::rules::wire::{PairKind, PairRequest, SecretBody};
    let info = client.info().await?;
    let nonce = client.nonce().await?.nonce;
    let token = crate::client::generate_token()?;
    let token_hash = token.hash();
    let paired = client
        .pair_with_token(
            &PairRequest {
                vault_id: VaultId::from_bytes(identity.verifying_key().to_bytes()),
                label: label.as_ref().to_owned(),
                kind: PairKind::Secret,
                nonce,
                token_hash,
                secret: Some(SecretBody {
                    secret,
                    signature: crate::rules::signing::sign_pair(
                        identity,
                        &info.gateway_id,
                        &secret,
                        &nonce,
                        &token_hash,
                    ),
                }),
                claim: None,
                read: None,
            },
            token,
        )
        .await?;
    Ok(PairedWithToken {
        token,
        epoch: paired.epoch,
        gateway_id: paired.gateway_id,
    })
}

/// Claim `epoch` of the vault the way a restoring phone does, seeing `head`:
/// generate a 32-byte random token on the client, sign its `TokenHash`, and
/// store the token on `client` once admitted.
///
/// # Errors
///
/// Whatever the gateway refuses with.
pub async fn pair_claim(
    client: &Client,
    identity: &ed25519_dalek::SigningKey,
    label: impl AsRef<str>,
    epoch: u64,
    head_seen: Option<Name>,
) -> Result<PairedWithToken, crate::client::ClientError> {
    use crate::rules::wire::{ClaimBody, PairKind, PairRequest};
    let info = client.info().await?;
    let nonce = client.nonce().await?.nonce;
    let token = crate::client::generate_token()?;
    let token_hash = token.hash();
    let paired = client
        .pair_with_token(
            &PairRequest {
                vault_id: VaultId::from_bytes(identity.verifying_key().to_bytes()),
                label: label.as_ref().to_owned(),
                kind: PairKind::Claim,
                nonce,
                token_hash,
                secret: None,
                claim: Some(ClaimBody {
                    epoch,
                    head_seen,
                    signature: crate::rules::signing::sign_claim(
                        identity,
                        &info.gateway_id,
                        epoch,
                        head_seen.as_ref(),
                        &nonce,
                        &token_hash,
                    ),
                }),
                read: None,
            },
            token,
        )
        .await?;
    Ok(PairedWithToken {
        token,
        epoch: paired.epoch,
        gateway_id: paired.gateway_id,
    })
}

/// Grant a read-only restore token (epoch 0) with a client-generated random
/// token.
///
/// # Errors
///
/// Whatever the gateway refuses with.
pub async fn pair_read(
    client: &Client,
    identity: &ed25519_dalek::SigningKey,
    label: impl AsRef<str>,
) -> Result<PairedWithToken, crate::client::ClientError> {
    use crate::rules::wire::{PairKind, PairRequest, ReadBody};
    let info = client.info().await?;
    let nonce = client.nonce().await?.nonce;
    let token = crate::client::generate_token()?;
    let token_hash = token.hash();
    let paired = client
        .pair_with_token(
            &PairRequest {
                vault_id: VaultId::from_bytes(identity.verifying_key().to_bytes()),
                label: label.as_ref().to_owned(),
                kind: PairKind::Read,
                nonce,
                token_hash,
                secret: None,
                claim: None,
                read: Some(ReadBody {
                    signature: crate::rules::signing::sign_read(
                        identity,
                        &info.gateway_id,
                        &nonce,
                        &token_hash,
                    ),
                }),
            },
            token,
        )
        .await?;
    Ok(PairedWithToken {
        token,
        epoch: paired.epoch,
        gateway_id: paired.gateway_id,
    })
}
