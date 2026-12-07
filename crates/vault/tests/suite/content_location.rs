//! Typed content URLs resolve files attached to Notes as well as Photos and Documents.

use crate::common;

use common::world::World;
use serde_json::json;

#[test]
fn a_note_attachment_id_resolves_its_bytes_and_media_type() {
    let world = World {
        scratch: common::Scratch::founded_with_blobs("note-attachment-location")
            .expect("a vault with a content store"),
        registry: centraid_vault::commands::Registry::with_system_commands().expect("a registry"),
    };
    let note_id = world.ok(
        "note.create",
        json!({ "title": "Invoice", "body": "Attached invoice" }),
    )["id"]
        .as_str()
        .expect("note id")
        .to_owned();
    let bytes = b"%PDF-1.7\nfixture";
    let hash = world
        .vault()
        .blobs()
        .expect("a content store")
        .put(bytes)
        .expect("stored");
    let asset_id = world.ok(
        "note.asset_add",
        json!({
            "id": note_id,
            "blob": hash,
            "name": "invoice.pdf",
            "media_type": "application/pdf"
        }),
    )["asset_id"]
        .as_str()
        .expect("asset id")
        .to_owned();

    let by_asset = world
        .vault()
        .content_location(&asset_id)
        .expect("the attachment id resolves");
    assert_eq!(by_asset.hash, asset_id);
    assert_eq!(by_asset.media_type, "application/pdf");
    assert_eq!(by_asset.byte_size, bytes.len() as i64);
    assert!(by_asset.path.is_some());

    let by_hash = world
        .vault()
        .content_location(&hash)
        .expect("the bare blob hash resolves");
    assert_eq!(by_hash.hash, hash);
    assert_eq!(by_hash.media_type, "application/pdf");
    assert!(by_hash.path.is_some());
}
