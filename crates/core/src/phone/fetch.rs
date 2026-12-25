use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

use centraid_api_proto::core_v1 as wire;
use centraid_blobs::{ByteStore, ContentHash};
use centraid_media::sealed::{self, BackupKeys, Name, PlaintextHash};
use centraid_vault::backup::content::{MemoryBudget, SEAL_RESERVATION_BYTES};
use centraid_vault::backup::state::{
    BlobRow, DeviceState, EXCLUDED_UNASKED_PAGE, LocalBytes, LocalSource,
};
use centraid_vault::backup::store::{Store, StoreError};

use super::link::GatewayStore;
use super::{Keyring, hash_of, plane_error, store_error};
use crate::error::{CoreError, Result};
use crate::handle::HandleState as Handle;

pub(crate) enum Assembled {
    Landed(PathBuf),
    Missing,
    Unreachable,
    Untrusted,
    Damaged,
}

enum ObjectRead {
    Found(Vec<u8>),
    Stopped(Assembled),
}

fn object_from(store: &dyn Store, name: &Name) -> Result<ObjectRead> {
    Ok(match store.get_owned(name) {
        Ok(object) => ObjectRead::Found(object),
        Err(StoreError::Missing(_)) => ObjectRead::Stopped(Assembled::Missing),
        Err(StoreError::Untrusted(_)) => ObjectRead::Stopped(Assembled::Untrusted),
        Err(StoreError::Damaged(_)) => ObjectRead::Stopped(Assembled::Damaged),
        Err(error @ StoreError::Moved { .. }) => return Err(store_error(error)),
        Err(StoreError::Io(error)) if error.kind() == std::io::ErrorKind::Interrupted => {
            return Err(store_error(StoreError::Io(error)));
        }
        Err(_) => ObjectRead::Stopped(Assembled::Unreachable),
    })
}

pub(crate) fn assemble_into(
    store: &dyn Store,
    keys: &BackupKeys,
    hash: &PlaintextHash,
    size: u64,
    bytes: &ByteStore,
) -> Result<Assembled> {
    let mut hash_memory = MemoryBudget::acquire(if size > sealed::CHUNK_BYTES as u64 {
        SEAL_RESERVATION_BYTES
    } else {
        std::mem::size_of::<PlaintextHash>()
    })
    .map_err(plane_error)?;
    let hashes = if size <= sealed::CHUNK_BYTES as u64 {
        vec![*hash]
    } else {
        let object = match object_from(store, &sealed::manifest_name(keys, hash))? {
            ObjectRead::Found(object) => object,
            ObjectRead::Stopped(outcome) => return Ok(outcome),
        };
        match sealed::open_blob_manifest_owned(keys, hash, size, object) {
            Ok(manifest) => manifest.chunk_hashes,
            Err(_) => return Ok(Assembled::Damaged),
        }
    };
    hash_memory
        .resize(hashes.capacity() * std::mem::size_of::<PlaintextHash>())
        .map_err(plane_error)?;
    let content_hash = ContentHash::from_bytes(*hash.as_bytes());
    let path = bytes
        .recovery_path(content_hash)
        .map_err(|error| CoreError::Invariant {
            context: format!("opening original recovery: {error}"),
        })?;
    let io_error = |error: std::io::Error| plane_error(error.into());
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)
        .map_err(io_error)?;
    let mut offset = 0_u64;
    for chunk_hash in &hashes {
        let _chunk_memory = MemoryBudget::acquire(sealed::MAX_OBJECT_BYTES).map_err(plane_error)?;
        let expected_size = (size - offset).min(sealed::CHUNK_BYTES as u64);
        file.seek(SeekFrom::Start(offset)).map_err(io_error)?;
        let mut cached = Vec::with_capacity(expected_size as usize);
        (&mut file)
            .take(expected_size)
            .read_to_end(&mut cached)
            .map_err(io_error)?;
        if expected_size > 0
            && cached.len() as u64 == expected_size
            && PlaintextHash::of(&cached) == *chunk_hash
        {
            offset += expected_size;
            continue;
        }
        drop(cached);
        let object = match object_from(store, &sealed::chunk_name(keys, chunk_hash))? {
            ObjectRead::Found(object) => object,
            ObjectRead::Stopped(outcome) => return Ok(outcome),
        };
        let plain = match sealed::open_blob_chunk_owned(keys, chunk_hash, object) {
            Ok(plain) if plain.len() as u64 == expected_size => plain,
            _ => return Ok(Assembled::Damaged),
        };
        file.seek(SeekFrom::Start(offset)).map_err(io_error)?;
        file.write_all(&plain).map_err(io_error)?;
        file.sync_data().map_err(io_error)?;
        offset += expected_size;
    }
    if offset != size {
        return Ok(Assembled::Damaged);
    }
    file.set_len(size).map_err(io_error)?;
    file.sync_all().map_err(io_error)?;
    drop(file);
    match bytes.finish_recovery(content_hash) {
        Ok(stored) => Ok(Assembled::Landed(stored.path)),
        Err(centraid_blobs::StoreError::Corrupt { .. }) => Ok(Assembled::Damaged),
        Err(error) => Err(CoreError::Invariant {
            context: format!("keeping restored original: {error}"),
        }),
    }
}

