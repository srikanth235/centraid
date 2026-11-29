//! Park projection for the shared entity trash and restore commands.
//!
//! Container membership follows Vault's `entity.parent_id` cascade, not every model-facing link.
//! A folder takes documents and nested folders, a notebook takes notes and nested notebooks, and
//! a task list takes tasks. Albums and People lists do not take their displayed edge members.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::native::door::Ran;
use crate::native::meta::{Kind, Via};
use crate::native::park::Cx;
use crate::native::world::{Edge, Key, Row, World};

const PURGE_MS: i64 = 30 * 86_400_000;
const PARENT_ID: &str = "parent_id";
const PARENT_KIND: &str = "parent_kind";
const TRASHED_BY: &str = "trashed_by";
const CONTAINER_KIND: &str = "container_kind";

type Bin = BTreeMap<String, (Row, Vec<Edge>)>;

pub(crate) fn trash(
    world: &mut World,
    bin: &mut Bin,
    cx: &Cx,
    input: &Value,
) -> Result<Ran, String> {
    let id = input.get("id").and_then(Value::as_str).unwrap_or_default();
    let Some(key) = key_of(world, id).filter(|key| !world.rows[key].trashed) else {
        let reason = match key_of(world, id).and_then(|key| world.rows.get(&key)) {
            Some(row) if row.trashed => format!("“{}” is in the trash; restore it first", row.name),
            _ => format!("there is nothing with the id `{id}`"),
        };
        return Ok(refused("entity_can_be_trashed", &reason));
    };
    ensure_complete(world, bin, &key, &mut BTreeSet::new())?;
    let mut trashed = Vec::new();
    trash_with(world, bin, cx, &key, None, &mut trashed);
    Ok(ok(
        json!({"trashed": trashed, "purge_at": purge_at(&cx.now)}),
    ))
}

pub(crate) fn restore(
    world: &mut World,
    bin: &mut Bin,
    cx: &Cx,
    input: &Value,
) -> Result<Ran, String> {
    let id = input.get("id").and_then(Value::as_str).unwrap_or_default();
    let (key, row) = match bin.get(id) {
        Some((row, _)) => (row.key(), row.clone()),
        None => match key_of(world, id)
            .and_then(|key| world.rows.get(&key).map(|row| (key, row.clone())))
        {
            Some(found) => found,
            None => {
                return Ok(refused(
                    "entity_is_in_the_trash",
                    &format!("there is nothing with the id `{id}`"),
                ));
            }
        },
    };
    if !row.trashed && !bin.contains_key(id) {
        return Ok(refused(
            "entity_is_in_the_trash",
            &format!("“{}” is not in the trash", row.name),
        ));
    }
    ensure_restore_complete(world, bin, &key, &mut BTreeSet::new())?;
    let stamp = row.extra.get("purge_at").cloned().unwrap_or_default();
    let mut restored = Vec::new();
    restore_with(world, bin, cx, &key, &stamp, &mut restored);
    Ok(ok(json!({"restored": restored})))
}

fn key_of(world: &World, id: &str) -> Option<Key> {
    world
        .rows
        .keys()
        .find(|(_, candidate)| candidate == id)
        .cloned()
}

fn ok(output: Value) -> Ran {
    Ran {
        ok: true,
        output,
        reason: None,
        predicate: None,
        inverse: None,
    }
}

fn refused(predicate: &str, reason: &str) -> Ran {
    Ran {
        ok: false,
        output: Value::Null,
        reason: Some(reason.to_owned()),
        predicate: Some(predicate.to_owned()),
        inverse: None,
    }
}

fn purge_at(now: &str) -> String {
    let millis = centraid_vault::clock::parse_iso_ms(now).unwrap_or_default();
    centraid_vault::clock::format_iso_ms(millis + PURGE_MS)
}

fn is_container(row: &Row) -> bool {
    row.kind.spec().container
}

