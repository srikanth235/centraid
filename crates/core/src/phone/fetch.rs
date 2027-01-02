use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

use centraid_api_proto::core_v1 as wire;
use centraid_blobs::{ByteStore, ContentBytes, ContentHash};
use centraid_media::sealed::{self, BackupKeys, Name, PlaintextHash};
use centraid_vault::backup::content::{MemoryBudget, SEAL_RESERVATION_BYTES};
use centraid_vault::backup::engine::{BUNDLE_MAX_FRAMES, BUNDLE_TARGET_BYTES};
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
    if ContentBytes::library_reference(&ledger, &hash)
        .map_err(plane_error)?
        .is_some()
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
        state.put_local(&local_copy(*hash)).map_err(plane_error)?;
        return Ok(true);
    }
    Ok(ContentBytes::library_reference(state, hash)
        .map_err(plane_error)?
        .is_some())
}

fn local_copy(hash: PlaintextHash) -> LocalBytes {
    LocalBytes {
        hash,
        source: LocalSource::Store,
        os_ref: None,
        edited: false,
    }
}

pub(crate) fn found_again(state: &DeviceState, hash: &PlaintextHash) -> Result<()> {
    if state
        .blob_row(hash)
        .map_err(plane_error)?
        .is_some_and(|row| row.source_kind == 2)
    {
        state.put_local(&local_copy(*hash)).map_err(plane_error)?;
    }
    Ok(())
}

fn remember_restored(state: &DeviceState, hash: PlaintextHash) -> Result<()> {
    state
        .transaction(|state| {
            state.mark_blob_confirmed(&hash, true)?;
            state.put_local(&local_copy(hash))?;
            state.finish_restore_blob(&hash)
        })
        .map_err(plane_error)
}