pub fn fetch_original(
    handle: &Handle,
    keyring: &Keyring,
    request: &wire::FetchOriginalRequest,
    runtime: &tokio::runtime::Handle,
) -> Result<wire::FetchOriginalResponse> {
    fetch_original_cancellable(handle, keyring, request, runtime, None)
}

pub(crate) fn fetch_original_cancellable(
    handle: &Handle,
    keyring: &Keyring,
    request: &wire::FetchOriginalRequest,
    runtime: &tokio::runtime::Handle,
    cancellation: Option<crate::handle::Cancellation>,
) -> Result<wire::FetchOriginalResponse> {
    if let Some(stop) = &cancellation {
        stop.check()?;
    }
    let hash = hash_of(&request.content_hash)?;
    let door = handle.bytes().ok_or_else(|| CoreError::Unavailable {
        reason: "this core has no content store".to_owned(),
    })?;
    let bytes = door.store();
    let answer = |outcome: wire::FetchOutcome, path: Option<PathBuf>| wire::FetchOriginalResponse {
        outcome: outcome as i32,
        path: path
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default(),
    };
    if let Some(path) = bytes
        .path_of(ContentHash::from_bytes(*hash.as_bytes()))
        .map_err(|error| CoreError::Invariant {
            context: format!("the content store: {error}"),
        })?
    {
        return Ok(answer(wire::FetchOutcome::AlreadyHeld, Some(path)));
    }
    let ledger = handle.plane().state()?;
    if ledger
        .local(&hash)
        .map_err(plane_error)?
        .is_some_and(|local| local.source == LocalSource::Os)
    {
        return Ok(answer(wire::FetchOutcome::AlreadyHeld, None));
    }
    let row = ledger
        .blob_row(&hash)
        .map_err(plane_error)?
        .ok_or_else(|| CoreError::InvalidRequest {
            detail: "this vault names no content with that hash".to_owned(),
        })?;
    let Some(destination) = ledger.paired_gateway().map_err(plane_error)? else {
        return Ok(answer(wire::FetchOutcome::NotInBackup, None));
    };
    let tokens = handle.plane().tokens();
    let Some(token) = tokens.get(&destination.gateway_id) else {
        return Ok(answer(wire::FetchOutcome::Unreachable, None));
    };
    let mut store = GatewayStore::for_gateway(
        &destination,
        *token,
        keyring.vault.identity.signing(),
        runtime,
    )?;
    store.set_cancellation(cancellation);
    let assembled = assemble_into(&store, &keyring.backup, &hash, row.size, bytes);
    if assembled.is_err() {
        store.checkpoint()?;
    }
    let outcome = match assembled? {
        Assembled::Landed(path) => {
            remember_restored(&ledger, hash)?;
            announce_arrival(handle, &hash)?;
            return Ok(answer(wire::FetchOutcome::Landed, Some(path)));
        }
        Assembled::Missing => {
            ledger.mark_bytestore_missing(&hash).map_err(plane_error)?;
            wire::FetchOutcome::NotInBackup
        }
        Assembled::Untrusted => wire::FetchOutcome::Untrusted,
        Assembled::Damaged => wire::FetchOutcome::Damaged,
        Assembled::Unreachable => wire::FetchOutcome::Unreachable,
    };
    Ok(answer(outcome, None))
}

fn have_local(state: &DeviceState, bytes: &ByteStore, hash: &PlaintextHash) -> Result<bool> {
    let in_store = bytes
        .path_of(ContentHash::from_bytes(*hash.as_bytes()))
        .map_err(|error| CoreError::Invariant {
            context: format!("the content store: {error}"),
        })?
        .is_some();
    if in_store {
        remember_local(state, *hash)?;
        return Ok(true);
    }
    Ok(state
        .local(hash)
        .map_err(plane_error)?
        .is_some_and(|local| local.source == LocalSource::Os))
}

