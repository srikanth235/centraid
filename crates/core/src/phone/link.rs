//! THE LINK TO A GATEWAY (#1243): the phone's authenticated QUIC
//! client, and the backup plane's [`Store`] over it.
//!
//! `centraid_vault::backup` is written against one synchronous trait so the
//! snapshot, the mover, retention and restore run unchanged against the real
//! gateway and against `MemoryStore`. [`GatewayStore`] is that trait over
//! `centraid_gateway::client::Client`, driven on the core's own runtime
//! (`Handle::runtime_handle`): every call is one `block_on` from the thread
//! the shell called the core on, which is never a runtime worker.
//!
//! # WHAT A REFUSAL BECOMES
//!
//! The plane acts on five answers by shape, not by code: `MOVED` is
//! [`StoreError::Moved`] (this phone is no longer the vault's writer) **only
//! with a claim that verifies under the vault key and is above the epoch this
//! phone holds** (#1191, E4) — otherwise it is a refusal like any other,
//! `HEAD_CONFLICT` is [`StoreError::HeadConflict`], `NOT_FOUND` is
//! [`StoreError::Missing`], `NO_HEAD` is a `head()` of `None`, and the
//! gateway's own fault (`INTERNAL`) is a refusal: it answered, so it is never
//! said to be silent, and the next pass tries again. `NAME_TAKEN` carries the digest the gateway holds and the name's
//! state, and is an acknowledgement only when that digest is the one sent
//! (decision 30). Every other code is a [`Refusal`] by its spelling.
//!
//! # EVERY HEAD, DELETE AND UNDO IS SIGNED
//!
//! By the vault's identity key, at the next generation after everything this
//! store sent or saw standing (E1, E3). One `OUT_OF_ORDER` takes the standing
//! generation as the floor and signs once more; one `CLOCK_AHEAD` signs the
//! head again at the gateway's clock. The token lives in the shell's device
//! secret store and reaches the core in memory (E12).
//!
//! Two failures are not an absent gateway, and are kept apart from one (#1080,
//! the audit's finding 5): a certificate that is not the pinned one, or a
//! gateway that answers as another, is [`StoreError::Untrusted`] — the machine
//! that answered is not the gateway the member paired, and nothing is sent to
//! it; bytes that do not hash to the digest they came with are
//! [`StoreError::Damaged`] — the copy on the gateway did not open. A phone
//! away from home waits; these two are the member's to hear about.
//!
//! # A BUNDLE IS FRAMES FROM MEMORY
//!
//! `bundle` sends sealed objects (one per chunk, at most 4 MiB each) as the
//! protocol's one upload, `POST bundle`; each frame is committed and answered
//! on its own, so a connection that drops leaves every finished frame stored
//! and a resend costs at most the frame that was cut. The driver builds a
//! bundle from objects it rebuilt from their source (`centraid_vault::backup::engine`)
//! and nothing here keeps one.
//!
//! # A DELETE NAMES ITS HEAD
//!
//! `delete` signs the root name of the head the keep set was computed at
//! (spec §4), so a gateway rolled back to another head refuses it.
//!
//! # A TYPED REACH
//!
//! [`reach_of`] reads a store refusal as the plane's [`Reach`], with `too_old`
//! its own word: the member updates the gateway.

use std::collections::BTreeMap;
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use centraid_gateway::client::{Client, ClientError, Destination, Part, SelectedPath, Source};
use centraid_gateway::rules::code::Refusal as WireRefusal;
use centraid_gateway::rules::ids::{GatewayId, Name as WireName, Token, VaultId};
use centraid_gateway::rules::signing::{
    HeadFields, sign_check, sign_delete, sign_head, sign_undo, verify_claim,
};
use centraid_gateway::rules::wire::FrameResult;
use centraid_gateway::rules::wire::{
    CheckRequest, ClaimView, DeleteRequest, Info, SetHead, UndoRequest,
};
use centraid_media::sealed::Name;
use centraid_vault::backup::state::{DeviceState, Gateway, Reach};
use centraid_vault::backup::store::{
    Deleted, FrameAnswer, Head, HeldEntry, NameCheck, ObjectEntry, Outgoing, Refusal,
    SnapshotEntry, Store, StoreError, check_of_state, error_of_wire_refusal, head_of_view,
    held_of_view, object_of_view, plane_digest, plane_name, snapshot_of_view, wire_digest,
    wire_name as store_wire_name,
};

use crate::error::{CoreError, Result};

/// The plane's name as the protocol's: both are the same 32 bytes.
pub(crate) const fn wire_name(name: &Name) -> WireName {
    store_wire_name(name)
}

fn signed(ms: u64) -> i64 {
    i64::try_from(ms).unwrap_or(i64::MAX)
}

/// A gateway id in its one spelling, 64 lower-case hex (32-byte Ed25519 EndpointId).
///
/// # Errors
/// [`CoreError::Invariant`] for a row whose id will not read.
pub(crate) fn gateway_of(gateway_id: &str) -> Result<GatewayId> {
    let bytes: [u8; 32] = hex::decode(gateway_id)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| CoreError::Invariant {
            context: format!("gateway id {gateway_id} is not 64 hex characters"),
        })?;
    Ok(GatewayId::from_bytes(bytes))
}