fn unavailable_restore(state: &DeviceState, hash: &PlaintextHash) -> Result<()> {
    state
        .transaction(|state| {
            state.mark_blob_confirmed(hash, false)?;
            state.finish_restore_blob(hash)
        })
        .map_err(plane_error)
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

fn can_batch(bytes: &ByteStore, row: &BlobRow) -> Result<bool> {
    if row.size > sealed::CHUNK_BYTES as u64 {
        return Ok(false);
    }
    let partial = bytes
        .recovery_path(ContentHash::from_bytes(*row.hash.as_bytes()))
        .map_err(|error| CoreError::Invariant {
            context: format!("looking for a partial file: {error}"),
        })?;
    Ok(!partial
        .try_exists()
        .map_err(|error| plane_error(error.into()))?)
}

#[derive(Default)]
struct BatchFetch {
    landed: Vec<PlaintextHash>,
    interrupted: bool,
}

fn fetch_single_chunks(
    store: &dyn Store,
    keys: &BackupKeys,
    state: &DeviceState,
    bytes: &ByteStore,
    batch: &[&BlobRow],
    cancellation: &Option<crate::handle::Cancellation>,
    out_of_time: &dyn Fn() -> bool,
) -> Result<BatchFetch> {
    let _memory = MemoryBudget::acquire(2 * sealed::MAX_OBJECT_BYTES).map_err(plane_error)?;
    let mut names = Vec::with_capacity(batch.len());
    let mut by_name = BTreeMap::new();
    for row in batch {
        let name = sealed::chunk_name(keys, &row.hash);
        names.push(name);
        by_name.insert(name, *row);
    }
    let mut landed = Vec::new();
    let mut failure = None;
    if out_of_time() {
        return Ok(BatchFetch::default());
    }
    let response = store.get_many(&names, &mut |name, object| {
        let Some(row) = by_name.remove(name) else {
            return Err(std::io::Error::other("unasked file"));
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
                return Err(std::io::Error::other("keeping fetched file failed"));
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
            for row in names.iter().filter_map(|name| by_name.get(name)) {
                if let Some(stop) = cancellation {
                    stop.check()?;
                }
                if out_of_time() {
                    break;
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
                        return Ok(BatchFetch {
                            landed,
                            interrupted: true,
                        });
                    }
                }
            }
        }
        Err(_) => {
            return Ok(BatchFetch {
                landed,
                interrupted: true,
            });
        }
    }
    Ok(BatchFetch {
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
    let mut remaining = page.iter().peekable();
    while let Some(row) = remaining.next() {
        if let Some(stop) = &cancellation {
            stop.check()?;
        }
        if out_of_time() {
            return Ok(true);
        }
        if have_local(&state, bytes, &row.hash)? {
            state.finish_restore_blob(&row.hash).map_err(plane_error)?;
            continue;
        }
        let free = plane.available_bytes(bytes.root());
        if super::status::needs_space(free, bytes, row) {
            return Ok(false);
        }
        if can_batch(bytes, row)? {
            let target = free.unwrap_or(u64::MAX).min(BUNDLE_TARGET_BYTES);
            let mut group = vec![row];
            let mut size = row.size;
            while let Some(&next) = remaining.peek() {
                if out_of_time() {
                    return Ok(true);
                }
                if next.tier != row.tier
                    || group.len() >= BUNDLE_MAX_FRAMES
                    || next.size > target.saturating_sub(size)
                    || !can_batch(bytes, next)?
                {
                    break;
                }
                if let Some(stop) = &cancellation {
                    stop.check()?;
                }
                let _ = remaining.next();
                if have_local(&state, bytes, &next.hash)? {
                    state.finish_restore_blob(&next.hash).map_err(plane_error)?;
                    continue;
                }
                group.push(next);
                size += next.size;
            }
            let fetched = fetch_single_chunks(
                &store,
                &keyring.backup,
                &state,
                bytes,
                &group,
                &cancellation,
                out_of_time,
            )?;
            announce_arrivals(handle, &fetched.landed)?;
            if fetched.interrupted {
                return Ok(false);
            }
            continue;
        }
        if out_of_time() {
            return Ok(true);
        }
        match assemble_into(&store, &keyring.backup, &row.hash, row.size, bytes)? {
            Assembled::Landed(_) => {
                remember_restored(&state, row.hash)?;
                announce_arrival(handle, &row.hash)?;
            }
            Assembled::Missing | Assembled::Damaged => {
                unavailable_restore(&state, &row.hash)?;
            }
            Assembled::Unreachable | Assembled::Untrusted => return Ok(false),
        }
    }
    Ok(!batch(1)?.is_empty())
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
    fn a_single_chunk_batch_keeps_only_verified_files_and_resumes_after_the_deadline() {
        use centraid_vault::backup::state::commits_on_this_thread;

        let dir = tempfile::tempdir().expect("phone");
        let bytes = ByteStore::open(dir.path().join("bytes")).expect("store");
        let state = DeviceState::open(dir.path().join("vault.state.db")).expect("ledger");
        let keys = centraid_vault::backup::naming::keys_from_root(&[8; 32], &[42; 32]);
        let store = MemoryStore::new("desk");
        let whole = vec![7; sealed::CHUNK_BYTES];
        let damaged = b"damaged file";
        let absent = b"absent file";
        let mut frames = Vec::new();
        for data in [whole.as_slice(), damaged, absent] {
            let hash = PlaintextHash::of(data);
            state
                .mark_blob_uploaded(&hash, data.len() as u64)
                .expect("receipt");
            if data != absent {
                let chunk = sealed::seal_blob_chunk(&keys, data).expect("chunk");
                frames.push(Outgoing::of(chunk.name, chunk.object));
            }
        }
        store.bundle(&frames).expect("uploaded");
        assert!(store.flip_bit(&frames[1].name));
        state.mark_restore_sources().expect("new phone");
        let pending = || {
            state
                .eligible_restore_blobs(true, true, 32)
                .expect("pending files")
        };
        let page = pending();
        assert_eq!(page.len(), 3);
        assert!(
            page.iter()
                .all(|row| can_batch(&bytes, row).expect("single chunk"))
        );
        let batch = page.iter().collect::<Vec<_>>();
        let fetch = |expired: bool| {
            fetch_single_chunks(&store, &keys, &state, &bytes, &batch, &None, &|| expired)
                .expect("batch")
        };
        assert!(fetch(true).landed.is_empty());
        assert_eq!(store.fetches(), 0);
        assert_eq!(pending(), page);
        let commits = commits_on_this_thread();
        let fetched = fetch(false);
        assert!(!fetched.interrupted);
        assert_eq!(fetched.landed, [PlaintextHash::of(&whole)]);
        assert_eq!(store.fetches(), 1);
        assert_eq!(commits_on_this_thread() - commits, 3);
        assert!(pending().is_empty());
        for row in page {
            let present = row.hash == PlaintextHash::of(&whole);
            assert_eq!(state.blob_confirmed(&row.hash).expect("receipt"), present);
            assert_eq!(state.local(&row.hash).expect("locator").is_some(), present);
        }
        assert_eq!(bytes.hashes().expect("files").len(), 1);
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
