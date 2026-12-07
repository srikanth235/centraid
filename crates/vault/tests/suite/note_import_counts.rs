//! Import reports count each owner-keyed asset exactly once, even when multiple note files
//! share a stem and one asset directory.

use crate::common;

use common::world::World;
use serde_json::json;

#[test]
fn repeated_note_owner_key_counts_shared_assets_once() {
    let world = World {
        scratch: common::Scratch::founded_with_blobs("note-import-counts").expect("a vault"),
        registry: centraid_vault::commands::Registry::with_system_commands().expect("registry"),
    };
    let hash = world
        .vault()
        .blobs()
        .expect("blobs")
        .put(b"asset bytes")
        .expect("stored asset");
    let files = json!([
        { "path": "Note.md", "text": "First note body" },
        { "path": "Note.txt", "text": "Second note body" },
        { "path": "Note.assets/picture.png", "blob": hash, "media_type": "image/png" }
    ]);

    let preview = world.ok("note.import", json!({ "files": files, "dry_run": true }));
    assert_eq!(preview["notes"], json!(2));
    assert_eq!(preview["assets"], json!(1));
    assert_eq!(preview["ignored"], json!(0));
    assert_eq!(
        world.one::<i64>("SELECT COUNT(*) FROM note", &[]),
        0,
        "preview writes nothing"
    );

    let imported = world.ok("note.import", json!({ "files": files }));
    assert_eq!(imported["notes"], json!(2));
    assert_eq!(imported["assets"], json!(1));
    assert_eq!(imported["ignored"], json!(0));
    assert_eq!(world.one::<i64>("SELECT COUNT(*) FROM note_asset", &[]), 1);
}