/// The client's failures that need no key to judge. `MOVED` is judged by
/// [`GatewayStore::store_error`], which holds the key; here it is a refusal
/// by its code, never a takeover.
fn plain_error(error: ClientError) -> StoreError {
    match error {
        ClientError::Refused(refusal) => error_of_wire_refusal(&refusal),
        ClientError::GatewayFault => StoreError::Refused(Refusal::Other(
            centraid_gateway::rules::code::Code::Internal
                .as_str()
                .to_owned(),
        )),
        ClientError::Unreachable(detail) => StoreError::Unreachable(detail),
        ClientError::Untrusted => {
            StoreError::Untrusted("the machine that answered is not the pinned gateway".to_owned())
        }
        // AN ANSWER THE VAULT KEY DID NOT SIGN is a gateway that lies: the
        // pass to it stops as refused, and nothing it said is believed (E4).
        ClientError::Unverified(what) => {
            StoreError::Refused(Refusal::Other(format!("UNVERIFIED {what}")))
        }
        ClientError::GatewayTooOld { found, required } => StoreError::GatewayOld {
            found: u64::from(found),
            required: u64::from(required),
        },
        ClientError::Damaged(detail) => StoreError::Damaged(detail),
        ClientError::Protocol(detail) => {
            StoreError::Unreachable(format!("the gateway's answer broke the protocol: {detail}"))
        }
        ClientError::NoToken => StoreError::Refused(Refusal::Unauthorized),
        ClientError::Io(error) => StoreError::Io(error),
    }
}

/// One paired gateway's object and head routes, for one vault, under the
/// token the shell keeps for it, **signing every head, delete and undo with
/// the vault's identity key** (E1) and believing a `MOVED` only with a claim
/// that verifies and is above the epoch held (E4).
pub struct GatewayStore {
    client: Client,
    vault: VaultId,
    gateway_id: String,
    gateway: GatewayId,
    identity: ed25519_dalek::SigningKey,
    /// The writer epoch this phone's token there was minted at.
    epoch: u64,
    /// The last generation sent or seen standing (E3).
    generation: AtomicU64,
    runtime: tokio::runtime::Handle,
    cancellation: Option<crate::handle::Cancellation>,
}

impl GatewayStore {
    /// The store for a paired gateway row, authenticating its 32-byte Ed25519
    /// EndpointId over iroh and writing under `token`.
    ///
    /// # Errors
    /// [`CoreError::Invariant`] for a row whose id will not read.
    pub fn for_gateway(
        row: &Gateway,
        token: Token,
        identity: &ed25519_dalek::SigningKey,
        runtime: &tokio::runtime::Handle,
    ) -> Result<Self> {
        let gateway = gateway_of(&row.gateway_id)?;
        Self::over(
            Client::new(
                &Destination {
                    gateway_id: gateway,
                    relay_url: row.relay_url.clone(),
                    addrs: row.addrs.clone(),
                    custom_relay: row.relay_custom,
                },
                token,
            ),
            identity,
            row.gateway_id.clone(),
            row.epoch,
            row.generation,
            runtime,
        )
    }

    /// The store over a client already made: a restore's, which reads under a
    /// read grant before it claims, or a claim's, which writes at `epoch`.
    ///
    /// # Errors
    /// [`CoreError::Invariant`] for an id that will not read.
    pub fn over(
        client: Client,
        identity: &ed25519_dalek::SigningKey,
        gateway_id: String,
        epoch: u64,
        generation: u64,
        runtime: &tokio::runtime::Handle,
    ) -> Result<Self> {
        Ok(Self {
            client,
            vault: VaultId::from_bytes(identity.verifying_key().to_bytes()),
            gateway: gateway_of(&gateway_id)?,
            gateway_id,
            identity: identity.clone(),
            epoch,
            generation: AtomicU64::new(generation),
            runtime: runtime.clone(),
            cancellation: None,
        })
    }

    pub(crate) fn set_cancellation(&mut self, cancellation: Option<crate::handle::Cancellation>) {
        // A STOP IS OBSERVED WHILE A CALL WAITS, not only between calls: the client looks at it
        // every quarter second of a stalled transfer.
        self.client.set_stop(
            cancellation.clone().map(|held| {
                Arc::new(move || held.check().is_err()) as centraid_gateway::client::Stop
            }),
        );
        self.cancellation = cancellation;
    }

    pub(crate) fn checkpoint(&self) -> Result<()> {
        self.cancellation
            .as_ref()
            .map_or(Ok(()), crate::handle::Cancellation::check)
    }

