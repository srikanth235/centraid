//! Structural Park patches that World can read back exactly.
//!
//! `World` projects task-list membership. Task AddTo currently reaches `entity.move`; its inverse
//! moves the task back to its original parent (including top-level Inbox). Other kinds have
//! catalogued move forms but no reliable runtime planning path.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::native::door::Ran;
use crate::native::meta::{Kind, Via};
use crate::native::world::{Edge, Key, World};

const HOME_VIAS: &[Via] = &[Via::ListColumn];

/// Apply one supported structural command to the model-facing world.
pub(crate) fn apply(
    world: &mut World,
    now: &str,
    command: &str,
    input: &Value,
) -> Result<Ran, String> {
    match command {
        "entity.move" => move_entities(world, now, input),
        "container.move" | "container.style" | "album.set_cover" | "tag.color"
        | "task.organize" | "person.move" => Err(format!(
            "error: park_structural cannot faithfully project {command} into World"
        )),
        other => Err(format!("error: park_structural has no patch for {other}")),
    }
}

fn move_entities(world: &mut World, now: &str, input: &Value) -> Result<Ran, String> {
    let args = input
        .as_object()
        .ok_or_else(|| "error: entity.move requires an object input".to_owned())?;
    if args
        .keys()
        .any(|key| !matches!(key.as_str(), "id" | "ids" | "parent"))
    {
        let key = args
            .keys()
            .find(|key| !matches!(key.as_str(), "id" | "ids" | "parent"))
            .expect("a key was found");
        return Err(format!("error: entity.move does not accept `{key}`"));
    }
    let ids: Vec<&str> = match (args.get("id"), args.get("ids")) {
        (Some(Value::String(id)), None) if !id.trim().is_empty() => vec![id],
        (None, Some(Value::Array(ids))) if !ids.is_empty() && ids.len() <= 500 => ids
            .iter()
            .map(|id| {
                id.as_str()
                    .filter(|id| !id.trim().is_empty())
                    .ok_or_else(|| "error: entity.move ids must be non-empty strings".to_owned())
            })
            .collect::<Result<_, _>>()?,
        _ => return Err("error: entity.move requires id or a non-empty ids array".to_owned()),
    };
    let unique: BTreeSet<_> = ids.iter().copied().collect();
    if unique.len() != ids.len() {
        return Err("error: entity.move ids must not contain duplicates".to_owned());
    }
    let parent = match args.get("parent") {
        None | Some(Value::Null) => None,
        Some(Value::String(parent)) if !parent.trim().is_empty() => Some(parent.as_str()),
        _ => return Err("error: entity.move parent must be a non-empty id or null".to_owned()),
    };

    let parent_key = parent
        .map(|id| {
            world
                .rows
                .keys()
                .find(|(_, candidate)| candidate == id)
                .cloned()
                .ok_or_else(|| format!("error: parent {id} is outside the bounded World"))
        })
        .transpose()?;
    if let Some(key) = &parent_key
        && world.rows.get(key).is_some_and(|row| row.trashed)
    {
        return Err("error: a row cannot move into a trashed parent".to_owned());
    }

    let keys = ids
        .iter()
        .map(|id| {
            world
                .rows
                .keys()
                .find(|(_, candidate)| candidate == id)
                .cloned()
                .ok_or_else(|| format!("error: row {id} is outside the bounded World"))
        })
        .collect::<Result<Vec<_>, _>>()?;

    for key in &keys {
        let row = world
            .rows
            .get(key)
            .ok_or_else(|| format!("error: row {} is outside the bounded World", key.1))?;
        if row.trashed {
            return Err(format!(
                "error: {} is trashed and cannot be moved",
                row.name
            ));
        }
        if row.kind != Kind::Task {
            return Err(format!(
                "error: {} move is not reachable through a supported Park action",
                row.kind.name()
            ));
        }
        match (row.kind, &parent_key) {
            (Kind::Task, None) => {}
            (Kind::Task, Some((Kind::List, _))) => {}
            (Kind::Task, Some((kind, _))) => {
                return Err(format!("error: a task cannot move into a {}", kind.name()));
            }
            _ => {
                return Err(format!(
                    "error: {} move is not supported by this World patch",
                    row.kind.name()
                ));
            }
        }
    }

    let mut moved_ids = Vec::new();
    for key in &keys {
        let row = world.rows.get(key).expect("validated row remains present");
        let target_edge = edge_for(row.kind, parent_key.as_ref(), key.clone());
        let old_edges: Vec<_> = world
            .edges
            .iter()
            .filter(|edge| edge.to == *key && HOME_VIAS.contains(&edge.via))
            .cloned()
            .collect();
        let unchanged = match (&target_edge, old_edges.as_slice()) {
            (Some(target), [old]) => target == old,
            (None, []) => true,
            _ => false,
        };
        if unchanged {
            continue;
        }
        world
            .edges
            .retain(|edge| !(edge.to == *key && HOME_VIAS.contains(&edge.via)));
        if let Some(edge) = target_edge {
            world.edges.push(edge);
        }
        world.edges.sort();
        world.edges.dedup();
        if let Some(row) = world.rows.get_mut(key) {
            row.updated = now.to_owned();
        }
        moved_ids.push(key.1.clone());
    }
    Ok(Ran {
        ok: true,
        output: json!({"id": ids.first(), "moved": !moved_ids.is_empty(), "moved_ids": moved_ids}),
        reason: None,
        predicate: None,
        inverse: None,
    })
}

