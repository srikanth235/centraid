use std::collections::BTreeSet;

use centraid_media::sealed::PlaintextHash;
use centraid_vault::backup::state::{DeviceState, LocalBytes, LocalSource};

#[test]
fn native_item_roles_versions_and_prefix_neighbors_remain_distinct() {
    let dir = tempfile::tempdir().expect("directory");
    let state = DeviceState::open(dir.path().join("state.db")).expect("state");
    for (seed, reference, edited) in [
        (1, "asset", false),
        (2, "asset#still", false),
        (3, "asset#motion", false),
        (4, "asset#still", true),
        (5, "assetsibling", false),
    ] {
        state
            .put_local(&LocalBytes {
                hash: PlaintextHash::from_bytes([seed; 32]),
                source: LocalSource::Os,
                os_ref: Some(reference.to_owned()),
                edited,
            })
            .expect("locator");
    }
    state
        .put_local(&LocalBytes {
            hash: PlaintextHash::from_bytes([6; 32]),
            source: LocalSource::Store,
            os_ref: None,
            edited: false,
        })
        .expect("local bytes");
    let hashes: BTreeSet<_> = state
        .local_os_item("asset")
        .expect("paired item")
        .into_iter()
        .map(|local| local.hash)
        .collect();
    assert_eq!(
        hashes,
        (1..=4)
            .map(|seed| PlaintextHash::from_bytes([seed; 32]))
            .collect()
    );
    let latest = state
        .latest_local_for_ref("asset#still")
        .expect("lookup")
        .expect("still");
    assert_eq!(latest.hash, PlaintextHash::from_bytes([4; 32]));
    assert!(latest.edited);
    assert!(
        state
            .latest_local_for_ref("missing")
            .expect("lookup")
            .is_none()
    );
    let first = state.os_refs_after("", 2).expect("first page");
    assert_eq!(first, ["asset", "asset#motion"]);
    let next = state
        .os_refs_after(first.last().expect("cursor"), 2)
        .expect("second page");
    assert_eq!(next, ["asset#still", "assetsibling"]);
    assert!(
        state
            .os_refs_after(next.last().expect("cursor"), 2)
            .expect("last page")
            .is_empty()
    );
    assert!(state.os_refs_after("", 0).expect("empty page").is_empty());
}