    fn check_transfer(&self) -> std::result::Result<(), StoreError> {
        self.checkpoint().map_err(|error| {
            StoreError::Io(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                error.to_string(),
            ))
        })
    }

    /// The client underneath, for the routes the plane's trait does not name:
    /// a handoff's presigned `PUT`.
    #[must_use]
    pub const fn client(&self) -> &Client {
        &self.client
    }

    /// The vault this store writes.
    #[must_use]
    pub const fn vault(&self) -> &VaultId {
        &self.vault
    }

    /// A claim made this phone the writer here: write at `epoch` under the
    /// token it minted, from generation zero (E3).
    pub(crate) fn claimed(&mut self, token: Token, epoch: u64) {
        self.client.set_token(token);
        self.epoch = epoch;
        self.generation.store(0, Ordering::SeqCst);
    }

    /// The epoch this store writes at.
    #[must_use]
    pub const fn epoch(&self) -> u64 {
        self.epoch
    }

    /// **A `MOVED` IS BELIEVED ONLY WITH PROOF** (E4): its claim must verify
    /// under this vault's key for this gateway, and be above the epoch this
    /// phone holds. Anything less is the gateway refusing for another reason
    /// (`refused_other`), and nothing is recorded as a takeover.
    fn store_error(&self, error: ClientError) -> StoreError {
        match error {
            ClientError::Refused(WireRefusal::Moved { claim, .. }) => {
                if self.believes(&claim) {
                    StoreError::Moved { epoch: claim.epoch }
                } else {
                    StoreError::Refused(Refusal::Other("MOVED".to_owned()))
                }
            }
            other => plain_error(other),
        }
    }

    fn believes(&self, claim: &ClaimView) -> bool {
        claim.epoch > self.epoch
            && verify_claim(
                &self.gateway,
                &self.vault,
                claim.epoch,
                claim.head_seen.as_ref(),
                &claim.nonce,
                &claim.token_hash,
                &claim.signature,
            )
    }

    #[must_use]
    pub fn selected_path(&self) -> SelectedPath {
        self.client.selected_path()
    }

    /// `NOT_FOUND` naming nothing, from a call about `name`, is `name` missing.
    fn missing_or(&self, name: &Name, error: ClientError) -> StoreError {
        match error {
            ClientError::Refused(WireRefusal::NotFound { name: None }) => {
                StoreError::Missing(*name)
            }
            other => self.store_error(other),
        }
    }

    /// The next generation to sign at, after everything sent or seen.
    fn next_generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst).saturating_add(1)
    }

    /// A signed record went through at `generation`, or the gateway said one
    /// stands there: never sign at or below it again.
    fn saw_generation(&self, generation: u64) {
        self.generation.fetch_max(generation, Ordering::SeqCst);
    }

    /// `OUT_OF_ORDER` told what stands: take it as the floor, so the one
    /// retry signs above it (E3).
    fn absorb_out_of_order(&self, error: &ClientError) -> bool {
        if let ClientError::Refused(WireRefusal::OutOfOrder {
            epoch, generation, ..
        }) = error
            && *epoch == self.epoch
        {
            self.saw_generation(*generation);
            return true;
        }
        false
    }

    /// `GET /v1/info`: whether the gateway answers at all, and its clock.
    ///
    /// # Errors
    /// [`StoreError::Unreachable`] when it does not;
    /// [`StoreError::Untrusted`] when the machine that answered is not the
    /// pinned one, or answers as another gateway than the one paired;
    /// [`StoreError::GatewayOld`] below the required protocol.
    pub fn info(&self) -> std::result::Result<Info, StoreError> {
        self.check_transfer()?;
        self.runtime.block_on(self.probe())
    }

    /// [`Self::info`] as a future with a caller-controlled deadline.
    pub(crate) async fn probe(&self) -> std::result::Result<Info, StoreError> {
        let info = self.client.info().await.map_err(plain_error)?;
        if info.gateway_id.hex() != self.gateway_id {
            return Err(StoreError::Untrusted(format!(
                "the gateway answered as {}, not as the paired {}",
                info.gateway_id, self.gateway_id
            )));
        }
        Ok(info)
    }

    /// The writer epoch and the head this gateway holds, **both verified**
    /// under the vault key (E2, E4): the epoch is the greater of the head's
    /// and the standing claim's. What a pass asks first.
    ///
    /// # Errors
    /// [`StoreError`] by the client's failure; an unsigned answer is refused.
    pub fn head_and_epoch(&self) -> std::result::Result<(u64, Option<Head>), StoreError> {
        self.check_transfer()?;
        let state = self
            .runtime
            .block_on(self.client.head_state(&self.vault, &self.gateway))
            .map_err(|error| self.store_error(error))?;
        let head = state.head.as_ref().map(head_of_view);
        if let Some(head) = &head
            && head.epoch == self.epoch
        {
            self.saw_generation(head.generation);
        }
        Ok((state.epoch, head))
    }

    fn signed_head(
        &self,
        name: &Name,
        prev: Option<&Name>,
        taken_at_ms: i64,
        writes: u64,
    ) -> SetHead {
        let generation = self.next_generation();
        let fields = HeadFields {
            epoch: self.epoch,
            generation,
            writes,
            taken_at_ms,
            manifest: wire_name(name),
            prev: prev.map(wire_name),
        };
        SetHead {
            name: wire_name(name),
            prev: prev.map(wire_name),
            taken_at_ms,
            generation,
            writes,
            signature: sign_head(&self.identity, &self.gateway, &fields),
        }
    }
}

impl Store for GatewayStore {
    fn catalog(
        &self,
        known: Option<centraid_gateway::rules::wire::CatalogVersion>,
    ) -> std::result::Result<Option<centraid_gateway::rules::wire::CatalogView>, StoreError> {
        self.check_transfer()?;
        self.runtime
            .block_on(self.client.catalog(&self.vault, known))
            .map(Some)
            .map_err(|error| self.store_error(error))
    }