fn remember_local(state: &DeviceState, hash: PlaintextHash) -> Result<()> {
    state
        .put_local(&LocalBytes {
            hash,
            source: LocalSource::Store,
            os_ref: None,
            edited: false,
        })
        .map_err(plane_error)
}

pub(crate) fn found_again(state: &DeviceState, hash: &PlaintextHash) -> Result<()> {
    if state
        .blob_row(hash)
        .map_err(plane_error)?
        .is_some_and(|row| row.source_kind == 2)
    {
        remember_local(state, *hash)?;
    }
    Ok(())
}

fn remember_restored(state: &DeviceState, hash: PlaintextHash) -> Result<()> {
    state
        .mark_blob_confirmed(&hash, true)
        .map_err(plane_error)?;
    remember_local(state, hash)?;
    state.finish_restore_blob(&hash).map_err(plane_error)
}

fn unavailable_restore(state: &DeviceState, hash: &PlaintextHash) -> Result<()> {
    state
        .mark_blob_confirmed(hash, false)
        .map_err(plane_error)?;
    state.finish_restore_blob(hash).map_err(plane_error)
}

fn announce_arrival(handle: &Handle, hash: &PlaintextHash) -> Result<()> {
    announce_arrivals(handle, &[*hash])
}

fn announce_arrivals(handle: &Handle, hashes: &[PlaintextHash]) -> Result<()> {
    if hashes.is_empty() {
        return Ok(());
    }
    let hexes: Vec<String> = hashes.iter().map(PlaintextHash::to_hex).collect();
    let assets = handle.with_vault(|vault| {
        centraid_vault::originals::assets_for_hashes(vault, &hexes).map_err(CoreError::from)
    })?;
    crate::events::ChangeFeed::new(handle.events()).blobs_arrived(&assets);
    Ok(())
}

fn store_plain(bytes: &ByteStore, hash: &PlaintextHash, plain: &[u8]) -> Result<bool> {
    if PlaintextHash::of(plain) != *hash {
        return Ok(false);
    }
    let mut writer = bytes.writer().map_err(|error| CoreError::Invariant {
        context: format!("opening fetched content: {error}"),
    })?;
    writer.write(plain).map_err(|error| CoreError::Invariant {
        context: format!("writing fetched content: {error}"),
    })?;
    let stored = writer.finish().map_err(|error| CoreError::Invariant {
        context: format!("keeping fetched content: {error}"),
    })?;
    Ok(stored.hash.as_bytes() == hash.as_bytes())
}

struct PreviewFetch {
    landed: Vec<PlaintextHash>,
    interrupted: bool,
}

fn fetch_previews(
    store: &dyn Store,
    keys: &BackupKeys,
    state: &DeviceState,
    bytes: &ByteStore,
    batch: &[&BlobRow],
    cancellation: &Option<crate::handle::Cancellation>,
) -> Result<PreviewFetch> {
    let _memory = MemoryBudget::acquire(SEAL_RESERVATION_BYTES).map_err(plane_error)?;
    let mut by_name = BTreeMap::new();
    for row in batch {
        by_name.insert(sealed::chunk_name(keys, &row.hash), *row);
    }
    let names: Vec<_> = by_name.keys().copied().collect();
    let mut landed = Vec::new();
    let mut failure = None;
    let response = store.get_many(&names, &mut |name, object| {
        let Some(row) = by_name.remove(name) else {
            return Err(std::io::Error::other("unasked preview"));
        };
        let keep = (|| -> Result<bool> {
            let plain = match sealed::open_blob_chunk(keys, &row.hash, object) {
                Ok(plain) if plain.len() as u64 == row.size => plain,
                _ => {
                    unavailable_restore(state, &row.hash)?;
                    return Ok(false);
                }
            };
            let stored = store_plain(bytes, &row.hash, &plain)?;
            if stored {
                remember_restored(state, row.hash)?;
            } else {
                unavailable_restore(state, &row.hash)?;
            }
            Ok(stored)
        })();
        match keep {
            Ok(true) => landed.push(row.hash),
            Ok(false) => {}
            Err(error) => {
                failure = Some(error);
                return Err(std::io::Error::other("keeping preview failed"));
            }
        }
        Ok(())
    });
    if let Some(error) = failure {
        return Err(error);
    }
    if let Some(stop) = cancellation {
        stop.check()?;
    }
    drop(_memory);
    match response {
        Ok(_) => {
            for row in by_name.into_values() {
                unavailable_restore(state, &row.hash)?;
            }
        }
        Err(error @ StoreError::Moved { .. }) => return Err(store_error(error)),
        Err(StoreError::Damaged(_) | StoreError::Missing(_)) => {
            for row in by_name.into_values() {
                if let Some(stop) = cancellation {
                    stop.check()?;
                }
                match assemble_into(store, keys, &row.hash, row.size, bytes)? {
                    Assembled::Landed(_) => {
                        remember_restored(state, row.hash)?;
                        landed.push(row.hash);
                    }
                    Assembled::Missing | Assembled::Damaged => {
                        unavailable_restore(state, &row.hash)?;
                    }
                    Assembled::Unreachable | Assembled::Untrusted => {
                        return Ok(PreviewFetch {
                            landed,
                            interrupted: true,
                        });
                    }
                }
            }
        }
        Err(_) => {
            return Ok(PreviewFetch {
                landed,
                interrupted: true,
            });
        }
    }
    Ok(PreviewFetch {
        landed,
        interrupted: false,
    })
}

