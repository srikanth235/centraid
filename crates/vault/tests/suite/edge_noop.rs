//! A repeated edge add is a true no-op when its effective row is unchanged.

use crate::common;

use common::world::World;
use serde_json::json;

#[test]
fn duplicate_edge_add_does_not_touch_anchored_owner_but_real_anchor_change_does() {
    let world = World::new("edge_noop");
    let (note, person) = (world.note("Note"), world.person("Ada"));
    let first = world.ok(
        "edge.add",
        json!({ "from": &note, "rel": "about", "to": &person, "anchor": { "start": 1, "end": 4 } }),
    );
    assert_eq!(first["changed"], true);
    let stamp = world.stamp(&note);
    let revisions = world.one::<i64>(
        "SELECT COUNT(*) FROM revision WHERE entity_id = ?1",
        &[&note],
    );

    let duplicate = world.ok(
        "edge.add",
        json!({ "from": &note, "rel": "about", "to": &person, "anchor": { "end": 4, "start": 1 } }),
    );
    assert_eq!(duplicate["changed"], false);
    assert_eq!(world.stamp(&note), stamp);
    assert_eq!(
        world.one::<i64>(
            "SELECT COUNT(*) FROM revision WHERE entity_id = ?1",
            &[&note],
        ),
        revisions,
        "an unchanged edge must not create a history version"
    );

    let changed = world.ok(
        "edge.add",
        json!({ "from": &note, "rel": "about", "to": &person, "anchor": { "start": 2, "end": 5 } }),
    );
    assert_eq!(changed["changed"], true);
    assert_ne!(world.stamp(&note), stamp);
    assert_eq!(
        world.one::<i64>("SELECT COUNT(*) FROM edge WHERE from_id = ?1", &[&note]),
        1
    );
}

#[test]
fn duplicate_ordered_edge_add_preserves_position_and_reports_no_change() {
    let world = World::new("ordered_edge_noop");
    let list = world.container("list", "People");
    let person = world.person("Ada");
    let first = world.ok(
        "edge.add",
        json!({ "from": &list, "rel": "contains", "to": &person }),
    );
    assert_eq!(first["changed"], true);
    let position = world.one::<f64>("SELECT position FROM edge WHERE from_id = ?1", &[&list]);
    let duplicate = world.ok(
        "edge.add",
        json!({ "from": &list, "rel": "contains", "to": &person }),
    );
    assert_eq!(duplicate["changed"], false);
    assert_eq!(
        world.one::<f64>("SELECT position FROM edge WHERE from_id = ?1", &[&list]),
        position
    );
}
