//!
//! **Every answer comes out of [`crate::rules`].** Each RPC runs on one
//! bidirectional QUIC stream:
//!
//! - Request: `u32be(header_len) || json(RpcRequest)` (+ raw `rules::bundle`
//!   binary frames for `RpcOp::Bundle`).
//! - Response: `u32be(header_len) || json(RpcResponse)` (+ raw object bytes
//!   for `RpcResponse::Object`, or `rules::bundle` binary frames for
//!   `RpcResponse::FetchStream`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use iroh::endpoint::{RecvStream, SendStream};
use serde::Serialize;

use crate::rules::bundle::{Decoder, FrameHeader, HEADER_LEN, Step, header as frame_header};
use crate::rules::code::{Code, Refusal, RefusalBody};
use crate::rules::engine::{Access, Arrival, Finding, Gateway, PutOutcome};
use crate::rules::ids::{Digest, Name, Token, VaultId};
use crate::rules::limits::{MAX_BUNDLE_BYTES, MAX_JSON_BYTES, MAX_NAMES, MAX_OBJECT_BYTES};
use crate::rules::range::resolve;
use crate::rules::state::{Fault, ObjectRecord, StoreFault};
use crate::rules::wire::{
    BundleAnswer, CheckRequest, DeleteRequest, FrameResult, Missing, PairKind, PairRequest,
    Revoked, RpcOp, RpcRequest, RpcResponse, UndoRequest,
};
use crate::server::recovery::{self, JournalEntry};
use crate::server::serve::Cable;
use crate::server::state::SqliteState;
use crate::server::store::{ObjectStore, PackId, PackLocation, PackStaging, StagedPack};
use crate::server::{Event, Handle, Shared};

/// Chunk size for positioned packfile streaming reads (256 KiB).
const STREAM_CHUNK_BYTES: u64 = 256 * 1024;

/// Idle timeout while streaming a bundle upload.
const BUNDLE_IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);

pub(super) async fn blocking<T: Send + 'static>(
    shared: &Handle,
    op: impl FnOnce(&mut Gateway<SqliteState>) -> Result<T, Fault> + Send + 'static,
) -> Result<T, Fault> {
    let shared = Arc::clone(shared);
    match tokio::task::spawn_blocking(move || shared.rules(op)).await {
        Ok(outcome) => outcome,
        Err(error) => Err(StoreFault::new(format!("a blocking task failed: {error}")).into()),
    }
}

fn mark_if_gone(
    gateway: &mut Gateway<SqliteState>,
    store: &ObjectStore,
    vault: &VaultId,
    name: &Name,
    now_ms: i64,
) -> Result<bool, Fault> {
    let Some((record, loc)) = gateway.state.object_with_location(vault, name)? else {
        return Ok(false);
    };
    if record.damaged_at_ms.is_some() || store.has_slice(vault, loc, record.size) {
        return Ok(false);
    }
    gateway.record_scrub(vault, &record, Finding::Missing, now_ms)?;
    Ok(true)
}

/// Write a framed `RpcResponse` JSON header (`u32be(len) || json`) through `cable`.
///
/// # Errors
///
/// Returns `Err(())` if the cable was cut or the QUIC stream closed.
pub async fn write_response_header(
    send: &mut SendStream,
    cable: &Cable,
    response: &RpcResponse,
) -> Result<(), ()> {
    let bytes = serde_json::to_vec(response).map_err(|_| ())?;
    let len = u32::try_from(bytes.len()).map_err(|_| ())?;
    let mut framed = Vec::with_capacity(4 + bytes.len());
    framed.extend_from_slice(&len.to_be_bytes());
    framed.extend_from_slice(&bytes);
    write_cabled(send, cable, &framed).await
}

/// Read a framed `RpcRequest` JSON header (`u32be(len) || json`) through `cable`.
///
/// # Errors
///
/// Returns `Err(Refusal)` if malformed/oversized or `Err(Refusal::BadRequest)` if closed.
pub async fn read_request_header(
    recv: &mut RecvStream,
    cable: &Cable,
) -> Result<RpcRequest, Refusal> {
    let mut len_buf = [0_u8; 4];
    read_exact_cabled(recv, cable, &mut len_buf)
        .await
        .map_err(|()| Refusal::BadRequest)?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len > MAX_JSON_BYTES {
        return Err(Refusal::TooLarge {
            limit: MAX_JSON_BYTES as u64,
        });
    }
    let mut buf = vec![0_u8; len];
    read_exact_cabled(recv, cable, &mut buf)
        .await
        .map_err(|()| Refusal::BadRequest)?;
    serde_json::from_slice(&buf).map_err(|_| Refusal::BadRequest)
}

async fn read_exact_cabled(
    recv: &mut RecvStream,
    cable: &Cable,
    mut buf: &mut [u8],
) -> Result<(), ()> {
    while !buf.is_empty() {
        let n = read_some_cabled(recv, cable, buf).await?;
        if n == 0 {
            return Err(());
        }
        buf = &mut buf[n..];
    }
    Ok(())
}