    fn incarnation(&self) -> std::result::Result<[u8; 16], StoreError> {
        self.check_transfer()?;
        let info = self
            .runtime
            .block_on(async { tokio::time::timeout(REACH_CAP, self.probe()).await })
            .map_err(|_| StoreError::Unreachable("no answer in time".to_owned()))??;
        self.check_transfer()?;
        Ok(*info.incarnation.as_bytes())
    }
    fn gateway_id(&self) -> &str {
        &self.gateway_id
    }

    fn is_relayed(&self) -> bool {
        matches!(
            self.client.selected_path(),
            SelectedPath::PublicRelay | SelectedPath::CustomRelay
        )
    }

    fn exists(&self, names: &[Name]) -> std::result::Result<Vec<Name>, StoreError> {
        self.check_transfer()?;
        let asked: Vec<WireName> = names.iter().map(wire_name).collect();
        let missing = self
            .runtime
            .block_on(self.client.exists(&self.vault, &asked))
            .map_err(|error| self.store_error(error))?;
        Ok(missing.iter().map(plane_name).collect())
    }

    /// `POST bundle`: each frame answered on its own, in the order sent.
    fn bundle(
        &self,
        parts: &[Outgoing],
    ) -> std::result::Result<Vec<(Name, FrameAnswer)>, StoreError> {
        self.check_transfer()?;
        let sent: Vec<Part> = parts
            .iter()
            .map(|part| Part {
                name: wire_name(&part.name),
                digest: wire_digest(&part.digest),
                source: Source::Bytes(bytes::Bytes::from_owner(part.bytes.clone())),
            })
            .collect();
        let answer = self
            .runtime
            .block_on(self.client.bundle_parts(&self.vault, sent))
            .map_err(|error| self.store_error(error))?;
        let mut out: Vec<(Name, FrameAnswer)> = answer
            .results
            .iter()
            .map(|result| (plane_name(&result.name()), frame_answer(result)))
            .collect();
        // IN THE ORDER SENT, as the trait promises.
        let order: BTreeMap<Name, usize> = parts
            .iter()
            .enumerate()
            .map(|(index, part)| (part.name, index))
            .collect();
        out.sort_by_key(|(name, _)| order.get(name).copied().unwrap_or(usize::MAX));
        Ok(out)
    }

    fn get(&self, name: &Name, sink: &mut dyn Write) -> std::result::Result<u64, StoreError> {
        let bytes = self.get_owned(name)?;
        sink.write_all(&bytes)?;
        Ok(bytes.len() as u64)
    }

    fn get_owned(&self, name: &Name) -> std::result::Result<Vec<u8>, StoreError> {
        self.check_transfer()?;
        let bytes = self
            .runtime
            .block_on(self.client.get(&self.vault, &wire_name(name), None))
            .map_err(|error| self.missing_or(name, error))?;
        self.check_transfer()?;
        Ok(bytes)
    }

    fn get_owned_bounded(
        &self,
        name: &Name,
        max_bytes: usize,
    ) -> std::result::Result<Vec<u8>, StoreError> {
        self.check_transfer()?;
        let bytes = self
            .runtime
            .block_on(self.client.get_bounded(
                &self.vault,
                &wire_name(name),
                u64::try_from(max_bytes).unwrap_or(u64::MAX),
            ))
            .map_err(|error| match error {
                ClientError::Protocol(detail) => StoreError::Damaged(detail),
                other => self.missing_or(name, other),
            })?;
        self.check_transfer()?;
        Ok(bytes)
    }

    fn get_range(
        &self,
        name: &Name,
        offset: u64,
        len: Option<u64>,
        sink: &mut dyn Write,
    ) -> std::result::Result<u64, StoreError> {
        self.check_transfer()?;
        let range = centraid_gateway::rules::range::ByteRange {
            first: offset,
            last: len.map(|len| offset.saturating_add(len).saturating_sub(1)),
        };
        let bytes = self
            .runtime
            .block_on(self.client.get(&self.vault, &wire_name(name), Some(range)))
            .map_err(|error| match error {
                ClientError::Refused(WireRefusal::BadRange { .. }) => {
                    StoreError::Io(std::io::Error::new(
                        std::io::ErrorKind::InvalidData,
                        "the object is shorter than the range asked",
                    ))
                }
                other => self.missing_or(name, other),
            })?;
        self.check_transfer()?;
        sink.write_all(&bytes)?;
        Ok(bytes.len() as u64)
    }

    fn get_many(
        &self,
        names: &[Name],
        each: &mut dyn FnMut(&Name, &[u8]) -> std::io::Result<()>,
    ) -> std::result::Result<usize, StoreError> {
        self.check_transfer()?;
        let asked: Vec<WireName> = names.iter().map(wire_name).collect();
        self.runtime
            .block_on(self.client.fetch_each(&self.vault, &asked, |frame| {
                self.checkpoint().map_err(std::io::Error::other)?;
                each(&plane_name(&frame.name), &frame.bytes)
            }))
            .map_err(|error| self.store_error(error))
    }

