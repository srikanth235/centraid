//! Typed content URLs resolve files attached to Notes as well as Photos and Documents.

use crate::common;

use centraid_vault::blob::PictureSize;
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

fn with_pictures_kept(name: &str) -> World {
    World {
        scratch: common::Scratch::founded_with_blobs(name).expect("a vault with a content store"),
        registry: centraid_vault::commands::Registry::with_system_commands().expect("a registry"),
    }
}

fn photo_with_pictures(world: &World, original: &[u8], media_type: &str) -> (String, String) {
    let vault = world.vault();
    let store = vault.blobs().expect("a content store");
    let hash = store.put(original).expect("stored");
    world.ok(
        "blob.stage",
        json!({ "hash": hash, "size": original.len() }),
    );
    let id = world.ok(
        "photo.add",
        json!({ "blob": hash, "media_type": media_type }),
    )["id"]
        .as_str()
        .expect("photo id")
        .to_owned();
    for (variant, bytes) in [("thumb", &b"thumb"[..]), ("preview", &b"a preview"[..])] {
        let out = store.put(bytes).expect("stored");
        vault
            .stage_derivative(&centraid_vault::blob::StagedDerivative {
                hash: out,
                byte_size: bytes.len() as i64,
                media_type: "image/jpeg".to_owned(),
                variant: variant.to_owned(),
                variant_of: hash.clone(),
            })
            .expect("the derivative is staged");
    }
    (id, hash)
}

#[test]
fn a_video_is_drawn_from_the_still_kept_of_it_and_handed_on_whole() {
    let world = with_pictures_kept("video-still");
    let vault = world.vault();
    let (id, _) = photo_with_pictures(&world, b"a film", "video/mp4");
    for (size, variant) in [(PictureSize::Tile, "thumb"), (PictureSize::Full, "preview")] {
        let still = vault.picture_location(&id, size).expect("locates");
        assert_eq!(still.stand_in.as_deref(), Some(variant));
        assert_eq!(still.media_type, "image/jpeg");
        assert!(still.path.is_some() && still.embeddable);
    }
    let film = vault.content_location(&id).expect("locates");
    assert_eq!(
        (film.media_type.as_str(), film.stand_in),
        ("video/mp4", None)
    );
}

#[test]
fn a_picture_of_a_photo_whose_original_is_absent_is_its_preview_until_the_original_lands() {
    let world = with_pictures_kept("picture-stand-in");
    let vault = world.vault();
    let store = vault.blobs().expect("a content store");
    let original = b"the original photograph, many bytes";
    let (photo_id, original_hash) = photo_with_pictures(&world, original, "image/jpeg");
    assert!(store.remove(&original_hash).expect("removes"));

    let own = vault.content_location(&photo_id).expect("locates");
    assert_eq!((own.path, own.stand_in), (None, None));
    assert!(!own.absent_reason.is_empty());

    let picture = vault
        .picture_location(&photo_id, PictureSize::Full)
        .expect("locates");
    assert_eq!(picture.hash, photo_id);
    assert_eq!(picture.stand_in.as_deref(), Some("preview"));
    assert_eq!(picture.byte_size, b"a preview".len() as i64);
    assert_eq!(picture.media_type, "image/jpeg");
    assert!(picture.embeddable && picture.absent_reason.is_empty());
    assert!(
        picture
            .path
            .is_some_and(|path| std::fs::read(path).expect("reads") == b"a preview")
    );

    let tile = vault
        .picture_location(&photo_id, PictureSize::Tile)
        .expect("locates");
    assert_eq!(tile.stand_in.as_deref(), Some("thumb"));
    assert!(
        tile.path
            .is_some_and(|path| std::fs::read(path).expect("reads") == b"thumb")
    );

    store.put(original).expect("the original lands");
    let landed = vault
        .picture_location(&photo_id, PictureSize::Full)
        .expect("locates");
    assert_eq!(
        vault
            .picture_location(&photo_id, PictureSize::Tile)
            .expect("locates")
            .stand_in
            .as_deref(),
        Some("thumb"),
        "a tile draws the small picture kept for it"
    );
    assert_eq!(landed.stand_in, None);
    assert_eq!(landed.byte_size, original.len() as i64);
    assert!(
        landed
            .path
            .is_some_and(|path| std::fs::read(path).expect("reads") == original)
    );
}
