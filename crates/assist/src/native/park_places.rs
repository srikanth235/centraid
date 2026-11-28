//! Shadow patches for place/photo edits whose changed facts are present in [`World`].
//!
//! `World::load_photos` currently projects only a photo's capture time (plus its entity title and
//! starred flag). Keep this deliberately narrow: location, offset, lineage, and Place rows are not
//! represented, so accepting those writes here would make Shadow claim parity it cannot prove.

use serde_json::{Value, json};

use crate::native::door::Ran;
use crate::native::meta::Kind;
use crate::native::world::World;

/// Apply one supported Places/Photos command to the model-facing world.
pub(crate) fn apply(
    world: &mut World,
    _now: &str,
    command: &str,
    input: &Value,
) -> Result<Ran, String> {
    match command {
        "photo.edit" => edit_photo_taken_at(world, input),
        "photo.add" | "photo.set_place" | "place.add" | "place.edit" | "place.locate"
        | "place.merge" => Err(format!(
            "error: park_places cannot faithfully project {command} into World"
        )),
        other => Err(format!("error: park_places has no patch for {other}")),
    }
}

fn edit_photo_taken_at(world: &mut World, input: &Value) -> Result<Ran, String> {
    let args = input
        .as_object()
        .ok_or_else(|| "error: photo.edit requires an object input".to_owned())?;
    let id = args
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| "error: photo.edit requires a photo id".to_owned())?;

    for key in args.keys() {
        if !matches!(key.as_str(), "id" | "expected_rev" | "taken_at") {
            return Err(format!(
                "error: photo.edit field `{key}` is not represented in World"
            ));
        }
    }
    if let Some(revision) = args.get("expected_rev")
        && revision.as_i64().is_none_or(|revision| revision < 0)
    {
        return Err("error: photo.edit expected_rev must be a non-negative integer".to_owned());
    }
    let taken_at = args
        .get("taken_at")
        .ok_or_else(|| "error: photo.edit has no projected taken_at field".to_owned())?;
    let key = (Kind::Photo, id.to_owned());
    let row = world
        .rows
        .get_mut(&key)
        .ok_or_else(|| format!("error: photo {id} is outside the bounded World"))?;
    if row.trashed {
        return Err(format!("error: photo {id} is trashed and cannot be edited"));
    }

    // The Vault canonicalizes non-null values before storing them. World reads the stored text
    // through Stamp::parse, so apply exactly that projection (including its invalid-date-to-none
    // behavior) rather than trying to retain unprojected capture metadata here.
    let stored = match taken_at {
        Value::Null => None,
        Value::String(raw) => {
            let canonical = centraid_vault::time::temporal::canonical(raw);
            crate::native::dates::Stamp::parse(&canonical)
        }
        _ => return Err("error: photo.edit taken_at must be text or null".to_owned()),
    };
    row.date = stored;
    Ok(Ran {
        ok: true,
        output: json!({"id": id}),
        reason: None,
        predicate: None,
        inverse: None,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::native::world::Row;

    fn photo_world() -> World {
        let mut world = World::default();
        world.rows.insert(
            (Kind::Photo, "photo-1".to_owned()),
            Row {
                kind: Kind::Photo,
                id: "photo-1".to_owned(),
                name: "Photo".to_owned(),
                date: crate::native::dates::Stamp::parse("2026-11-27"),
                fields: BTreeMap::new(),
                trashed: false,
                created: String::new(),
                updated: String::new(),
                extra: BTreeMap::new(),
            },
        );
        world
    }

    #[test]
    fn photo_edit_refuses_unprojected_fields_without_partially_patching() {
        let mut world = photo_world();
        let before = world.clone();
        let result = apply(
            &mut world,
            "2026-11-28T10:00:00.000Z",
            "photo.edit",
            &json!({"id":"photo-1", "taken_at":"2026-11-26", "lat":null}),
        );
        assert!(
            result.is_err(),
            "an explicit null latitude is still unprojected"
        );
        assert_eq!(world.rows, before.rows, "the refusal must be atomic");
    }

    #[test]
    fn unsupported_photo_and_place_commands_fail_explicitly() {
        let mut world = photo_world();
        for command in [
            "photo.add",
            "photo.set_place",
            "place.add",
            "place.edit",
            "place.locate",
            "place.merge",
        ] {
            assert!(
                apply(&mut world, "2026-11-28T10:00:00.000Z", command, &json!({})).is_err(),
                "{command} must not claim a World patch"
            );
        }
    }
}