async fn read_some_cabled(
    recv: &mut RecvStream,
    cable: &Cable,
    buf: &mut [u8],
) -> Result<usize, ()> {
    if cable.is_cut() {
        return Err(());
    }
    if cable.is_stalled() {
        std::future::pending::<()>().await;
    }
    let max = match cable.sent_room() {
        Some(0) => {
            cable.cut();
            return Err(());
        }
        Some(room) => buf.len().min(room),
        None => buf.len(),
    };
    match recv.read(&mut buf[..max]).await {
        Ok(Some(n)) => {
            if !cable.record_sent(n as u64) {
                return Err(());
            }
            Ok(n)
        }
        Ok(None) => Ok(0),
        Err(_) => Err(()),
    }
}

async fn write_cabled(send: &mut SendStream, cable: &Cable, mut data: &[u8]) -> Result<(), ()> {
    while !data.is_empty() {
        if cable.is_cut() {
            return Err(());
        }
        if cable.is_stalled() {
            std::future::pending::<()>().await;
        }
        let allow = match cable.consume_answered(data.len() as u64) {
            Some(0) => return Err(()),
            Some(n) => n.min(data.len()),
            None => data.len(),
        };
        send.write_all(&data[..allow]).await.map_err(|_| ())?;
        data = &data[allow..];
        cable.maybe_cut_answered();
    }
    Ok(())
}

fn refusal_response(refusal: &Refusal, now_ms: i64) -> RpcResponse {
    RpcResponse::Refused {
        refusal: Box::new(RefusalBody::of(refusal, now_ms)),
    }
}

fn fault_response(fault: &Fault, now_ms: i64) -> RpcResponse {
    match fault {
        Fault::Refused(refusal) => refusal_response(refusal, now_ms),
        Fault::Store(store) => {
            tracing::error!(detail = %store, "a store failed");
            RpcResponse::Refused {
                refusal: Box::new(RefusalBody::internal(now_ms)),
            }
        }
    }
}

fn ok_response<T: Serialize>(shared: &Shared, outcome: Result<T, Fault>) -> RpcResponse {
    match outcome {
        Ok(value) => match serde_json::to_value(value) {
            Ok(json) => RpcResponse::Ok { body: Some(json) },
            Err(error) => fault_response(&StoreFault::new(error.to_string()).into(), shared.now()),
        },
        Err(fault) => fault_response(&fault, shared.now()),
    }
}

fn require_token(token: Option<Token>) -> Result<Token, Fault> {
    token.ok_or(Fault::Refused(Refusal::Unauthorized))
}

