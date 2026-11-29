//! Park projection for filing a Person in a People list.
//!
//! This deliberately handles only the reachable `person.move` operation. People-list membership
//! is represented as a `contains` edge from the list to the person; task lists share the model
//! `List` kind but are distinguished by the `container_kind` fact in World.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::native::door::Ran;
use crate::native::meta::{Kind, Via};
use crate::native::world::{Edge, Key, World};

pub(crate) fn apply(
    world: &mut World,
    now: &str,
    command: &str,
    input: &Value,
) -> Result<Ran, String> {
    if command != "person.move" {
        return Err(format!(
            "error: park_person_list has no patch for {command}"
        ));
    }
    let args = input
        .as_object()
        .ok_or_else(|| "error: person.move requires an object input".to_owned())?;
    if let Some(key) = args
        .keys()
        .find(|key| !matches!(key.as_str(), "id" | "list_id"))
    {
        return Err(format!("error: person.move does not accept `{key}`"));
    }
    let id = args
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| "error: person.move requires a person id".to_owned())?;
    let list_id = match args.get("list_id") {
        None => None,
        Some(Value::String(id)) if !id.trim().is_empty() => Some(id.as_str()),
        Some(Value::Null) => None,
        _ => return Err("error: person.move requires list_id text or null".to_owned()),
    };
    let person_key = (Kind::Person, id.to_owned());
    world
        .rows
        .get(&person_key)
        .filter(|person| !person.trashed)
        .ok_or_else(|| format!("error: person {id} is outside the live World"))?;
    let memberships: Vec<Key> = world
        .edges
        .iter()
        .filter(|edge| {
            edge.to == person_key
                && edge.via == Via::ListColumn
                && edge.from.0 == Kind::List
                && world
                    .rows
                    .get(&edge.from)
                    .and_then(|row| row.extra.get("container_kind"))
                    .is_some_and(|kind| kind == "list")
        })
        .map(|edge| edge.from.clone())
        .collect();
    if memberships.len() > 1 {
        return Err(format!(
            "error: person {id} has ambiguous People-list membership"
        ));
    }
    let previous = memberships.first().map(|key| key.1.clone());
    let destination: Option<Key> = list_id
        .map(|list_id| {
            let key = (Kind::List, list_id.to_owned());
            let row = world
                .rows
                .get(&key)
                .filter(|row| !row.trashed)
                .ok_or_else(|| format!("error: People list {list_id} is outside the live World"))?;
            if row
                .extra
                .get("container_kind")
                .is_none_or(|kind| kind != "list")
            {
                return Err(format!("error: {list_id} is not a People list"));
            }
            Ok(key)
        })
        .transpose()?;
    let previous_key = previous
        .as_ref()
        .map(|previous| (Kind::List, previous.clone()));
    let previous_is_outside_window = previous_key.as_ref().is_some_and(|key| {
        world.rows.get(key).is_some_and(|row| {
            row.extra
                .get("people_list_outside_window")
                .is_some_and(|marked| marked == "true")
        })
    });
    let people_list_ids: BTreeSet<String> = world
        .rows
        .iter()
        .filter(|((kind, _), row)| {
            *kind == Kind::List
                && row
                    .extra
                    .get("container_kind")
                    .is_some_and(|kind| kind == "list")
        })
        .map(|((_, id), _)| id.clone())
        .collect();
    world.edges.retain(|edge| {
        !(edge.to == person_key
            && edge.via == Via::ListColumn
            && edge.from.0 == Kind::List
            && people_list_ids.contains(&edge.from.1))
    });
    if let Some(list) = destination {
        world.edges.push(Edge {
            from: list.clone(),
            to: person_key,
            via: Via::ListColumn,
        });
    }
    if let Some(previous_key) = previous_key.filter(|_| previous_is_outside_window)
        && !world.edges.iter().any(|edge| edge.from == previous_key)
    {
        world.rows.remove(&previous_key);
    }
    world.edges.sort();
    world.edges.dedup();
    world
        .rows
        .get_mut(&(Kind::Person, id.to_owned()))
        .expect("validated person remains present")
        .updated = now.to_owned();

    Ok(Ran {
        ok: true,
        output: json!({
            "id": id,
            "list_id": list_id,
            "replaced": {"list_id": previous}
        }),
        reason: None,
        predicate: None,
        inverse: None,
    })
}