/// Returns precisely the holder relationships `entity::held` follows for these modeled kinds.
/// Any holder kind added to the model without a policy remains empty until explicitly reviewed.
fn members(world: &World, bin: &Bin, holder: &Key) -> Vec<Key> {
    let Some(row) = world
        .rows
        .get(holder)
        .or_else(|| bin.get(&holder.1).map(|(row, _)| row))
    else {
        return Vec::new();
    };
    let mut members = BTreeSet::new();
    let held_edges = bin
        .get(&holder.1)
        .map(|(_, edges)| edges.as_slice())
        .unwrap_or_default();
    for edge in world.edges.iter().chain(held_edges) {
        if edge.from != *holder {
            continue;
        }
        let held = match (row.kind, edge.to.0, edge.via) {
            (Kind::Notebook, Kind::Note, Via::Entry) => true,
            (Kind::Folder, Kind::Document, Via::FolderColumn) => true,
            (Kind::List, Kind::Task, Via::ListColumn)
                if row.extra.get(CONTAINER_KIND).map(String::as_str) == Some("task_list") =>
            {
                true
            }
            (Kind::Task, Kind::Task, Via::Subtask) => true,
            _ => false,
        };
        if held {
            members.insert(edge.to.clone());
        }
    }

    // Notebook-in-notebook and folder-in-folder are parent-column relationships, not links in the
    // member-facing ontology. Preserve them as private row facts and include them in the cascade.
    let nested_kind = match (row.kind, row.extra.get(CONTAINER_KIND).map(String::as_str)) {
        (Kind::Notebook, _) => Some((Kind::Notebook, "notebook")),
        (Kind::Folder, _) => Some((Kind::Folder, "folder")),
        (Kind::List, Some("task_list")) => Some((Kind::List, "task_list")),
        _ => None,
    };
    if let Some((kind, parent_kind)) = nested_kind {
        for (key, child) in &world.rows {
            if key.0 == kind
                && child.extra.get(PARENT_KIND).map(String::as_str) == Some(parent_kind)
                && child.extra.get(PARENT_ID).map(String::as_str) == Some(holder.1.as_str())
            {
                members.insert(key.clone());
            }
        }
        for (child, _) in bin.values() {
            if child.kind == kind
                && child.extra.get(PARENT_KIND).map(String::as_str) == Some(parent_kind)
                && child.extra.get(PARENT_ID).map(String::as_str) == Some(holder.1.as_str())
            {
                members.insert(child.key());
            }
        }
    }
    members.into_iter().collect()
}

fn ensure_complete(
    world: &World,
    bin: &Bin,
    key: &Key,
    seen: &mut BTreeSet<Key>,
) -> Result<(), String> {
    if !seen.insert(key.clone()) {
        return Ok(());
    }
    let row = world
        .rows
        .get(key)
        .ok_or_else(|| format!("error: {} is outside the bounded World", key.1))?;
    let incomplete = match (row.kind, row.extra.get(CONTAINER_KIND).map(String::as_str)) {
        (Kind::Notebook, _) => [Kind::Notebook, Kind::Note]
            .into_iter()
            .any(|kind| world.older.contains(&kind)),
        (Kind::Folder, _) => [Kind::Folder, Kind::Document]
            .into_iter()
            .any(|kind| world.older.contains(&kind)),
        (Kind::List, Some("task_list")) => [Kind::List, Kind::Task]
            .into_iter()
            .any(|kind| world.older.contains(&kind)),
        (Kind::Task, _) => world.older.contains(&Kind::Task),
        _ => false,
    };
    if incomplete {
        return Err(format!(
            "error: cannot preview trash for “{}” because some contents are outside the current World",
            row.name
        ));
    }
    for child in members(world, bin, key) {
        let child_row = world
            .rows
            .get(&child)
            .or_else(|| bin.get(&child.1).map(|(row, _)| row));
        if child_row.is_some_and(|row| !row.trashed) {
            ensure_complete(world, bin, &child, seen)?;
        }
    }
    Ok(())
}