/// Handle one bidirectional QUIC stream for one RPC.
pub async fn handle_stream(
    shared: Handle,
    cable: Arc<Cable>,
    mut send: SendStream,
    mut recv: RecvStream,
) {
    let request = match read_request_header(&mut recv, &cable).await {
        Ok(req) => req,
        Err(refusal) => {
            if !cable.is_cut() {
                let _ = write_response_header(
                    &mut send,
                    &cable,
                    &refusal_response(&refusal, shared.now()),
                )
                .await;
                let _ = send.finish();
            }
            return;
        }
    };

    let token = request.token;
    match request.op {
        RpcOp::Catalog { vault, known } => {
            let outcome = async {
                let token = require_token(token)?;
                blocking(&shared, move |gateway| {
                    gateway.catalog(&vault, &token, known.as_ref())
                })
                .await
            }
            .await;
            let _ = write_response_header(&mut send, &cable, &ok_response(&shared, outcome)).await;
        }
        RpcOp::Info => {
            let now = shared.now();
            let outcome = blocking(&shared, move |gateway| Ok(gateway.info(now))).await;
            #[cfg(feature = "test-harness")]
            let outcome = outcome.map(|mut info| {
                info.protocol = shared.store().knobs().protocol_or(info.protocol);
                info
            });
            let _ = write_response_header(&mut send, &cable, &ok_response(&shared, outcome)).await;
        }
        RpcOp::Nonce => {
            let now = shared.now();
            let outcome = match shared.fresh_nonce_id() {
                Ok(random) => {
                    blocking(&shared, move |gateway| gateway.issue_nonce(random, now)).await
                }
                Err(fault) => Err(fault),
            };
            let _ = write_response_header(&mut send, &cable, &ok_response(&shared, outcome)).await;
        }
        RpcOp::Pair { request } => {
            let response = handle_pair(&shared, request).await;
            let _ = write_response_header(&mut send, &cable, &response).await;
        }
        RpcOp::Head { vault } => {
            let outcome = async {
                let token = require_token(token)?;
                blocking(&shared, move |gateway| gateway.head(&vault, &token)).await
            }
            .await;
            let _ = write_response_header(&mut send, &cable, &ok_response(&shared, outcome)).await;
        }
        RpcOp::SetHead { vault, request } => {
            if shared.is_recovery_mode() {
                let _ = write_response_header(
                    &mut send,
                    &cable,
                    &refusal_response(&Refusal::Frozen { since_ms: 0 }, shared.now()),
                )
                .await;
                let _ = send.finish();
                return;
            }
            let outcome = async {
                let token = require_token(token)?;
                let now = shared.now();
                let data_dir = shared.data_dir().to_path_buf();
                blocking(&shared, move |gateway| {
                    let answer = gateway.set_head(&vault, &token, &request, now)?;
                    recovery::append_journal(
                        &data_dir,
                        &vault,
                        &JournalEntry::Head {
                            name: answer.name,
                            prev: answer.prev,
                            taken_at_ms: answer.taken_at_ms,
                            epoch: answer.epoch,
                            generation: answer.generation,
                            writes: answer.writes,
                            set_at_ms: answer.set_at_ms,
                            signature: answer.signature,
                        },
                    )?;
                    Ok(answer)
                })
                .await
            }
            .await;
            let _ = write_response_header(&mut send, &cable, &ok_response(&shared, outcome)).await;
        }
        RpcOp::Snapshots {
            vault,
            after,
            limit,
        } => {
            let outcome = async {
                let token = require_token(token)?;
                blocking(&shared, move |gateway| {
                    gateway.snapshots(&vault, &token, after.as_ref(), limit)
                })
                .await
            }
            .await;
            let _ = write_response_header(&mut send, &cable, &ok_response(&shared, outcome)).await;
        }
        RpcOp::Held {
            vault,
            after,
            limit,
        } => {
            let outcome = async {
                let token = require_token(token)?;
                blocking(&shared, move |gateway| {
                    gateway.held(&vault, &token, after.as_ref(), limit)
                })
                .await
            }
            .await;
            let _ = write_response_header(&mut send, &cable, &ok_response(&shared, outcome)).await;
        }
        RpcOp::Objects {
            vault,
            after,
            limit,
        } => {
            let outcome = async {
                let token = require_token(token)?;
                blocking(&shared, move |gateway| {
                    gateway.objects(&vault, &token, after.as_ref(), limit)
                })
                .await
            }
            .await;
            let _ = write_response_header(&mut send, &cable, &ok_response(&shared, outcome)).await;
        }
        RpcOp::Exists { vault, names } => {
            let response = handle_exists(&shared, vault, token, names).await;
            let _ = write_response_header(&mut send, &cable, &response).await;
        }
        RpcOp::Bundle {
            vault,
            content_length,
        } => {
            if shared.is_recovery_mode() {
                let _ = write_response_header(
                    &mut send,
                    &cable,
                    &refusal_response(&Refusal::Frozen { since_ms: 0 }, shared.now()),
                )
                .await;
                let _ = send.finish();
                return;
            }
            let response =
                handle_bundle(&shared, &cable, vault, token, content_length, &mut recv).await;
            let _ = write_response_header(&mut send, &cable, &response).await;
        }
        RpcOp::Get { vault, name, range } => {
            handle_get(&shared, &cable, vault, token, name, range, &mut send).await;
        }
        RpcOp::HeadObject { vault, name } => {
            let response = handle_head_object(&shared, vault, token, name).await;
            let _ = write_response_header(&mut send, &cable, &response).await;
        }
        RpcOp::Fetch { vault, names } => {
            handle_fetch(&shared, &cable, vault, token, names, &mut send).await;
        }
        RpcOp::Check { vault, request } => {
            if shared.is_recovery_mode() {
                let _ = write_response_header(
                    &mut send,
                    &cable,
                    &refusal_response(&Refusal::Frozen { since_ms: 0 }, shared.now()),
                )
                .await;
                let _ = send.finish();
                return;
            }
            let response = handle_check(&shared, vault, token, request).await;
            let _ = write_response_header(&mut send, &cable, &response).await;
        }
        RpcOp::Delete { vault, request } => {
            if shared.is_recovery_mode() {
                let _ = write_response_header(
                    &mut send,
                    &cable,
                    &refusal_response(&Refusal::Frozen { since_ms: 0 }, shared.now()),
                )
                .await;
                let _ = send.finish();
                return;
            }
            let response = handle_delete(&shared, vault, token, request).await;
            let _ = write_response_header(&mut send, &cable, &response).await;
        }
        RpcOp::Undo { vault, request } => {
            if shared.is_recovery_mode() {
                let _ = write_response_header(
                    &mut send,
                    &cable,
                    &refusal_response(&Refusal::Frozen { since_ms: 0 }, shared.now()),
                )
                .await;
                let _ = send.finish();
                return;
            }
            let response = handle_undo(&shared, vault, token, request).await;
            let _ = write_response_header(&mut send, &cable, &response).await;
        }
        RpcOp::Revoke { vault } => {
            if shared.is_recovery_mode() {
                let _ = write_response_header(
                    &mut send,
                    &cable,
                    &refusal_response(&Refusal::Frozen { since_ms: 0 }, shared.now()),
                )
                .await;
                let _ = send.finish();
                return;
            }
            let outcome = async {
                let token = require_token(token)?;
                blocking(&shared, move |gateway| gateway.revoke(&vault, &token))
                    .await
                    .map(|()| Revoked { revoked: true })
            }
            .await;
            let _ = write_response_header(&mut send, &cable, &ok_response(&shared, outcome)).await;
        }
        RpcOp::PutDiscoveryPacket {
            vault,
            slot,
            packet,
        } => {
            if shared.is_recovery_mode() {
                let _ = write_response_header(
                    &mut send,
                    &cable,
                    &refusal_response(&Refusal::Frozen { since_ms: 0 }, shared.now()),
                )
                .await;
                let _ = send.finish();
                return;
            }
            let outcome = async {
                let token = require_token(token)?;
                let now = shared.now();
                if crate::client::pkarr::parse_signed_packet_bytes(&packet).is_err() {
                    return Err(Fault::Refused(Refusal::BadRequest));
                }
                blocking(&shared, move |gateway| {
                    gateway.put_discovery_packet(&vault, &token, slot, &packet, now)
                })
                .await
            }
            .await;
            let _ = write_response_header(&mut send, &cable, &ok_response(&shared, outcome)).await;
        }
    }
    let _ = send.finish();
}

