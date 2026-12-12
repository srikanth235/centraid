use crate::common;

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_media::sealed::Class;
use common::*;

fn originals_backed_up(handle: &Handle) -> bool {
    status(handle)
        .classes
        .iter()
        .any(|row| row.class == wire::BackupClass::Originals as i32 && row.backed_up)
}

/// **A READ-BACK THAT FINDS A ROTTED CHUNK WITHDRAWS THE CLAIM** (E10): the pass samples what the
/// gateway is said to hold, and the one after it sends the chunk again.
#[test]
fn a_pass_reads_back_a_sample_and_finds_a_chunk_a_gateway_damaged() {
    let _guard = backup_memory_lock();
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &gateway);
    let held: Vec<_> = (0..3)
        .map(|index| {
            let bytes = bytes_of(&format!("a photograph {index}"), 40_000);
            let staged = stage(&phone, owned("image/heic", &bytes), &bytes);
            add_asset(&phone, &staged, "photo");
            bytes
        })
        .collect();
    drain(&phone, at_home());
    // The first pass of a gateway does not read back until it is whole; this one is.
    let chunk = chunk_of(&held[2], 0, Class::Originals);
    gateway
        .spawned
        .corrupt(&vault_id(), &chunk)
        .expect("a bit flips");

    let gateway_id = state(phone.path())
        .paired_gateway()
        .expect("ledger")
        .expect("paired gateway")
        .gateway_id
        .clone();
    state(phone.path())
        .set_readback_ms(&gateway_id, 0)
        .expect("the next background sample is due");
    drain(&phone, quietly());
    assert!(
        !originals_backed_up(&phone),
        "the read-back found it and withdrew the claim"
    );
    let mended = drain(&phone, quietly());
    assert_eq!(mended.stopped, wire::DrainStop::Empty as i32, "{mended:?}");
    assert!(originals_backed_up(&phone));
    let wire::response::Kind::CheckBackup(check) = ask(
        &phone,
        wire::request::Kind::CheckBackup(wire::CheckBackupRequest {
            rule: wire::TransferRule::WifiOnly as i32,
            ..Default::default()
        }),
    ) else {
        panic!("check result");
    };
    assert_eq!(
        check.devices[0].verdict,
        wire::device_check::Verdict::Opens as i32
    );
}