pub(crate) fn bring_originals(
    handle: &Handle,
    keyring: &Keyring,
    runtime: &tokio::runtime::Handle,
    cancellation: Option<crate::handle::Cancellation>,
    admits: &dyn Fn(bool) -> bool,
    out_of_time: &dyn Fn() -> bool,
    limit: usize,
) -> Result<bool> {
    let plane = handle.plane();
    let Some(door) = handle.bytes() else {
        return Ok(false);
    };
    let bytes = door.store();
    let state = plane.state()?;
    let photos = admits(false);
    let videos = admits(true);
    let batch = |limit| {
        state
            .eligible_restore_blobs(photos, videos, limit)
            .map_err(plane_error)
    };
    let page = batch(u32::try_from(limit).unwrap_or(500))?;
    if page.is_empty() {
        return Ok(false);
    }
    let Some(gateway) = state.paired_gateway().map_err(plane_error)? else {
        return Ok(false);
    };
    let tokens = plane.tokens();
    let Some(token) = tokens.get(&gateway.gateway_id) else {
        return Ok(false);
    };
    let mut store =
        GatewayStore::for_gateway(&gateway, *token, keyring.vault.identity.signing(), runtime)?;
    store.set_cancellation(cancellation.clone());
    let mut advanced = false;
    let mut interrupted = false;
    let mut previews = Vec::new();
    let mut preview_bytes = 0_u64;
    for row in &page {
        if let Some(stop) = &cancellation {
            stop.check()?;
        }
        if out_of_time() {
            break;
        }
        if !(previews.is_empty() || row.tier == 0 && row.size <= sealed::CHUNK_BYTES as u64) {
            let fetched = fetch_previews(
                &store,
                &keyring.backup,
                &state,
                bytes,
                &previews,
                &cancellation,
            )?;
            announce_arrivals(handle, &fetched.landed)?;
            advanced |= !fetched.landed.is_empty() || !fetched.interrupted;
            previews.clear();
            preview_bytes = 0;
            if fetched.interrupted {
                interrupted = true;
                break;
            }
        }
        if have_local(&state, bytes, &row.hash)? {
            state.finish_restore_blob(&row.hash).map_err(plane_error)?;
            advanced = true;
            continue;
        }
        if row.tier == 0 && row.size <= sealed::CHUNK_BYTES as u64 {
            if !previews.is_empty()
                && (previews.len() >= 32 || preview_bytes + row.size > 8 * 1024 * 1024)
            {
                let fetched = fetch_previews(
                    &store,
                    &keyring.backup,
                    &state,
                    bytes,
                    &previews,
                    &cancellation,
                )?;
                announce_arrivals(handle, &fetched.landed)?;
                advanced |= !fetched.landed.is_empty() || !fetched.interrupted;
                previews.clear();
                preview_bytes = 0;
                if fetched.interrupted {
                    interrupted = true;
                    break;
                }
            }
            previews.push(row);
            preview_bytes += row.size;
            continue;
        }
        match assemble_into(&store, &keyring.backup, &row.hash, row.size, bytes)? {
            Assembled::Landed(_) => {
                remember_restored(&state, row.hash)?;
                announce_arrival(handle, &row.hash)?;
                advanced = true;
            }
            Assembled::Missing | Assembled::Damaged => {
                unavailable_restore(&state, &row.hash)?;
                advanced = true;
            }
            Assembled::Unreachable | Assembled::Untrusted => {
                interrupted = true;
                break;
            }
        }
    }
    if !previews.is_empty() && !out_of_time() {
        let fetched = fetch_previews(
            &store,
            &keyring.backup,
            &state,
            bytes,
            &previews,
            &cancellation,
        )?;
        announce_arrivals(handle, &fetched.landed)?;
        advanced |= !fetched.landed.is_empty() || !fetched.interrupted;
        interrupted |= fetched.interrupted;
    }
    Ok(advanced && !interrupted && !batch(1)?.is_empty())
}