async fn handle_pair(shared: &Handle, request: PairRequest) -> RpcResponse {
    if shared.is_recovery_mode() && request.kind != PairKind::Read {
        return refusal_response(&Refusal::Frozen { since_ms: 0 }, shared.now());
    }
    let now = shared.now();
    let (vault_id, kind, label) = (request.vault_id, request.kind, request.label.clone());
    let claim_copy = request.claim;
    let nonce_copy = request.nonce;
    let token_hash_copy = request.token_hash;
    let data_dir = shared.data_dir().to_path_buf();
    let outcome = blocking(shared, move |gateway| {
        let paired = gateway.pair(&request, now)?;
        if kind == PairKind::Claim
            && let Some(claim) = claim_copy
        {
            recovery::append_journal(
                &data_dir,
                &vault_id,
                &JournalEntry::Claim {
                    epoch: claim.epoch,
                    head_seen: claim.head_seen,
                    nonce: nonce_copy,
                    token_hash: token_hash_copy,
                    signature: claim.signature,
                    claimed_at_ms: now,
                },
            )?;
        }
        Ok(paired)
    })
    .await;
    if let Ok(paired) = &outcome {
        shared.announce(&Event::Paired {
            vault: vault_id,
            kind,
            epoch: paired.epoch,
            label,
        });
    }
    ok_response(shared, outcome)
}

async fn handle_exists(
    shared: &Handle,
    vault: VaultId,
    token: Option<Token>,
    names: Vec<Name>,
) -> RpcResponse {
    let token = match require_token(token) {
        Ok(token) => token,
        Err(fault) => return fault_response(&fault, shared.now()),
    };
    #[cfg(feature = "test-harness")]
    {
        shared.store().knobs().note_exists(names.len());
        if shared.store().knobs().lies() {
            return ok_response(
                shared,
                Ok::<_, Fault>(Missing {
                    missing: Vec::new(),
                }),
            );
        }
    }
    let worker = Arc::clone(shared);
    let outcome = blocking(shared, move |gateway| {
        let missing = gateway.exists(&vault, &token, &names)?;
        if names.len() > MAX_NAMES {
            return Ok(missing);
        }
        let missing_set: BTreeSet<Name> = missing.iter().copied().collect();
        let store = worker.store();
        let mut pack_lens: BTreeMap<PackId, Option<u64>> = BTreeMap::new();
        let mut gone = Vec::new();
        for name in &names {
            if missing_set.contains(name) {
                continue;
            }
            if let Some((record, loc)) = gateway.state.object_with_location(&vault, name)? {
                let pack_len = *pack_lens
                    .entry(loc.pack_id)
                    .or_insert_with(|| store.pack_len(&vault, &loc.pack_id));
                let present = loc
                    .pack_offset
                    .checked_add(record.size)
                    .is_some_and(|end| pack_len.is_some_and(|len| len >= end));
                if !present {
                    gone.push(*name);
                }
            }
        }
        if gone.is_empty() {
            return Ok(missing);
        }
        let now = worker.now();
        for name in &gone {
            mark_if_gone(gateway, store, &vault, name, now)?;
        }
        gateway.exists(&vault, &token, &names)
    })
    .await;
    ok_response(shared, outcome.map(|missing| Missing { missing }))
}

async fn served(
    shared: &Handle,
    vault: VaultId,
    token: Option<Token>,
    name: Name,
) -> Result<(ObjectRecord, Arc<std::fs::File>, u64), Fault> {
    let token = require_token(token)?;
    let worker = Arc::clone(shared);
    blocking(shared, move |gateway| {
        let record = gateway.object(&vault, &token, &name)?;
        let Some((_, loc)) = gateway.state.object_with_location(&vault, &name)? else {
            return Err(Refusal::NotFound { name: Some(name) }.into());
        };
        let file = match std::fs::File::open(worker.store().pack_path(&vault, &loc.pack_id)) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(Refusal::NotFound { name: Some(name) }.into());
            }
            Err(error) => return Err(StoreFault::new(error.to_string()).into()),
        };
        let file_len = file
            .metadata()
            .map_err(|error| StoreFault::new(error.to_string()))?
            .len();
        let valid_slice = loc
            .pack_offset
            .checked_add(record.size)
            .is_some_and(|end| file_len >= end);
        if !valid_slice {
            return Err(Refusal::NotFound { name: Some(name) }.into());
        }
        Ok((record, Arc::new(file), loc.pack_offset))
    })
    .await
}