/// Restore can be entered from a stored trash row, not just immediately after this session's
/// trash operation. Refuse before mutation if the bounded World cannot prove every descendant
/// owned by this holder. Ownership follows `trashed_by`, matching Vault's recursive restore.
fn ensure_restore_complete(
    world: &World,
    bin: &Bin,
    key: &Key,
    seen: &mut BTreeSet<Key>,
) -> Result<(), String> {
    if !seen.insert(key.clone()) {
        return Ok(());
    }
    let row = world
        .rows
        .get(key)
        .or_else(|| bin.get(&key.1).map(|(row, _)| row))
        .ok_or_else(|| format!("error: {} is outside the bounded World", key.1))?;
    let incomplete = match (row.kind, row.extra.get(CONTAINER_KIND).map(String::as_str)) {
        (Kind::Notebook, _) => [Kind::Notebook, Kind::Note]
            .into_iter()
            .any(|kind| world.older.contains(&kind)),
        (Kind::Folder, _) => [Kind::Folder, Kind::Document]
            .into_iter()
            .any(|kind| world.older.contains(&kind)),
        (Kind::List, Some("task_list")) => [Kind::List, Kind::Task]
            .into_iter()
            .any(|kind| world.older.contains(&kind)),
        (Kind::Task, _) => world.older.contains(&Kind::Task),
        _ => false,
    };
    if incomplete {
        return Err(format!(
            "error: cannot preview restore for “{}” because some contents are outside the current World",
            row.name
        ));
    }
    for child in members(world, bin, key) {
        let child_row = world
            .rows
            .get(&child)
            .or_else(|| bin.get(&child.1).map(|(row, _)| row));
        if child_row.is_some_and(|row| {
            row.trashed && row.extra.get(TRASHED_BY).map(String::as_str) == Some(key.1.as_str())
        }) {
            ensure_restore_complete(world, bin, &child, seen)?;
        }
    }
    Ok(())
}

fn trash_with(
    world: &mut World,
    bin: &mut Bin,
    cx: &Cx,
    key: &Key,
    by: Option<&str>,
    out: &mut Vec<String>,
) {
    let kids = members(world, bin, key);
    if world.rows.get(key).is_some_and(is_container) {
        let held: Vec<Edge> = world
            .edges
            .iter()
            .filter(|edge| edge.from == *key || edge.to == *key)
            .cloned()
            .collect();
        world
            .edges
            .retain(|edge| !(edge.from == *key || edge.to == *key));
        if let Some(mut row) = world.rows.remove(key) {
            mark_trashed(&mut row, cx, by);
            bin.insert(key.1.clone(), (row, held));
        }
    } else if let Some(row) = world.rows.get_mut(key) {
        mark_trashed(row, cx, by);
    }
    out.push(key.1.clone());
    for kid in kids {
        let child_live = world.rows.get(&kid).is_some_and(|row| !row.trashed)
            || bin.get(&kid.1).is_some_and(|(row, _)| !row.trashed);
        if child_live {
            trash_with(world, bin, cx, &kid, Some(&key.1), out);
        }
    }
}

fn mark_trashed(row: &mut Row, cx: &Cx, by: Option<&str>) {
    row.trashed = true;
    row.updated.clone_from(&cx.now);
    row.extra.insert("purge_at", purge_at(&cx.now));
    if let Some(by) = by {
        row.extra.insert(TRASHED_BY, by.to_owned());
    } else {
        row.extra.remove(TRASHED_BY);
    }
}

fn untrash(row: &mut Row, cx: &Cx) {
    row.trashed = false;
    row.updated.clone_from(&cx.now);
    row.extra.remove("purge_at");
    row.extra.remove(TRASHED_BY);
}