    fn get_many_bounded(
        &self,
        names: &[Name],
        max_object_bytes: usize,
        each: &mut dyn FnMut(&Name, &[u8]) -> std::io::Result<()>,
    ) -> std::result::Result<usize, StoreError> {
        self.check_transfer()?;
        let asked: Vec<WireName> = names.iter().map(wire_name).collect();
        self.runtime
            .block_on(self.client.fetch_each_bounded(
                &self.vault,
                &asked,
                u64::try_from(max_object_bytes).unwrap_or(u64::MAX),
                |frame| {
                    self.checkpoint().map_err(std::io::Error::other)?;
                    each(&plane_name(&frame.name), &frame.bytes)
                },
            ))
            .map_err(|error| match error {
                ClientError::Protocol(detail) => StoreError::Damaged(detail),
                other => self.store_error(other),
            })
    }

    fn head(&self) -> std::result::Result<Option<Head>, StoreError> {
        Ok(self.head_and_epoch()?.1)
    }

    fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Signed at the next generation. One `OUT_OF_ORDER` takes the standing
    /// generation as the floor and signs again; one `CLOCK_AHEAD` signs
    /// again at the gateway's clock (E3, E14). A second of either is the
    /// refusal.
    fn set_head(
        &self,
        name: &Name,
        prev: Option<&Name>,
        taken_at_ms: u64,
        writes: u64,
    ) -> std::result::Result<Head, StoreError> {
        self.check_transfer()?;
        let mut taken_at = signed(taken_at_ms);
        let mut retried = false;
        loop {
            let request = self.signed_head(name, prev, taken_at, writes);
            match self
                .runtime
                .block_on(self.client.set_head(&self.vault, &request))
            {
                Ok(view) => {
                    self.saw_generation(view.generation);
                    return Ok(head_of_view(&view));
                }
                Err(error) if !retried && self.absorb_out_of_order(&error) => retried = true,
                Err(ClientError::Refused(WireRefusal::ClockAhead { skew_ms })) if !retried => {
                    taken_at = taken_at.saturating_sub(skew_ms);
                    retried = true;
                }
                Err(error) => return Err(self.missing_or(name, error)),
            }
        }
    }

    fn snapshots(&self) -> std::result::Result<Vec<SnapshotEntry>, StoreError> {
        self.check_transfer()?;
        let views = self
            .runtime
            .block_on(self.client.snapshots_all(&self.vault))
            .map_err(|error| self.store_error(error))?;
        let mut entries: Vec<SnapshotEntry> = views.iter().map(snapshot_of_view).collect();
        entries.sort_by_key(|entry| (entry.taken_at_ms, entry.name));
        Ok(entries)
    }

    fn list(
        &self,
        after: Option<&Name>,
        limit: usize,
    ) -> std::result::Result<Vec<ObjectEntry>, StoreError> {
        self.check_transfer()?;
        let after = after.map(wire_name);
        let entries = self
            .runtime
            .block_on(self.client.objects(&self.vault, after.as_ref(), limit))
            .map_err(|error| self.store_error(error))?;
        Ok(entries.iter().map(object_of_view).collect())
    }

    /// Signed at the next generation, retried once above an `OUT_OF_ORDER`.
    fn delete(
        &self,
        names: &[Name],
        head_root: Option<&Name>,
    ) -> std::result::Result<Deleted, StoreError> {
        self.check_transfer()?;
        let asked: Vec<WireName> = names.iter().map(wire_name).collect();
        let head_root = head_root.map(wire_name);
        let mut retried = false;
        let answer = loop {
            let generation = self.next_generation();
            let request = DeleteRequest {
                names: asked.clone(),
                generation,
                head_root,
                signature: sign_delete(
                    &self.identity,
                    &self.gateway,
                    self.epoch,
                    generation,
                    head_root.as_ref(),
                    &asked,
                ),
            };
            match self
                .runtime
                .block_on(self.client.delete(&self.vault, &request))
            {
                Ok(answer) => {
                    self.saw_generation(generation);
                    break answer;
                }
                Err(error) if !retried && self.absorb_out_of_order(&error) => retried = true,
                Err(error) => return Err(self.store_error(error)),
            }
        };
        Ok(Deleted {
            deleted: answer.deleted.iter().map(plane_name).collect(),
            freed: answer.freed.iter().map(plane_name).collect(),
            refused: answer
                .refused
                .iter()
                .map(|refused| {
                    (
                        plane_name(&refused.name),
                        Refusal::from_wire_code(refused.code),
                    )
                })
                .collect(),
        })
    }

    fn check_name(&self, name: &Name) -> std::result::Result<NameCheck, StoreError> {
        self.check_transfer()?;
        let asked = wire_name(name);
        let mut retried = false;
        let answer = loop {
            let generation = self.next_generation();
            let request = CheckRequest {
                name: asked,
                generation,
                signature: sign_check(
                    &self.identity,
                    &self.gateway,
                    self.epoch,
                    generation,
                    &asked,
                ),
            };
            match self
                .runtime
                .block_on(self.client.check(&self.vault, &request))
            {
                Ok(answer) => {
                    self.saw_generation(generation);
                    break answer;
                }
                Err(error) if !retried && self.absorb_out_of_order(&error) => retried = true,
                Err(error) => return Err(self.store_error(error)),
            }
        };
        Ok(check_of_state(answer.state))
    }