async fn handle_get(
    shared: &Handle,
    cable: &Cable,
    vault: VaultId,
    token: Option<Token>,
    name: Name,
    range: Option<String>,
    send: &mut SendStream,
) {
    let (record, file, pack_offset) = match served(shared, vault, token, name).await {
        Ok(found) => found,
        Err(fault) => {
            let _ = write_response_header(send, cable, &fault_response(&fault, shared.now())).await;
            return;
        }
    };
    let span = match resolve(range.as_deref(), record.size) {
        Ok(span) => span,
        Err(refusal) => {
            let _ =
                write_response_header(send, cable, &refusal_response(&refusal, shared.now())).await;
            return;
        }
    };
    let (first, length) = span.map_or((0, record.size), |span| (span.first(), span.len()));
    let Some(start_offset) = pack_offset.checked_add(first) else {
        let _ = write_response_header(
            send,
            cable,
            &fault_response(
                &StoreFault::new("pack slice offset overflow").into(),
                shared.now(),
            ),
        )
        .await;
        return;
    };
    let header = RpcResponse::Object {
        size: length,
        total_size: record.size,
        digest: if span.is_none() {
            Some(record.digest)
        } else {
            None
        },
        partial: span.is_some(),
    };
    if write_response_header(send, cable, &header).await.is_err() {
        return;
    }
    #[cfg(feature = "test-harness")]
    {
        shared.store().knobs().note_get(name.as_bytes());
        if let Some(delay) = shared.store().knobs().read_delay(record.size) {
            tokio::time::sleep(delay).await;
        }
    }
    let _ = stream_slice(send, cable, file, start_offset, length).await;
}

async fn handle_head_object(
    shared: &Handle,
    vault: VaultId,
    token: Option<Token>,
    name: Name,
) -> RpcResponse {
    match served(shared, vault, token, name).await {
        Ok((record, _, _)) => RpcResponse::ObjectStat {
            size: record.size,
            digest: record.digest,
        },
        Err(fault) => fault_response(&fault, shared.now()),
    }
}

async fn stream_slice(
    send: &mut SendStream,
    cable: &Cable,
    file: Arc<std::fs::File>,
    mut pos: u64,
    mut remaining: u64,
) -> Result<(), ()> {
    while remaining > 0 {
        let want = usize::try_from(remaining.min(STREAM_CHUNK_BYTES)).unwrap_or(256 * 1024);
        let reader = Arc::clone(&file);
        let read_pos = pos;
        let bytes = tokio::task::spawn_blocking(move || {
            let mut buffer = vec![0_u8; want];
            ObjectStore::read_at(&reader, read_pos, &mut buffer)?;
            Ok::<Vec<u8>, std::io::Error>(buffer)
        })
        .await
        .map_err(|_| ())?
        .map_err(|_| ())?;
        write_cabled(send, cable, &bytes).await?;
        let n = bytes.len() as u64;
        pos += n;
        remaining -= n;
    }
    Ok(())
}

struct ValidFrame {
    slot: usize,
    arrival: Arrival,
    pack_offset: u64,
}

enum CurrentFrame {
    Writing {
        slot: usize,
        header: FrameHeader,
    },
    Dedup {
        slot: usize,
        header: FrameHeader,
        hasher: Box<blake3::Hasher>,
    },
    Skipping,
}

async fn handle_bundle(
    shared: &Handle,
    cable: &Cable,
    vault: VaultId,
    token: Option<Token>,
    content_length: u64,
    recv: &mut RecvStream,
) -> RpcResponse {
    #[cfg(feature = "test-harness")]
    shared.store().knobs().note_bundle();
    let outcome: Result<BundleAnswer, Fault> = async {
        let token = require_token(token)?;
        // A stranger is answered before a byte of the body is read.
        blocking(shared, move |gateway| {
            gateway.authorize(&vault, &token, Access::Read)
        })
        .await?;
        let _active = shared.bundle_guard();
        blocking(shared, move |gateway| {
            gateway.authorize(&vault, &token, Access::Write)
        })
        .await?;
        if content_length > MAX_BUNDLE_BYTES {
            return Err(Refusal::TooLarge {
                limit: MAX_BUNDLE_BYTES,
            }
            .into());
        }
        receive_bundle(shared, cable, &vault, &token, recv).await
    }
    .await;
    ok_response(shared, outcome)
}