pub(crate) fn ask_about_excluded(
    handle: &Handle,
    keyring: &Keyring,
    state: &DeviceState,
    runtime: &tokio::runtime::Handle,
    cancellation: Option<crate::handle::Cancellation>,
) -> Result<bool> {
    let unasked = state.excluded_unasked().map_err(plane_error)?;
    if unasked.is_empty() {
        return Ok(false);
    }
    let Some(gateway) = state.paired_gateway().map_err(plane_error)? else {
        return Ok(false);
    };
    let tokens = handle.plane().tokens();
    let Some(token) = tokens.get(&gateway.gateway_id) else {
        return Ok(false);
    };
    let mut store =
        GatewayStore::for_gateway(&gateway, *token, keyring.vault.identity.signing(), runtime)?;
    store.set_cancellation(cancellation);
    let name = |hash: &PlaintextHash, size: u64| {
        if size <= sealed::CHUNK_BYTES as u64 {
            sealed::chunk_name(&keyring.backup, hash)
        } else {
            sealed::manifest_name(&keyring.backup, hash)
        }
    };
    let names: Vec<_> = unasked
        .iter()
        .map(|(hash, size)| name(hash, *size))
        .collect();
    let missing = match centraid_vault::backup::store::missing(&store, &names) {
        Ok(missing) => missing,
        Err(error @ StoreError::Moved { .. }) => return Err(store_error(error)),
        Err(_) => return Ok(false),
    };
    for ((hash, _), name) in unasked.iter().zip(&names) {
        state
            .note_excluded_asked(hash, !missing.contains(name))
            .map_err(plane_error)?;
    }
    Ok(unasked.len() == EXCLUDED_UNASKED_PAGE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use centraid_vault::backup::store::{MemoryStore, Outgoing};

    fn chunks(keys: &BackupKeys, plain: &[u8]) -> (u64, Vec<Outgoing>) {
        let mut frames = Vec::new();
        let mut hashes = Vec::new();
        for chunk in plain.chunks(sealed::CHUNK_BYTES) {
            let sealed = sealed::seal_blob_chunk(keys, chunk).expect("seals");
            hashes.push(PlaintextHash::of(chunk));
            frames.push(Outgoing::of(sealed.name, sealed.object));
        }
        if plain.len() > sealed::CHUNK_BYTES {
            let manifest = sealed::BlobManifest {
                blob_hash: PlaintextHash::of(plain),
                total_size: plain.len() as u64,
                chunk_hashes: hashes,
            };
            let object = sealed::seal_blob_manifest(keys, &manifest).expect("manifest");
            frames.push(Outgoing::of(object.name, object.object));
        }
        (plain.len() as u64, frames)
    }

    #[test]
    fn a_file_lands_only_whole_and_a_refused_one_leaves_nothing() {
        let dir = tempfile::tempdir().expect("a directory");
        let bytes = ByteStore::open(dir.path().join("bytes")).expect("a byte store");
        let keys = centraid_vault::backup::naming::keys_from_root(&[7; 32], &[42; 32]);
        let plain: Vec<u8> = (0..sealed::CHUNK_BYTES + 1000)
            .map(|n| (n % 251) as u8)
            .collect();
        let h = PlaintextHash::of(&plain);
        let (size, frames) = chunks(&keys, &plain);
        let store = MemoryStore::new("gw");
        store.bundle(&frames).expect("stores");
        match assemble_into(&store, &keys, &h, size, &bytes).expect("assembles") {
            Assembled::Landed(path) => assert_eq!(std::fs::read(path).expect("reads"), plain),
            _ => panic!("a whole file lands"),
        }
        let other = MemoryStore::new("empty");
        let again = ByteStore::open(dir.path().join("again")).expect("a byte store");
        assert!(matches!(
            assemble_into(&other, &keys, &h, size, &again).expect("assembles"),
            Assembled::Missing
        ));
        assert!(again.hashes().expect("hashes").is_empty());
        let wrong = PlaintextHash::of(b"another file");
        let manifest = sealed::BlobManifest {
            blob_hash: wrong,
            total_size: size,
            chunk_hashes: plain
                .chunks(sealed::CHUNK_BYTES)
                .map(PlaintextHash::of)
                .collect(),
        };
        let object =
            sealed::seal_blob_manifest(&keys, &manifest).expect("malformed whole-file claim");
        store
            .bundle(&[Outgoing::of(object.name, object.object)])
            .expect("stores malformed whole-file claim");
        assert!(matches!(
            assemble_into(&store, &keys, &wrong, size, &again).expect("assembles"),
            Assembled::Damaged
        ));
        assert!(again.hashes().expect("hashes").is_empty());
    }

    #[test]
    fn verified_media_chunks_resume_after_restart_without_fetching_the_prefix() {
        let keys = centraid_vault::backup::naming::keys_from_root(&[8; 32], &[42; 32]);
        let plain: Vec<u8> = (0..sealed::CHUNK_BYTES + 1000)
            .map(|n| (n % 239) as u8)
            .collect();
        let hash = PlaintextHash::of(&plain);
        let (size, frames) = chunks(&keys, &plain);
        let first = MemoryStore::new("first-chunk");
        first
            .bundle(&[frames[0].clone(), frames[2].clone()])
            .expect("first chunk and manifest");
        let second = MemoryStore::new("second-chunk");
        second.bundle(&frames[1..]).expect("second chunk");
        for corrupt in [false, true] {
            let dir = tempfile::tempdir().expect("phone");
            let bytes = ByteStore::open(dir.path().join("bytes")).expect("store");
            assert!(matches!(
                assemble_into(&first, &keys, &hash, size, &bytes).expect("partial"),
                Assembled::Missing
            ));
            assert!(bytes.hashes().expect("published files").is_empty());
            if corrupt {
                let path = bytes
                    .recovery_path(ContentHash::from_bytes(*hash.as_bytes()))
                    .expect("partial path");
                let mut file = std::fs::OpenOptions::new()
                    .write(true)
                    .open(path)
                    .expect("partial");
                file.write_all(&[255]).expect("corrupt cached bytes");
            }
            drop(bytes);
            let bytes = ByteStore::open(dir.path().join("bytes")).expect("restart");
            let outcome = assemble_into(&second, &keys, &hash, size, &bytes).expect("resume");
            if corrupt {
                assert!(
                    matches!(outcome, Assembled::Missing),
                    "bad local bytes must be fetched again"
                );
                first.bundle(&frames[1..]).expect("complete source");
                assert!(matches!(
                    assemble_into(&first, &keys, &hash, size, &bytes).expect("repair"),
                    Assembled::Landed(_)
                ));
            } else {
                assert!(
                    matches!(outcome, Assembled::Landed(_)),
                    "the second gateway has no first chunk, so resume must reuse verified local bytes"
                );
            }
            assert_eq!(
                bytes
                    .read(ContentHash::from_bytes(*hash.as_bytes()))
                    .expect("whole original"),
                plain
            );
        }
    }

    #[test]
    fn an_empty_original_still_requires_its_authenticated_gateway_object() {
        let dir = tempfile::tempdir().expect("phone");
        let bytes = ByteStore::open(dir.path().join("bytes")).expect("store");
        let keys = BackupKeys::from_root(&[8; 32], &[42; 32]);
        let hash = PlaintextHash::of(&[]);
        let store = MemoryStore::new("gateway");
        assert!(matches!(
            assemble_into(&store, &keys, &hash, 0, &bytes).expect("asks gateway"),
            Assembled::Missing
        ));
        assert!(bytes.hashes().expect("published files").is_empty());
        let object = sealed::seal_blob_chunk(&keys, &[]).expect("empty chunk");
        store
            .bundle(&[Outgoing::of(object.name, object.object)])
            .expect("holds empty chunk");
        assert!(matches!(
            assemble_into(&store, &keys, &hash, 0, &bytes).expect("checked empty file"),
            Assembled::Landed(_)
        ));
        assert_eq!(
            bytes
                .read(ContentHash::from_bytes(*hash.as_bytes()))
                .expect("published empty file"),
            Vec::<u8>::new()
        );
    }
}