    fn held(
        &self,
        after: Option<&Name>,
        limit: usize,
    ) -> std::result::Result<Vec<HeldEntry>, StoreError> {
        self.check_transfer()?;
        let after = after.map(wire_name);
        let entries = self
            .runtime
            .block_on(self.client.held(&self.vault, after.as_ref(), limit))
            .map_err(|error| self.store_error(error))?;
        Ok(entries.iter().map(held_of_view).collect())
    }

    /// Signed at the next generation, retried once above an `OUT_OF_ORDER`.
    fn undo(&self, names: Option<&[Name]>) -> std::result::Result<u64, StoreError> {
        self.check_transfer()?;
        let asked: Option<Vec<WireName>> = names.map(|names| names.iter().map(wire_name).collect());
        let mut retried = false;
        loop {
            let generation = self.next_generation();
            let request = UndoRequest {
                names: asked.clone(),
                generation,
                signature: sign_undo(
                    &self.identity,
                    &self.gateway,
                    self.epoch,
                    generation,
                    asked.as_deref(),
                ),
            };
            match self
                .runtime
                .block_on(self.client.undo(&self.vault, &request))
            {
                Ok(undone) => {
                    self.saw_generation(generation);
                    return Ok(undone.undone);
                }
                Err(error) if !retried && self.absorb_out_of_order(&error) => retried = true,
                Err(error) => return Err(self.store_error(error)),
            }
        }
    }
}

/// One frame's answer, as the plane reads it (spec §4). `taken` carries the digest the gateway
/// holds; whether it is an acknowledgement is the engine's to judge against the digest it sent.
fn frame_answer(result: &FrameResult) -> FrameAnswer {
    match result {
        FrameResult::Stored { .. } => FrameAnswer::Stored,
        FrameResult::There { .. } => FrameAnswer::There,
        FrameResult::Held { .. } => FrameAnswer::Held,
        FrameResult::Taken { digest, state, .. } => FrameAnswer::Taken {
            digest: plane_digest(digest),
            state: *state,
        },
        FrameResult::Full { .. } => FrameAnswer::Full,
        FrameResult::TooLarge { .. } => FrameAnswer::TooLarge,
        FrameResult::Refused { code, .. } => FrameAnswer::Refused(Refusal::from_wire_code(*code)),
    }
}

/// What a store refusal says of the gateway's reach, in the plane's words: `too_old` is its own
/// ("update your gateway"), never folded into unreachable. `None` when the refusal is about one
/// call and not about the gateway.
#[must_use]
pub fn reach_of(error: &StoreError) -> Option<Reach> {
    match error {
        StoreError::Unreachable(_) | StoreError::Io(_) => Some(Reach::Unreachable),
        StoreError::Untrusted(_) => Some(Reach::Untrusted),
        StoreError::GatewayOld { .. } => Some(Reach::TooOld),
        StoreError::Moved { .. } => Some(Reach::Moved),
        StoreError::Refused(Refusal::Unauthorized) => Some(Reach::PairAgain),
        StoreError::Refused(Refusal::Frozen) => Some(Reach::Frozen),
        StoreError::Refused(Refusal::Busy) => Some(Reach::Busy),
        _ => None,
    }
}

/// The gateway tokens the shell handed the core, by gateway id (#1191, E12):
/// kept in memory, never written.
pub type Tokens = BTreeMap<String, Token>;

/// A gateway that answered, and the store to it.
pub struct Reached {
    pub gateway: Gateway,
    pub store: GatewayStore,
    /// The gateway's clock when it answered: what a `MOVED` heard in this pass
    /// is dated by, since the refusal itself carries no time a client reads.
    pub gateway_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionFailure {
    Silent,
    Untrusted,
    TooOld,
    PairAgain,
    /// Another writer stands there. The ledger says at which epoch.
    Moved,
    Refused,
}

pub type ConnectionOutcome = std::result::Result<Reached, ConnectionFailure>;

pub const REACH_CAP: std::time::Duration = std::time::Duration::from_secs(12);

const FIRST_RETRY: std::time::Duration = std::time::Duration::from_secs(30);
const LAST_RETRY: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// When something that did not answer is tried again: later each time.
#[derive(Debug, Default)]
pub struct Retry {
    misses: u32,
    next: Option<std::time::Instant>,
}

impl Retry {
    pub fn due(&self) -> bool {
        self.next
            .is_none_or(|next| std::time::Instant::now() >= next)
    }

    pub fn missed(&mut self) {
        let wait = FIRST_RETRY
            .saturating_mul(1 << self.misses.min(8))
            .min(LAST_RETRY);
        self.misses = self.misses.saturating_add(1);
        self.next = Some(std::time::Instant::now() + wait);
    }