async fn receive_bundle(
    shared: &Handle,
    cable: &Cable,
    vault: &VaultId,
    token: &Token,
    recv: &mut RecvStream,
) -> Result<BundleAnswer, Fault> {
    let mut slots: Vec<Option<FrameResult>> = Vec::new();
    let mut valid: Vec<ValidFrame> = Vec::new();
    let mut staging = shared.store().stage_pack();
    let mut decoder = Decoder::new();
    let mut current: Option<CurrentFrame> = None;
    let mut buf = vec![0_u8; 64 * 1024];

    let decode_outcome: Result<(), Fault> = async {
        loop {
            let read_res =
                tokio::time::timeout(BUNDLE_IDLE_TIMEOUT, read_some_cabled(recv, cable, &mut buf))
                    .await;
            let n = match read_res {
                Ok(Ok(0)) => break,
                Ok(Ok(n)) => n,
                Ok(Err(())) | Err(_) => return Err(Refusal::BadRequest.into()),
            };
            let mut rest = &buf[..n];
            loop {
                let (step, used) = decoder.step(rest)?;
                rest = &rest[used..];
                match step {
                    None => break,
                    Some(step) => {
                        advance_pack(
                            shared,
                            vault,
                            &mut staging,
                            &mut slots,
                            &mut valid,
                            &mut current,
                            step,
                        )
                        .await?;
                    }
                }
            }
        }
        while let (Some(step), _) = decoder.step(&[])? {
            advance_pack(
                shared,
                vault,
                &mut staging,
                &mut slots,
                &mut valid,
                &mut current,
                step,
            )
            .await?;
        }
        decoder.finish()?;
        Ok(())
    }
    .await;

    if !valid.is_empty() {
        match staging.finish_pack().await {
            Ok(Some(staged_pack)) => {
                let outcomes =
                    commit_pack_bundle(shared, vault, token, staged_pack, &valid).await?;
                for (frame, outcome) in valid.iter().zip(outcomes) {
                    let name = frame.arrival.name;
                    slots[frame.slot] = Some(match outcome {
                        Ok(PutOutcome::Stored(_)) => FrameResult::Stored { name },
                        Ok(PutOutcome::AlreadyStored(_)) => FrameResult::There { name },
                        Ok(PutOutcome::Lifted(_)) => FrameResult::Held { name },
                        Err(refusal) => FrameResult::of_refusal(name, &refusal),
                    });
                }
            }
            Ok(None) => {
                return Err(StoreFault::new("staged frames had no staged packfile").into());
            }
            Err(error) => match Fault::from(error) {
                Fault::Refused(Refusal::DiskFull) if decode_outcome.is_ok() => {
                    for frame in &valid {
                        slots[frame.slot] = Some(FrameResult::Full {
                            name: frame.arrival.name,
                        });
                    }
                }
                other => return Err(other),
            },
        }
    }

    decode_outcome?;

    let mut results = Vec::with_capacity(slots.len());
    for slot in slots {
        results.push(slot.ok_or_else(|| StoreFault::new("a bundle frame had no result"))?);
    }
    Ok(BundleAnswer { results })
}

async fn advance_pack(
    shared: &Handle,
    vault: &VaultId,
    staging: &mut PackStaging,
    slots: &mut Vec<Option<FrameResult>>,
    valid: &mut Vec<ValidFrame>,
    current: &mut Option<CurrentFrame>,
    step: Step<'_>,
) -> Result<(), Fault> {
    match step {
        Step::Header(header) => {
            let slot = slots.len();
            slots.push(None);
            if header.len > MAX_OBJECT_BYTES {
                slots[slot] = Some(FrameResult::TooLarge { name: header.name });
                *current = Some(CurrentFrame::Skipping);
                return Ok(());
            }
            let (vault_id, name, digest, len) = (*vault, header.name, header.digest, header.len);
            let worker = Arc::clone(shared);
            let already_live = blocking(shared, move |gateway| {
                let Some((record, loc)) = gateway.state.object_with_location(&vault_id, &name)?
                else {
                    return Ok(false);
                };
                Ok(record.is_live()
                    && record.digest == digest
                    && record.size == len
                    && worker.store().has_slice(&vault_id, loc, record.size))
            })
            .await?;
            if already_live {
                *current = Some(CurrentFrame::Dedup {
                    slot,
                    header,
                    hasher: Box::new(blake3::Hasher::new()),
                });
                return Ok(());
            }
            match staging
                .begin_frame(&header.name, &header.digest, header.len)
                .await
            {
                Ok(_) => {
                    *current = Some(CurrentFrame::Writing { slot, header });
                }
                Err(error) => match Fault::from(error) {
                    Fault::Refused(Refusal::DiskFull) => {
                        slots[slot] = Some(FrameResult::Full { name: header.name });
                        *current = Some(CurrentFrame::Skipping);
                    }
                    Fault::Refused(Refusal::TooLarge { .. }) => {
                        slots[slot] = Some(FrameResult::TooLarge { name: header.name });
                        *current = Some(CurrentFrame::Skipping);
                    }
                    other => return Err(other),
                },
            }
        }
        Step::Body(bytes) => match current {
            Some(CurrentFrame::Writing { slot, header }) => {
                let (slot_idx, name) = (*slot, header.name);
                if let Err(error) = staging.write_frame(bytes).await {
                    match Fault::from(error) {
                        Fault::Refused(Refusal::DiskFull) => {
                            slots[slot_idx] = Some(FrameResult::Full { name });
                            *current = Some(CurrentFrame::Skipping);
                        }
                        Fault::Refused(Refusal::TooLarge { .. }) => {
                            slots[slot_idx] = Some(FrameResult::TooLarge { name });
                            *current = Some(CurrentFrame::Skipping);
                        }
                        other => return Err(other),
                    }
                }
            }
            Some(CurrentFrame::Dedup { hasher, .. }) => {
                hasher.update(bytes);
            }
            Some(CurrentFrame::Skipping) | None => {}
        },
        Step::End => {
            let Some(finished) = current.take() else {
                return Ok(());
            };
            match finished {
                CurrentFrame::Writing { slot, header } => {
                    match staging.finish_frame(&header.digest).await {
                        Ok(Some((computed, size, pack_offset))) => {
                            valid.push(ValidFrame {
                                slot,
                                arrival: Arrival {
                                    name: header.name,
                                    declared: header.digest,
                                    digest: computed,
                                    size,
                                },
                                pack_offset,
                            });
                        }
                        Ok(None) => {
                            slots[slot] = Some(FrameResult::Refused {
                                name: header.name,
                                code: Code::DigestMismatch,
                            });
                        }
                        Err(error) => match Fault::from(error) {
                            Fault::Refused(Refusal::DiskFull) => {
                                slots[slot] = Some(FrameResult::Full { name: header.name });
                            }
                            other => return Err(other),
                        },
                    }
                }
                CurrentFrame::Dedup {
                    slot,
                    header,
                    hasher,
                } => {
                    let computed = Digest::from_bytes(*hasher.finalize().as_bytes());
                    slots[slot] = Some(if computed == header.digest {
                        FrameResult::There { name: header.name }
                    } else {
                        FrameResult::Refused {
                            name: header.name,
                            code: Code::DigestMismatch,
                        }
                    });
                }
                CurrentFrame::Skipping => {}
            }
        }
    }
    Ok(())
}

