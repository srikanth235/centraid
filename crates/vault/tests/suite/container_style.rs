//! A list and a calendar wear a colour and an icon (#1185, #1214): made, renamed, styled; a key that
//! is not the palette's or an icon a list can wear is refused with a sentence.

use crate::common;

use centraid_vault::commands::container::{LIST_COLORS, LIST_ICONS};
use common::world::World;
use serde_json::json;

fn id(w: &World, name: &str, input: serde_json::Value) -> String {
    w.ok(name, input)["id"].as_str().expect("an id").to_owned()
}

#[test]
fn the_curated_icons_are_all_in_icons_toml_and_the_colours_are_the_list_palette() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let icons = std::fs::read_to_string(root.join("design/icons.toml")).expect("icons.toml");
    for key in LIST_ICONS {
        assert!(
            icons
                .lines()
                .any(|line| line.starts_with(&format!("{key} = "))),
            "`{key}` is not an icon of design/icons.toml"
        );
    }
    let mut sorted = LIST_ICONS.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), LIST_ICONS.len(), "no icon twice");
    let tokens = std::fs::read_to_string(root.join("design/tokens.toml")).expect("tokens.toml");
    let list: Vec<&str> = tokens
        .split("\n[list]\n")
        .nth(1)
        .and_then(|rest| rest.split("\n[").next())
        .expect("a [list] palette")
        .lines()
        .filter_map(|line| line.split_once(" = ").map(|(key, _)| key.trim()))
        .collect();
    assert_eq!(list, LIST_COLORS, "the palette's eight keys, in its order");
}

fn style_of(w: &World, id: &str) -> (Option<String>, Option<String>) {
    (
        w.one("SELECT color FROM grouping WHERE id = ?1", &[id]),
        w.one("SELECT icon FROM grouping WHERE id = ?1", &[id]),
    )
}

#[test]
fn a_list_is_made_renamed_and_styled() {
    let w = World::new("container_style");
    let list = id(
        &w,
        "container.add",
        json!({ "kind": "task_list", "title": "Home", "color": "petrol", "icon": "Home" }),
    );
    assert_eq!(
        style_of(&w, &list),
        (Some("petrol".to_owned()), Some("Home".to_owned()))
    );
    w.ok("entity.retitle", json!({ "id": list, "title": "House" }));
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&list]),
        "House"
    );
    w.ok(
        "container.edit",
        json!({ "id": list, "color": "orchid", "icon": "Heart" }),
    );
    assert_eq!(
        style_of(&w, &list),
        (Some("orchid".to_owned()), Some("Heart".to_owned()))
    );
    // A key that is absent is left alone; null clears.
    w.ok("container.edit", json!({ "id": list, "color": "blue" }));
    assert_eq!(
        style_of(&w, &list),
        (Some("blue".to_owned()), Some("Heart".to_owned()))
    );
    w.ok("container.edit", json!({ "id": list, "icon": null }));
    assert_eq!(style_of(&w, &list), (Some("blue".to_owned()), None));
    // The plain `list` kind wears the same.
    let plain = id(
        &w,
        "container.add",
        json!({ "kind": "list", "title": "Wishes", "icon": "Gift" }),
    );
    assert_eq!(style_of(&w, &plain).1.as_deref(), Some("Gift"));
}

#[test]
fn a_calendar_is_made_renamed_and_styled() {
    let w = World::new("container_style");
    let cal = id(
        &w,
        "container.add",
        json!({ "kind": "calendar", "title": "Family", "color": "raspberry", "icon": "Users" }),
    );
    assert_eq!(
        style_of(&w, &cal),
        (Some("raspberry".to_owned()), Some("Users".to_owned()))
    );
    w.ok("entity.retitle", json!({ "id": cal, "title": "Household" }));
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id = ?1", &[&cal]),
        "Household"
    );
    w.ok(
        "container.edit",
        json!({ "id": cal, "color": "indigo", "icon": "Calendar" }),
    );
    assert_eq!(
        style_of(&w, &cal),
        (Some("indigo".to_owned()), Some("Calendar".to_owned()))
    );
    // An event can be put in the new calendar.
    let event = id(
        &w,
        "event.add",
        json!({ "title": "Dinner", "starts": "2026-03-02T19:00", "calendar_id": cal }),
    );
    assert_eq!(
        w.one::<String>("SELECT parent_id FROM entity WHERE id = ?1", &[&event]),
        cal
    );
}