    fn after(&self) -> Option<std::time::Duration> {
        self.next
            .map(|next| next.saturating_duration_since(std::time::Instant::now()))
    }
}

/// Whether the paired gateway answers, and when one that did not is tried again. A gateway that is
/// switched off costs one wait and is then left alone, for longer each time.
#[derive(Debug, Default)]
pub struct Contact {
    tries: usize,
    reach: Retry,
    /// A gateway that answers and takes nothing, paused or busy, is asked again in its turn too.
    held: Retry,
    /// Writing the gateway's address where a new phone finds it. The relays that keep it can be
    /// out of reach while the gateway itself answers.
    pub address: Retry,
    /// The connection the last pass opened. A photograph on its way in is sent over it, and
    /// never opens one of its own.
    line: Option<(String, Client)>,
}

impl Contact {
    pub fn may_try(&self) -> bool {
        self.reach.due()
    }

    pub fn try_now(&mut self) {
        self.reach = Retry::default();
        self.held = Retry::default();
        self.address = Retry::default();
    }

    pub const fn answers(&self) -> bool {
        self.line.is_some()
    }

    pub const fn tries(&self) -> usize {
        self.tries
    }

    pub fn retry_after(&self) -> Option<std::time::Duration> {
        self.reach.after().or_else(|| self.held.after())
    }

    /// A pass ended. One wait is one miss, however many passes met it.
    pub fn ended(&mut self, held: bool) {
        if !held {
            self.held = Retry::default();
        } else if self.held.due() {
            self.held.missed();
        }
    }

    fn answered(&mut self, gateway_id: &str, client: &Client) {
        self.line = Some((gateway_id.to_owned(), client.sibling()));
    }

    pub fn missed(&mut self) {
        self.line = None;
        self.reach.missed();
    }