async fn commit_pack_bundle(
    shared: &Handle,
    vault: &VaultId,
    token: &Token,
    staged_pack: StagedPack,
    valid: &[ValidFrame],
) -> Result<Vec<Result<PutOutcome, Refusal>>, Fault> {
    let now = shared.now();
    let (vault, token, worker) = (*vault, *token, Arc::clone(shared));
    let arrivals: Vec<Arrival> = valid.iter().map(|frame| frame.arrival).collect();
    let offsets: Vec<u64> = valid.iter().map(|frame| frame.pack_offset).collect();
    let outcomes = blocking(shared, move |gateway| {
        let store = worker.store();
        let _committing = worker.commit_guard();
        let pack_id = store.promote_pack(staged_pack, &vault)?;
        let result = (|| -> Result<Vec<Result<PutOutcome, Refusal>>, Fault> {
            let mut checked = BTreeSet::new();
            for arrival in &arrivals {
                if checked.insert(arrival.name) {
                    mark_if_gone(gateway, store, &vault, &arrival.name, now)?;
                }
            }
            let slot = gateway.state.pack_slot();
            let outcomes = gateway.put_bundle_journaled(
                &vault,
                &token,
                &arrivals,
                now,
                |index| {
                    #[cfg(feature = "test-harness")]
                    if store.knobs().commit_fails() {
                        return Err(StoreFault::new("a commit the test made fail").into());
                    }
                    *slot
                        .lock()
                        .map_err(|_| StoreFault::new("the pack slot lock was poisoned"))? =
                        Some(PackLocation {
                            pack_id,
                            pack_offset: offsets[index],
                        });
                    #[cfg(feature = "test-harness")]
                    {
                        store.knobs().object_committed();
                        if store.knobs().rots(arrivals[index].size) {
                            let slice = PackLocation {
                                pack_id,
                                pack_offset: offsets[index],
                            };
                            store
                                .flip_bit(&vault, slice, arrivals[index].size)
                                .map_err(|error| StoreFault::new(error.to_string()))?;
                        }
                    }
                    Ok(())
                },
                |names| {
                    recovery::append_journal(
                        worker.data_dir(),
                        &vault,
                        &JournalEntry::Unhold {
                            names: Some(names.to_vec()),
                        },
                    )?;
                    Ok(())
                },
            )?;
            let any_stored = outcomes
                .iter()
                .any(|outcome| matches!(outcome, Ok(PutOutcome::Stored(_))));
            if !any_stored {
                store.remove_pack(&vault, &pack_id)?;
            }
            Ok(outcomes)
        })();
        if result.is_err() {
            let _ = store.remove_pack(&vault, &pack_id);
        }
        result
    })
    .await?;
    #[cfg(feature = "test-harness")]
    for _ in 0..outcomes.len() {
        shared.store().knobs().frame_done();
    }
    Ok(outcomes)
}

