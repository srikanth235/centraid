use crate::common;

use centraid_media::sealed::{MAX_OBJECT_BYTES, PlaintextHash};
use centraid_vault::backup::content::{ChunkHashes, MemoryBudget, RUST_PIPELINE_BYTES};
use common::*;

static MEMORY_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn an_unknown_size_original_uses_a_small_hash_window_beside_records_work() {
    let _serial = MEMORY_TEST.lock().unwrap();
    let dir = tempfile::tempdir().expect("phone");
    let handle = phone(dir.path());
    let other_work = MemoryBudget::acquire(RUST_PIPELINE_BYTES - MAX_OBJECT_BYTES - 128 * 1024)
        .expect("other phone work");
    let bytes = bytes_of("unknown original", 128 * 1024);
    let begin = library("image/jpeg", "unknown-size", &bytes, false);
    assert_eq!(begin.byte_size, 0);
    let staged = stage(&handle, begin, &bytes);
    assert_eq!(staged.content_hash, PlaintextHash::of(&bytes).to_hex());
    assert_eq!(staged.byte_size, bytes.len() as u64);
    drop(other_work);
    assert!(
        MemoryBudget::try_acquire(RUST_PIPELINE_BYTES)
            .expect("all reservations released")
            .is_some()
    );
}

#[test]
fn growing_a_hash_window_accounts_for_both_allocations_and_releases_them() {
    let _serial = MEMORY_TEST.lock().unwrap();
    let hash = PlaintextHash::of(b"an original chunk");
    let old_bytes = 128 * std::mem::size_of::<PlaintextHash>();
    let new_bytes = 256 * std::mem::size_of::<PlaintextHash>();
    let mut hashes =
        ChunkHashes::new(vec![hash; 128], MemoryBudget::acquire(old_bytes).unwrap()).unwrap();
    let other_work =
        MemoryBudget::acquire(RUST_PIPELINE_BYTES - old_bytes - new_bytes + 1).unwrap();
    assert!(hashes.grow_to(256).is_err());
    assert_eq!(hashes.values(), &[hash; 128]);
    drop(other_work);
    hashes.grow_to(256).unwrap();
    hashes.push(hash).unwrap();
    assert_eq!(hashes.len(), 129);
    assert_eq!(hashes.bytes(), new_bytes);
    assert!(MemoryBudget::peak_bytes().unwrap() <= RUST_PIPELINE_BYTES);
    drop(hashes);
    assert!(
        MemoryBudget::try_acquire(RUST_PIPELINE_BYTES)
            .unwrap()
            .is_some()
    );
}