fn edge_for(kind: Kind, parent: Option<&Key>, child: Key) -> Option<Edge> {
    let parent = parent?;
    let via = match (kind, parent.0) {
        (Kind::Task, Kind::List) => Via::ListColumn,
        _ => return None,
    };
    Some(Edge {
        from: (parent.0, parent.1.clone()),
        to: child,
        via,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::world::Row;
    use std::collections::BTreeMap;

    fn row(kind: Kind, id: &str) -> Row {
        Row {
            kind,
            id: id.to_owned(),
            name: id.to_owned(),
            date: None,
            fields: BTreeMap::new(),
            trashed: false,
            created: String::new(),
            updated: String::new(),
            extra: BTreeMap::new(),
        }
    }

    fn world() -> World {
        let mut world = World::default();
        for (kind, id) in [
            (Kind::List, "list-a"),
            (Kind::Task, "child"),
            (Kind::Note, "note"),
            (Kind::Document, "doc"),
        ] {
            world.rows.insert((kind, id.to_owned()), row(kind, id));
        }
        world.edges.push(Edge {
            from: (Kind::List, "list-a".into()),
            to: (Kind::Task, "child".into()),
            via: Via::ListColumn,
        });
        world
    }

    #[test]
    fn task_move_updates_list_edge_and_top_level_state() {
        let mut world = world();
        world
            .rows
            .insert((Kind::List, "list-b".into()), row(Kind::List, "list-b"));
        let moved = apply(
            &mut world,
            "now",
            "entity.move",
            &json!({"id":"child", "parent":"list-b"}),
        )
        .unwrap();
        assert_eq!(moved.output["moved_ids"], json!(["child"]));
        assert!(world.edges.contains(&Edge {
            from: (Kind::List, "list-b".into()),
            to: (Kind::Task, "child".into()),
            via: Via::ListColumn
        }));
        assert!(
            !world
                .edges
                .iter()
                .any(|edge| edge.from.1 == "list-a" && edge.to.1 == "child")
        );
        assert_eq!(world.rows[&(Kind::Task, "child".into())].updated, "now");
        let moved = apply(
            &mut world,
            "later",
            "entity.move",
            &json!({"id":"child", "parent":null}),
        )
        .unwrap();
        assert_eq!(moved.output["moved_ids"], json!(["child"]));
        assert!(
            !world
                .edges
                .iter()
                .any(|edge| edge.to == (Kind::Task, "child".into()))
        );
        assert_eq!(world.rows[&(Kind::Task, "child".into())].updated, "later");
    }

    #[test]
    fn task_move_validates_all_targets_before_mutation_and_refuses_other_kinds() {
        let mut world = world();
        let before = world.clone();
        assert!(
            apply(
                &mut world,
                "now",
                "entity.move",
                &json!({"id":"child", "parent":"note"})
            )
            .is_err()
        );
        assert!(
            apply(
                &mut world,
                "now",
                "entity.move",
                &json!({"id":"note", "parent":"list-a"})
            )
            .is_err()
        );
        assert!(
            apply(
                &mut world,
                "now",
                "entity.move",
                &json!({"id":"doc", "parent":"list-a"})
            )
            .is_err()
        );
        assert!(
            apply(
                &mut world,
                "now",
                "entity.move",
                &json!({"ids":["child","doc"], "parent":"list-a"})
            )
            .is_err()
        );
        assert_eq!(world.edges, before.edges);
    }

    #[test]
    fn unsupported_structural_commands_are_explicit_refusals() {
        let mut world = world();
        for command in [
            "container.move",
            "container.style",
            "album.set_cover",
            "tag.color",
            "task.organize",
            "person.move",
        ] {
            assert!(
                apply(&mut world, "now", command, &json!({})).is_err(),
                "{command}"
            );
        }
    }
}