async fn handle_fetch(
    shared: &Handle,
    cable: &Cable,
    vault: VaultId,
    token: Option<Token>,
    names: Vec<Name>,
    send: &mut SendStream,
) {
    let token = match require_token(token) {
        Ok(token) => token,
        Err(fault) => {
            let _ = write_response_header(send, cable, &fault_response(&fault, shared.now())).await;
            return;
        }
    };
    let worker = Arc::clone(shared);
    let planned = blocking(shared, move |gateway| {
        let plan = gateway.fetch(&vault, &token, &names)?;
        let store = worker.store();
        let mut handles: BTreeMap<PackId, Option<(Arc<std::fs::File>, u64)>> = BTreeMap::new();
        let mut entries = Vec::with_capacity(plan.len());
        for record in plan {
            let Some((_, loc)) = gateway.state.object_with_location(&vault, &record.name)? else {
                continue;
            };
            let slot = match handles.entry(loc.pack_id) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let opened = match std::fs::File::open(store.pack_path(&vault, &loc.pack_id)) {
                        Ok(file) => {
                            let len = file
                                .metadata()
                                .map_err(|error| StoreFault::new(error.to_string()))?
                                .len();
                            Some((Arc::new(file), len))
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                        Err(error) => return Err(StoreFault::new(error.to_string()).into()),
                    };
                    entry.insert(opened)
                }
            };
            if let Some((file, len)) = slot.as_ref()
                && loc
                    .pack_offset
                    .checked_add(record.size)
                    .is_some_and(|end| *len >= end)
            {
                entries.push((record, Arc::clone(file), loc.pack_offset));
            }
        }
        Ok(entries)
    })
    .await;
    let entries = match planned {
        Ok(entries) => entries,
        Err(fault) => {
            let _ = write_response_header(send, cable, &fault_response(&fault, shared.now())).await;
            return;
        }
    };
    let total_bytes: u64 = entries
        .iter()
        .map(|(record, _, _)| HEADER_LEN as u64 + record.size)
        .sum();
    if write_response_header(send, cable, &RpcResponse::FetchStream { total_bytes })
        .await
        .is_err()
    {
        return;
    }
    for (record, file, pack_offset) in entries {
        let header = frame_header(&record.name, &record.digest, record.size);
        if write_cabled(send, cable, &header).await.is_err() {
            return;
        }
        #[cfg(feature = "test-harness")]
        {
            shared.store().knobs().note_get(record.name.as_bytes());
            if let Some(delay) = shared.store().knobs().read_delay(record.size) {
                tokio::time::sleep(delay).await;
            }
        }
        if record.size > 0
            && stream_slice(send, cable, file, pack_offset, record.size)
                .await
                .is_err()
        {
            return;
        }
    }
}

async fn handle_delete(
    shared: &Handle,
    vault: VaultId,
    token: Option<Token>,
    request: DeleteRequest,
) -> RpcResponse {
    let token = match require_token(token) {
        Ok(token) => token,
        Err(fault) => return fault_response(&fault, shared.now()),
    };
    let now = shared.now();
    let worker = Arc::clone(shared);
    let outcome = blocking(shared, move |gateway| {
        let mut damaged_packs: BTreeMap<Name, PackId> = BTreeMap::new();
        if request.names.len() <= MAX_NAMES {
            for name in &request.names {
                if let Some((record, loc)) = gateway.state.object_with_location(&vault, name)?
                    && record.damaged_at_ms.is_some()
                {
                    damaged_packs.insert(*name, loc.pack_id);
                }
            }
        }
        let deleted = gateway.delete(&vault, &token, &request, now, |_name| Ok(()))?;
        if !deleted.deleted.is_empty() {
            recovery::append_journal(
                worker.data_dir(),
                &vault,
                &JournalEntry::Hold {
                    names: deleted.deleted.clone(),
                    held_at_ms: now,
                    purge_after_ms: now.saturating_add(crate::rules::limits::GRACE_MS),
                },
            )?;
        }
        let mut candidate_packs = BTreeSet::new();
        for freed_name in &deleted.freed {
            if let Some(pack_id) = damaged_packs.get(freed_name) {
                candidate_packs.insert(*pack_id);
            }
        }
        for pack_id in candidate_packs {
            if !gateway.state.pack_has_objects(&vault, &pack_id)? {
                worker.store().remove_pack(&vault, &pack_id)?;
            }
        }
        Ok(deleted)
    })
    .await;
    ok_response(shared, outcome)
}

async fn handle_check(
    shared: &Handle,
    vault: VaultId,
    token: Option<Token>,
    request: CheckRequest,
) -> RpcResponse {
    let token = match require_token(token) {
        Ok(token) => token,
        Err(fault) => return fault_response(&fault, shared.now()),
    };
    let now = shared.now();
    let worker = Arc::clone(shared);
    let outcome = blocking(shared, move |gateway| {
        let target = gateway.state.object_with_location(&vault, &request.name)?;
        gateway.check(&vault, &token, &request, now, |_name| {
            let Some((record, loc)) = target else {
                return Ok(None);
            };
            worker
                .store()
                .read_slice_digest(&vault, loc, record.size)
                .map_err(|error| StoreFault::new(error.to_string()).into())
        })
    })
    .await;
    ok_response(shared, outcome)
}

async fn handle_undo(
    shared: &Handle,
    vault: VaultId,
    token: Option<Token>,
    request: UndoRequest,
) -> RpcResponse {
    let token = match require_token(token) {
        Ok(token) => token,
        Err(fault) => return fault_response(&fault, shared.now()),
    };
    let data_dir = shared.data_dir().to_path_buf();
    let names = request.names.clone();
    let outcome = blocking(shared, move |gateway| {
        gateway.undo_journaled(&vault, &token, &request, || {
            recovery::append_journal(&data_dir, &vault, &JournalEntry::Unhold { names })?;
            Ok(())
        })
    })
    .await;
    ok_response(shared, outcome)
}
