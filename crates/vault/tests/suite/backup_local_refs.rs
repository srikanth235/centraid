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

#[test]
fn release_pages_keep_all_versions_and_companions_in_one_checked_item() {
    let dir = tempfile::tempdir().expect("directory");
    let state = DeviceState::open(dir.path().join("state.db")).expect("state");
    let mut checked = Vec::new();
    for (seed, reference, edited) in [
        (1, "ABC-123", false),
        (2, "ABC-123#pairedVideo", false),
        (3, "ABC-123!", false),
        (4, "asset#still", false),
        (5, "asset#still", true),
        (6, "content://media/external/images/media/42", false),
        (7, "photo#still", false),
        (8, "photo#motion", false),
    ] {
        let hash = PlaintextHash::from_bytes([seed; 32]);
        state
            .put_local(&LocalBytes {
                hash,
                source: LocalSource::Os,
                os_ref: Some(reference.to_owned()),
                edited,
            })
            .expect("locator");
        if seed != 2 {
            checked.push(hash);
        }
    }
    state.record_checked_blobs(&checked).expect("partial check");
    assert_eq!(
        state.checked_os_items_after("", 10).unwrap(),
        [
            "ABC-123!",
            "content://media/external/images/media/42",
            "photo"
        ]
    );
    state
        .record_checked_blobs(&[PlaintextHash::from_bytes([2; 32])])
        .unwrap();
    assert_eq!(
        state.checked_os_items_after("", 2).unwrap(),
        ["ABC-123", "ABC-123!"]
    );
    assert_eq!(
        state.checked_os_items_after("ABC-123!", 2).unwrap(),
        ["content://media/external/images/media/42", "photo"]
    );
    assert!(state.checked_os_items_after("photo", 2).unwrap().is_empty());
    assert!(state.checked_os_items_after("", 0).unwrap().is_empty());
}