fn restore_with(
    world: &mut World,
    bin: &mut Bin,
    cx: &Cx,
    key: &Key,
    stamp: &str,
    out: &mut Vec<String>,
) {
    if let Some((mut row, held)) = bin.remove(&key.1) {
        untrash(&mut row, cx);
        world.rows.insert(row.key(), row);
        world.edges.extend(held);
        world.edges.sort();
        world.edges.dedup();
    } else if let Some(row) = world.rows.get_mut(key) {
        untrash(row, cx);
    }
    out.push(key.1.clone());
    for kid in members(world, bin, key) {
        let child = world
            .rows
            .get(&kid)
            .or_else(|| bin.get(&kid.1).map(|(row, _)| row));
        let belongs = child.is_some_and(|row| {
            row.trashed
                && row.extra.get("purge_at").map(String::as_str) == Some(stamp)
                && row.extra.get(TRASHED_BY).map(String::as_str) == Some(key.1.as_str())
        });
        if belongs {
            restore_with(world, bin, cx, &kid, stamp, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(kind: Kind, id: &str, name: &str, trashed: bool) -> Row {
        Row {
            kind,
            id: id.to_owned(),
            name: name.to_owned(),
            date: None,
            fields: BTreeMap::new(),
            trashed,
            created: "2026-11-29T10:00:00.000Z".to_owned(),
            updated: "2026-11-29T10:00:00.000Z".to_owned(),
            extra: BTreeMap::new(),
        }
    }

    #[test]
    fn restore_uses_exact_trashed_by_owner_even_when_purge_stamps_match() {
        let now = "2026-11-29T10:30:00.000Z";
        let stamp = purge_at(now);
        let mut folder = row(Kind::Folder, "folder", "Folder", false);
        folder.extra.insert(CONTAINER_KIND, "folder".to_owned());
        let mut member = row(Kind::Document, "member", "Member", false);
        let mut unrelated = row(Kind::Document, "unrelated", "Unrelated", true);
        unrelated.extra.insert("purge_at", stamp.clone());
        unrelated
            .extra
            .insert(TRASHED_BY, "another-holder".to_owned());
        let mut world = World::default();
        world.rows.insert(folder.key(), folder);
        world.rows.insert(member.key(), member.clone());
        world.rows.insert(unrelated.key(), unrelated);
        world.edges.extend([
            Edge {
                from: (Kind::Folder, "folder".to_owned()),
                to: (Kind::Document, "member".to_owned()),
                via: Via::FolderColumn,
            },
            Edge {
                from: (Kind::Folder, "folder".to_owned()),
                to: (Kind::Document, "unrelated".to_owned()),
                via: Via::FolderColumn,
            },
        ]);
        let mut bin = Bin::new();
        let cx = Cx {
            now: now.to_owned(),
        };

        let deleted =
            trash(&mut world, &mut bin, &cx, &json!({"id":"folder"})).expect("trash projects");
        assert!(deleted.ok);
        member = world.rows[&(Kind::Document, "member".to_owned())].clone();
        assert!(member.trashed);
        assert_eq!(
            member.extra.get(TRASHED_BY).map(String::as_str),
            Some("folder")
        );
        assert_eq!(member.extra.get("purge_at"), Some(&stamp));
        assert!(world.rows[&(Kind::Document, "unrelated".to_owned())].trashed);

        let restored =
            restore(&mut world, &mut bin, &cx, &json!({"id":"folder"})).expect("restore projects");
        assert!(restored.ok);
        assert!(!world.rows[&(Kind::Document, "member".to_owned())].trashed);
        assert!(world.rows[&(Kind::Document, "unrelated".to_owned())].trashed);
        assert_eq!(
            world.rows[&(Kind::Document, "unrelated".to_owned())]
                .extra
                .get(TRASHED_BY)
                .map(String::as_str),
            Some("another-holder")
        );
    }

    #[test]
    fn restore_refuses_before_mutation_when_hydrated_container_has_incomplete_descendants() {
        let now = "2026-11-29T10:30:00.000Z";
        let mut folder = row(Kind::Folder, "folder", "Folder", true);
        folder.extra.insert(CONTAINER_KIND, "folder".to_owned());
        folder.extra.insert("purge_at", purge_at(now));
        let mut member = row(Kind::Document, "member", "Member", true);
        member.extra.insert("purge_at", purge_at(now));
        member.extra.insert(TRASHED_BY, "folder".to_owned());

        let mut world = World::default();
        world.rows.insert(folder.key(), folder);
        world.rows.insert(member.key(), member);
        world.edges.push(Edge {
            from: (Kind::Folder, "folder".to_owned()),
            to: (Kind::Document, "member".to_owned()),
            via: Via::FolderColumn,
        });
        world.older.insert(Kind::Document);
        let mut bin = Bin::new();
        let before_world = world.clone();
        let before_bin = bin.clone();
        let cx = Cx {
            now: now.to_owned(),
        };

        let error = restore(&mut world, &mut bin, &cx, &json!({"id":"folder"}))
            .expect_err("restore refuses an incomplete child window");

        assert!(
            error.contains("contents are outside the current World"),
            "{error}"
        );
        assert_eq!(world.rows, before_world.rows);
        assert_eq!(world.edges, before_world.edges);
        assert_eq!(bin, before_bin);
    }
}