#[test]
fn a_colour_an_icon_or_a_kind_that_is_not_the_palettes_is_refused_with_a_sentence() {
    let w = World::new("container_style");
    let list = id(
        &w,
        "container.add",
        json!({ "kind": "task_list", "title": "P" }),
    );
    let cal = id(
        &w,
        "container.add",
        json!({ "kind": "calendar", "title": "C" }),
    );
    let notebook = id(
        &w,
        "container.add",
        json!({ "kind": "notebook", "title": "N" }),
    );
    for target in [&list, &cal] {
        let sentence = w.refused(
            "container.edit",
            json!({ "id": target, "color": "#FF0000" }),
        );
        assert!(
            sentence.contains("not one of the list colours"),
            "{sentence}"
        );
        let sentence = w.refused("container.edit", json!({ "id": target, "icon": "Trash" }));
        assert!(
            sentence.contains("not an icon a list can wear"),
            "{sentence}"
        );
        assert!(
            w.refused("container.edit", json!({ "id": target }))
                .contains("say a colour or an icon")
        );
    }
    let sentence = w.refused("container.edit", json!({ "id": notebook, "color": "blue" }));
    assert!(
        sentence.contains("notebook wears no colour or icon"),
        "{sentence}"
    );
    let sentence = w.refused(
        "container.add",
        json!({ "kind": "calendar", "title": "X", "color": "green" }),
    );
    assert!(
        sentence.contains("not one of the list colours"),
        "{sentence}"
    );
    let sentence = w.refused(
        "container.add",
        json!({ "kind": "task_list", "title": "X", "icon": "Nope" }),
    );
    assert!(
        sentence.contains("not an icon a list can wear"),
        "{sentence}"
    );
    let sentence = w.refused(
        "container.add",
        json!({ "kind": "notebook", "title": "X", "icon": "Home" }),
    );
    assert!(sentence.contains("does not wear an icon"), "{sentence}");
    assert!(
        !w.refused(
            "container.edit",
            json!({ "id": "missing", "color": "blue" })
        )
        .is_empty()
    );
    // Nothing the refusals touched changed.
    assert_eq!(style_of(&w, &list), (None, None));
}

#[test]
fn title_style_and_position_save_together_and_undo_in_one_step() {
    let w = World::new("container-edit");
    let list = id(
        &w,
        "container.add",
        json!({"kind":"task_list","title":"Home","color":"petrol","icon":"Home","position":9}),
    );
    let held = || {
        w.one::<String>("SELECT json_array(e.title,g.color,g.icon,g.position) FROM entity e JOIN grouping g ON g.id=e.id WHERE e.id=?1",&[&list])
    };
    let revision = || w.one::<i64>("SELECT edit_version FROM entity WHERE id=?1", &[&list]);
    let before = held();
    let rev = revision();
    w.refused(
        "container.edit",
        json!({"id":list,"title":"New","color":"bad","expected_rev":rev}),
    );
    assert_eq!(held(), before);
    let done=w.ok("container.edit",json!({"id":list,"title":"New","icon":null,"color":"blue","position":3.5,"expected_rev":rev}));
    assert_eq!(done["rev"], revision());
    assert_eq!(held(), r#"["New","blue",null,3.5]"#);
    w.refused(
        "container.edit",
        json!({"id":list,"color":"indigo","expected_rev":rev}),
    );
    assert_eq!(held(), r#"["New","blue",null,3.5]"#);
    w.ok("history.undo", json!({"id":list}));
    assert_eq!(held(), before);
    w.ok("entity.trash", json!({"id":list}));
    w.refused("container.edit", json!({"id":list,"color":"blue"}));
}

#[test]
fn container_edits_validate_the_final_name_and_home_and_preserve_omitted_fields() {
    let w = World::new("container-homes");
    let make = |title: &str, parent: Option<&str>, position: f64| {
        id(
            &w,
            "container.add",
            json!({"kind":"notebook","title":title,"parent_id":parent,"position":position}),
        )
    };
    let a = make("A", None, 1.);
    let b = make("B", None, 2.);
    let inner = make("Trip", Some(&a), 3.);
    make("Trip", Some(&b), 10.);
    make("Other", Some(&a), 5.);
    let home = || {
        w.one::<bool>(
            "SELECT parent_id IS ?2 FROM entity WHERE id=?1",
            &[&inner, &a],
        )
    };
    let pos = || w.one::<f64>("SELECT position FROM grouping WHERE id=?1", &[&inner]);
    w.ok("container.edit", json!({"id":inner,"position":2.5}));
    assert!(home());
    assert_eq!(pos(), 2.5);
    w.ok("container.edit", json!({"id":inner,"parent_id":a}));
    assert_eq!(pos(), 2.5);
    w.refused("container.edit", json!({"id":inner,"parent_id":b}));
    w.refused("container.edit", json!({"id":inner,"title":"other"}));
    w.refused(
        "container.edit",
        json!({"id":inner,"parent_id":null,"title":"a"}),
    );
    w.refused(
        "container.edit",
        json!({"id":inner,"title":"Renamed","parent_id":b,"icon":null}),
    );
    w.refused(
        "container.edit",
        json!({"id":a,"parent_id":inner,"title":"Cycle"}),
    );
    assert!(home());
    assert_eq!(pos(), 2.5);
    w.ok(
        "container.edit",
        json!({"id":inner,"title":"Other","parent_id":b}),
    );
    assert_eq!(pos(), 11.);
    assert!(w.one::<bool>(
        "SELECT parent_id IS ?2 FROM entity WHERE id=?1",
        &[&inner, &b]
    ));
    w.ok("history.undo", json!({"id":inner}));
    assert!(home());
    assert_eq!(pos(), 2.5);
    assert_eq!(
        w.one::<String>("SELECT title FROM entity WHERE id=?1", &[&inner]),
        "Trip"
    );
    w.ok("container.edit", json!({"id":inner,"position":null}));
    assert_eq!(pos(), 6.);
    assert!(home());
    w.ok("container.edit", json!({"id":inner,"parent_id":null}));
    assert!(w.one::<bool>(
        "SELECT parent_id IS NULL FROM entity WHERE id=?1",
        &[&inner]
    ));
    assert_eq!(pos(), 3.);
}
