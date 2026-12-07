//! A retired phone store may start filling a new home without reusing the old source links.

use crate::common;

use centraid_vault::model::Kind;
use common::follow::{FILES, Follow, hash};
use serde_json::json;

#[test]
fn a_retired_store_can_restart_at_a_new_home_without_reusing_old_sources() {
    let world = Follow::new("follow_restart_home");
    let origin = |fills: Option<&str>| {
        let mut value =
            json!({ "ref": "/Documents", "label": "Documents", "device_id": "phone-1" });
        if let Some(fills) = fills {
            value["fills"] = json!(fills);
        }
        value
    };
    let fields = json!({ "title": "scan.txt", "blob": hash('a'), "media_type": "text/plain" });
    let first = world.pass(FILES, origin(None), &[("f1", fields.clone())], true);
    let origin_id = first["origin"].as_str().expect("origin id").to_owned();
    let old_home = world.one::<String>("SELECT fills FROM origin WHERE id = ?1", &[&origin_id]);
    let old_document = world.by_title("document", "scan.txt");
    world.ok(
        "follow.stop",
        json!({ "system": "files", "ref": "/Documents" }),
    );
    world.ok("entity.trash", json!({ "id": old_home }));

    let new_home = world.container(Kind::Folder, "New Documents");
    let restarted = world.pass(FILES, origin(Some(&new_home)), &[("f1", fields)], true);
    assert_eq!(restarted["origin"], origin_id);
    assert_eq!(
        world.one::<String>("SELECT fills FROM origin WHERE id = ?1", &[&origin_id]),
        new_home
    );
    assert_eq!(
        world.count(
            "SELECT COUNT(*) FROM source WHERE origin_id = ?1",
            &[&origin_id]
        ),
        1,
        "the current source mapping is re-established"
    );
    assert!(world.trashed(&old_document), "the prior home stays trashed");
    let new_document = world.one::<String>(
        "SELECT entity_id FROM source WHERE origin_id = ?1 AND external_id = 'f1'",
        &[&origin_id],
    );
    assert_ne!(new_document, old_document);
    assert_eq!(
        world.one::<String>(
            "SELECT parent_id FROM entity WHERE id = ?1",
            &[&new_document]
        ),
        new_home
    );
}