    pub fn line(&self, gateway_id: &str) -> Option<Client> {
        self.line
            .as_ref()
            .filter(|(id, _)| id == gateway_id)
            .map(|(_, client)| client.sibling())
    }
}

enum Probe {
    Answered { time_ms: i64, incarnation: [u8; 16] },
    Untrusted,
    Old,
    Silent,
}

pub fn reach(
    state: &DeviceState,
    tokens: &Tokens,
    contact: &std::sync::Mutex<Contact>,
    identity: &ed25519_dalek::SigningKey,
    runtime: &tokio::runtime::Handle,
) -> Result<ConnectionOutcome> {
    let contact = || {
        contact
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    if !contact().may_try() {
        return Ok(Err(ConnectionFailure::Silent));
    }
    let Some(gateway) = state
        .paired_gateway()
        .map_err(super::plane_error)?
        .filter(|gateway| gateway.superseded().is_none())
    else {
        return Ok(Err(ConnectionFailure::Silent));
    };
    let store = if let Some(token) = tokens.get(&gateway.gateway_id) {
        GatewayStore::for_gateway(&gateway, *token, identity, runtime)?
    } else {
        state
            .set_reach(&gateway.gateway_id, Reach::PairAgain, None, super::now_ms())
            .map_err(super::plane_error)?;
        return Ok(Err(ConnectionFailure::PairAgain));
    };
    let answer = runtime.block_on(probe(store.probe(), REACH_CAP));
    {
        let mut contact = contact();
        contact.tries += 1;
        if matches!(answer, Probe::Silent) {
            contact.missed();
        } else {
            contact.reach = Retry::default();
        }
    }
    match answer {
        Probe::Answered {
            time_ms,
            incarnation,
        } => {
            if let Err(error) = state.observe_gateway_store(&store, &incarnation) {
                if matches!(
                    &error,
                    centraid_vault::backup::PlaneError::Store(StoreError::Refused(
                        Refusal::Unauthorized
                    ))
                ) {
                    state
                        .set_reach(&gateway.gateway_id, Reach::PairAgain, None, super::now_ms())
                        .map_err(super::plane_error)?;
                    return Ok(Err(ConnectionFailure::PairAgain));
                }
                if let centraid_vault::backup::PlaneError::Store(StoreError::Moved { epoch }) =
                    &error
                {
                    state
                        .set_reach(
                            &gateway.gateway_id,
                            Reach::Moved,
                            Some(*epoch),
                            super::now_ms(),
                        )
                        .map_err(super::plane_error)?;
                    return Ok(Err(ConnectionFailure::Moved));
                }
                return Err(super::plane_error(error));
            }
            state
                .set_reach(&gateway.gateway_id, Reach::Ok, None, super::now_ms())
                .map_err(super::plane_error)?;
            contact().answered(&gateway.gateway_id, store.client());
            Ok(Ok(Reached {
                gateway,
                store,
                gateway_ms: time_ms,
            }))
        }
        Probe::Untrusted => {
            tracing::warn!(
                gateway = %gateway.gateway_id,
                "a machine that is not the pinned gateway answered"
            );
            state
                .set_reach(&gateway.gateway_id, Reach::Untrusted, None, super::now_ms())
                .map_err(super::plane_error)?;
            Ok(Err(ConnectionFailure::Untrusted))
        }
        Probe::Old => {
            // "UPDATE YOUR GATEWAY": its own word, never folded into unreachable.
            state
                .set_reach(&gateway.gateway_id, Reach::TooOld, None, super::now_ms())
                .map_err(super::plane_error)?;
            Ok(Err(ConnectionFailure::TooOld))
        }
        Probe::Silent => {
            tracing::debug!(gateway = %gateway.gateway_id, "a paired gateway did not answer");
            state
                .set_reach(
                    &gateway.gateway_id,
                    Reach::Unreachable,
                    None,
                    super::now_ms(),
                )
                .map_err(super::plane_error)?;
            Ok(Err(ConnectionFailure::Silent))
        }
    }
}

async fn probe<F>(operation: F, cap: std::time::Duration) -> Probe
where
    F: std::future::Future<Output = std::result::Result<Info, StoreError>>,
{
    match tokio::time::timeout(cap, operation).await {
        Ok(Ok(info)) => Probe::Answered {
            time_ms: info.time_ms,
            incarnation: *info.incarnation.as_bytes(),
        },
        Ok(Err(StoreError::Untrusted(_))) => Probe::Untrusted,
        Ok(Err(StoreError::GatewayOld { .. })) => Probe::Old,
        Ok(Err(_)) | Err(_) => Probe::Silent,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gateway_that_answered_with_its_own_fault_answered_and_refused() {
        let error = plain_error(ClientError::GatewayFault);
        assert!(
            matches!(&error, StoreError::Refused(Refusal::Other(code)) if code == "INTERNAL"),
            "{error:?}"
        );
        assert_eq!(reach_of(&error), None);
    }

    fn answer(time_ms: i64) -> std::result::Result<Info, StoreError> {
        Ok(Info {
            gateway_id: centraid_gateway::rules::ids::GatewayId::from_bytes([1; 32]),
            protocol: centraid_gateway::rules::limits::PROTOCOL,
            time_ms,
            label: None,
            incarnation: centraid_gateway::rules::ids::Incarnation::from_bytes([7; 16]),
        })
    }

    #[tokio::test(start_paused = true)]
    async fn a_single_gateway_probe_names_an_answer_and_caps_absence() {
        let alive = probe(std::future::ready(answer(10)), REACH_CAP).await;
        assert!(matches!(alive, Probe::Answered { time_ms: 10, .. }));
        let asleep = probe(
            std::future::pending::<std::result::Result<Info, StoreError>>(),
            REACH_CAP,
        )
        .await;
        assert!(matches!(asleep, Probe::Silent));
    }

    /// **A `MOVED` IS BELIEVED ONLY WITH PROOF** (#1191, E4, B3): a claim the vault key signed
    /// for this gateway, above the epoch this phone holds there. A genuine claim at or below
    /// it, one signed by another key, or one made for another gateway is a refusal like any
    /// other, never a takeover.
    #[test]
    fn a_moved_is_believed_only_with_a_signed_claim_above_the_epoch_held() {
        use centraid_gateway::rules::ids::Nonce;
        use centraid_gateway::rules::signing::sign_claim;
        let runtime = tokio::runtime::Runtime::new().expect("a runtime");
        let mine = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let stranger = ed25519_dalek::SigningKey::from_bytes(&[8; 32]);
        let gateway = GatewayId::from_bytes([3; 32]);
        let elsewhere = GatewayId::from_bytes([4; 32]);
        let store = GatewayStore::over(
            Client::first_contact(&Destination {
                gateway_id: gateway,
                relay_url: None,
                addrs: vec!["127.0.0.1:1".to_owned()],
                custom_relay: false,
            }),
            &mine,
            gateway.hex(),
            2,
            0,
            runtime.handle(),
        )
        .expect("a store");
        let nonce = Nonce::from_bytes([5; 40]);
        let token_hash = Token::from_bytes([9; 32]).hash();
        let moved = |key: &ed25519_dalek::SigningKey, at: &GatewayId, epoch: u64| {
            ClientError::Refused(WireRefusal::Moved {
                epoch,
                claim: Box::new(ClaimView {
                    epoch,
                    head_seen: None,
                    nonce,
                    token_hash,
                    signature: sign_claim(key, at, epoch, None, &nonce, &token_hash),
                }),
            })
        };
        assert!(matches!(
            store.store_error(moved(&mine, &gateway, 3)),
            StoreError::Moved { epoch: 3 }
        ));
        for (what, error) in [
            ("at the epoch held", moved(&mine, &gateway, 2)),
            ("below it", moved(&mine, &gateway, 1)),
            ("signed by another key", moved(&stranger, &gateway, 3)),
            ("made for another gateway", moved(&mine, &elsewhere, 3)),
        ] {
            assert!(
                matches!(
                    store.store_error(error),
                    StoreError::Refused(Refusal::Other(ref code)) if code == "MOVED"
                ),
                "a claim {what} moved the phone"
            );
        }
    }

    /// **A WRONG CERTIFICATE AND A DAMAGED COPY ARE NOT AN ABSENT GATEWAY**
    /// (#1080, the audit's finding 5): a phone away from home waits it out,
    /// and these two are the member's to hear about.
    #[test]
    fn a_wrong_certificate_is_untrusted_and_bytes_off_their_digest_are_damaged() {
        assert!(matches!(
            plain_error(ClientError::Untrusted),
            StoreError::Untrusted(_)
        ));
        assert!(matches!(
            plain_error(ClientError::Damaged("a flipped bit".to_owned())),
            StoreError::Damaged(_)
        ));
        assert!(matches!(
            plain_error(ClientError::Unreachable("away".to_owned())),
            StoreError::Unreachable(_)
        ));
    }
}
