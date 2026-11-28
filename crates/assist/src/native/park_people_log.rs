//! Park projection for the Person log action.
//!
//! A logged Touch is a Vault row but has no model-facing `Kind`. The only observable fact in
//! `World` is the person's latest contact date. Keep bounded per-Touch projection facts in Park's
//! ephemeral undo bin so the paired `entity.trash` inverse can recalculate that date without
//! replacing unrelated Person fields.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::native::door::Ran;
use crate::native::meta::Kind;
use crate::native::world::{Edge, Row, World};

const UNDO_PREFIX: &str = "park-touch-undo:";
const TOUCH_PERSON: &str = "park_touch_person";
const TOUCH_BASE_DATE: &str = "park_touch_base_date";
const TOUCH_AT: &str = "park_touch_at";

pub(crate) fn apply(
    world: &mut World,
    bin: &mut BTreeMap<String, (Row, Vec<Edge>)>,
    now: &str,
    command: &str,
    input: &Value,
) -> Result<Ran, String> {
    match command {
        "touch.log" => log_touch(world, bin, now, input),
        other => Err(format!("error: park_people_log has no patch for {other}")),
    }
}

/// Undo `entity.trash` for a Touch minted by [`apply`]. `None` leaves ordinary entity trash
/// handling untouched; a matching private marker restores the affected Person projection.
pub(crate) fn trash_touch(
    world: &mut World,
    bin: &mut BTreeMap<String, (Row, Vec<Edge>)>,
    now: &str,
    input: &Value,
) -> Result<Option<Ran>, String> {
    let Some(id) = input.get("id").and_then(Value::as_str) else {
        return Ok(None);
    };
    let key = undo_key(id);
    let Some((previous, _)) = bin.get(&key).cloned() else {
        return Ok(None);
    };
    let args = input
        .as_object()
        .ok_or_else(|| "error: touch undo requires an object input".to_owned())?;
    if args.keys().any(|key| key != "id") {
        return Err("error: touch undo accepts only its id".to_owned());
    }
    if previous.kind != Kind::Person
        || !world
            .rows
            .contains_key(&(Kind::Person, previous.id.clone()))
    {
        return Err("error: parked touch undo no longer has its Person row".to_owned());
    }
    let person_id = previous
        .extra
        .get(TOUCH_PERSON)
        .ok_or_else(|| "error: parked touch undo has no Person identity".to_owned())?
        .clone();
    let base = marker_base_date(&previous)?;
    let person_key = (Kind::Person, person_id.clone());
    let current = world
        .rows
        .get(&person_key)
        .filter(|person| !person.trashed)
        .ok_or_else(|| "error: parked touch undo Person is no longer live".to_owned())?;
    let logged_at = marker_times(bin, &person_id)?;
    let expected = logged_at.iter().copied().chain(base).max();
    if current.date != expected {
        return Err("error: parked touch undo is stale; Person contact state changed".to_owned());
    }
    bin.remove(&key)
        .expect("the parked touch marker was checked above");
    let remaining = marker_times(bin, &person_id)?.into_iter().chain(base).max();
    world
        .rows
        .get_mut(&person_key)
        .expect("the live Person row was validated above")
        .date = remaining;
    let purge_at = centraid_vault::clock::format_iso_ms(
        centraid_vault::clock::parse_iso_ms(now).unwrap_or_default() + 30 * 86_400_000,
    );
    Ok(Some(Ran {
        ok: true,
        output: json!({"trashed":[id], "purge_at":purge_at}),
        reason: None,
        predicate: None,
        inverse: None,
    }))
}

fn log_touch(
    world: &mut World,
    bin: &mut BTreeMap<String, (Row, Vec<Edge>)>,
    now: &str,
    input: &Value,
) -> Result<Ran, String> {
    let args = input
        .as_object()
        .ok_or_else(|| "error: touch.log requires an object input".to_owned())?;
    if let Some(key) = args
        .keys()
        .find(|key| !matches!(key.as_str(), "id" | "people" | "kind" | "starts"))
    {
        return Err(format!(
            "error: touch.log field `{key}` is not projected in World"
        ));
    }
    let id = args
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| "error: touch.log requires its minted id".to_owned())?;
    args.get("kind")
        .and_then(Value::as_str)
        .filter(|kind| !kind.trim().is_empty())
        .ok_or_else(|| "error: touch.log requires a non-empty kind".to_owned())?;
    let people = args
        .get("people")
        .and_then(Value::as_array)
        .ok_or_else(|| "error: touch.log requires one Person id".to_owned())?;
    if people.len() != 1 {
        return Err("error: touch.log World projection supports exactly one Person".to_owned());
    }
    let person_id = people[0]
        .as_str()
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| "error: touch.log Person id must be non-empty text".to_owned())?;
    let person_key = (Kind::Person, person_id.to_owned());
    let person = world
        .rows
        .get(&person_key)
        .filter(|person| !person.trashed)
        .cloned()
        .ok_or_else(|| format!("error: Person {person_id} is outside the live World"))?;
    if world.rows.keys().any(|(_, row_id)| row_id == id) || bin.contains_key(&undo_key(id)) {
        return Err("error: touch.log id is already present in the parked World".to_owned());
    }
    let raw_starts = args.get("starts").map_or(Ok(now), |value| {
        value
            .as_str()
            .ok_or_else(|| "error: touch.log starts must be an instant".to_owned())
    })?;
    let canonical = centraid_vault::time::recurrence::parse_instant_ms(raw_starts)
        .map(centraid_vault::clock::format_iso_ms)
        .ok_or_else(|| format!("error: touch.log starts `{raw_starts}` is not an instant"))?;
    // World::load_people parses the stored UTC start directly, so use the same projection here.
    let at = crate::native::dates::Stamp::parse(&canonical)
        .ok_or_else(|| format!("error: touch.log starts `{raw_starts}` is not an instant"))?;
    let active = marker_times_with_base(bin, person_id)?;
    let base = active.first().map(|(base, _)| *base).unwrap_or(person.date);
    if active.iter().any(|(candidate, _)| *candidate != base) {
        return Err("error: parked touch history has inconsistent base state".to_owned());
    }
    let next = active
        .iter()
        .map(|(_, at)| *at)
        .chain(std::iter::once(at))
        .chain(base)
        .max();
    let mut marker = person;
    marker.extra.insert(TOUCH_PERSON, person_id.to_owned());
    marker.extra.insert(
        TOUCH_BASE_DATE,
        base.map_or_else(String::new, crate::native::dates::Stamp::vault),
    );
    marker.extra.insert(TOUCH_AT, at.vault());
    bin.insert(undo_key(id), (marker, Vec::new()));
    world
        .rows
        .get_mut(&person_key)
        .expect("live Person row was validated above")
        .date = next;
    Ok(Ran {
        ok: true,
        output: json!({"id":id, "touch_id":id}),
        reason: None,
        predicate: None,
        inverse: None,
    })
}

fn undo_key(id: &str) -> String {
    format!("{UNDO_PREFIX}{id}")
}

fn marker_times(
    bin: &BTreeMap<String, (Row, Vec<Edge>)>,
    person_id: &str,
) -> Result<Vec<crate::native::dates::Stamp>, String> {
    Ok(marker_times_with_base(bin, person_id)?
        .into_iter()
        .map(|(_, at)| at)
        .collect())
}

fn marker_times_with_base(
    bin: &BTreeMap<String, (Row, Vec<Edge>)>,
    person_id: &str,
) -> Result<
    Vec<(
        Option<crate::native::dates::Stamp>,
        crate::native::dates::Stamp,
    )>,
    String,
> {
    bin.iter()
        .filter(|(key, (row, _))| {
            key.starts_with(UNDO_PREFIX)
                && row.extra.get(TOUCH_PERSON).map(String::as_str) == Some(person_id)
        })
        .map(|(_, (row, _))| {
            let base = marker_base_date(row)?;
            let at = row
                .extra
                .get(TOUCH_AT)
                .and_then(|value| crate::native::dates::Stamp::parse(value))
                .ok_or_else(|| "error: parked touch start is invalid".to_owned())?;
            Ok((base, at))
        })
        .collect()
}

fn marker_base_date(row: &Row) -> Result<Option<crate::native::dates::Stamp>, String> {
    let value = row
        .extra
        .get(TOUCH_BASE_DATE)
        .ok_or_else(|| "error: parked touch has no base contact date".to_owned())?;
    if value.is_empty() {
        return Ok(None);
    }
    crate::native::dates::Stamp::parse(value)
        .map(Some)
        .ok_or_else(|| "error: parked touch base date is invalid".to_owned())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::native::dates::Stamp;
    use crate::native::world::Val;

    fn world(date: Option<&str>) -> World {
        let mut world = World {
            me: "member".to_owned(),
            zone: "America/Los_Angeles".to_owned(),
            ..World::default()
        };
        world.rows.insert(
            (Kind::Person, "p1".to_owned()),
            Row {
                kind: Kind::Person,
                id: "p1".to_owned(),
                name: "Alex".to_owned(),
                date: date.and_then(Stamp::parse),
                fields: BTreeMap::from([("starred", Val::Bool(false))]),
                trashed: false,
                created: "2026-01-01T00:00:00.000Z".to_owned(),
                updated: "2026-01-01T00:00:00.000Z".to_owned(),
                extra: BTreeMap::new(),
            },
        );
        world
    }

    #[test]
    fn touch_log_matches_worlds_stored_start_projection_and_inverse_restores_prior_date() {
        let mut world = world(Some("2026-11-20"));
        let before = world.rows[&(Kind::Person, "p1".to_owned())].clone();
        let mut bin = BTreeMap::new();
        let logged = apply(
            &mut world,
            &mut bin,
            "2026-11-28T01:30:00.000Z",
            "touch.log",
            &json!({"id":"touch-1","people":["p1"],"kind":"call"}),
        )
        .unwrap();
        assert_eq!(logged.output["touch_id"], "touch-1");
        assert_eq!(
            world.rows[&(Kind::Person, "p1".to_owned())].date,
            Stamp::parse("2026-11-28T01:30")
        );

        let undone = trash_touch(
            &mut world,
            &mut bin,
            "2026-11-28T01:30:00.000Z",
            &json!({"id":"touch-1"}),
        )
        .unwrap()
        .expect("the inverse identifies this parked Touch");
        assert_eq!(undone.output["trashed"], json!(["touch-1"]));
        assert_eq!(
            world.rows[&(Kind::Person, "p1".to_owned())].date,
            before.date
        );
        assert!(
            trash_touch(
                &mut world,
                &mut bin,
                "2026-11-28T01:30:00.000Z",
                &json!({"id":"unknown-touch"}),
            )
            .unwrap()
            .is_none()
        );
    }

    #[test]
    fn backdated_touch_does_not_replace_newer_last_contact_and_refusal_is_atomic() {
        let mut world = world(Some("2026-11-27"));
        let before = world.clone();
        let mut bin = BTreeMap::new();
        apply(
            &mut world,
            &mut bin,
            "2026-11-28T10:00:00.000Z",
            "touch.log",
            &json!({"id":"touch-old","people":["p1"],"kind":"message","starts":"2026-11-15T18:00:00.000Z"}),
        )
        .unwrap();
        assert_eq!(
            world.rows[&(Kind::Person, "p1".to_owned())].date,
            before.rows[&(Kind::Person, "p1".to_owned())].date
        );

        let snapshot = world.clone();
        assert!(
            apply(
                &mut world,
                &mut bin,
                "2026-11-28T10:00:00.000Z",
                "touch.log",
                &json!({"id":"touch-bad","people":["p1","missing"],"kind":"call"}),
            )
            .is_err()
        );
        assert_eq!(world.rows, snapshot.rows);
        assert_eq!(bin.len(), 1);
    }

    #[test]
    fn undo_latest_touch_recomputes_remaining_max_and_preserves_renamed_person() {
        let mut world = world(Some("2026-11-20"));
        let mut bin = BTreeMap::new();
        apply(
            &mut world,
            &mut bin,
            "2026-11-28T10:00:00.000Z",
            "touch.log",
            &json!({"id":"touch-new","people":["p1"],"kind":"call","starts":"2026-11-27T18:00:00Z"}),
        )
        .unwrap();
        apply(
            &mut world,
            &mut bin,
            "2026-11-28T10:01:00.000Z",
            "touch.log",
            &json!({"id":"touch-old","people":["p1"],"kind":"message","starts":"2026-11-15T18:00:00Z"}),
        )
        .unwrap();
        world
            .rows
            .get_mut(&(Kind::Person, "p1".to_owned()))
            .unwrap()
            .name = "Alex Renamed".to_owned();

        trash_touch(
            &mut world,
            &mut bin,
            "2026-11-28T10:02:00.000Z",
            &json!({"id":"touch-new"}),
        )
        .unwrap()
        .expect("the latest parked Touch is recognized");
        let person = &world.rows[&(Kind::Person, "p1".to_owned())];
        assert_eq!(person.name, "Alex Renamed");
        assert_eq!(person.date, Stamp::parse("2026-11-20"));

        trash_touch(
            &mut world,
            &mut bin,
            "2026-11-28T10:03:00.000Z",
            &json!({"id":"touch-old"}),
        )
        .unwrap()
        .expect("the remaining parked Touch is recognized");
        let person = &world.rows[&(Kind::Person, "p1".to_owned())];
        assert_eq!(person.name, "Alex Renamed");
        assert_eq!(person.date, Stamp::parse("2026-11-20"));
        assert!(bin.is_empty());
    }

    #[test]
    fn touch_undo_fails_closed_when_an_untracked_contact_changed_last_contact() {
        let mut world = world(Some("2026-11-20"));
        let mut bin = BTreeMap::new();
        apply(
            &mut world,
            &mut bin,
            "2026-11-28T10:00:00.000Z",
            "touch.log",
            &json!({"id":"touch-1","people":["p1"],"kind":"call"}),
        )
        .unwrap();
        world
            .rows
            .get_mut(&(Kind::Person, "p1".to_owned()))
            .unwrap()
            .date = Stamp::parse("2026-11-29");

        assert!(
            trash_touch(
                &mut world,
                &mut bin,
                "2026-11-28T10:01:00.000Z",
                &json!({"id":"touch-1"}),
            )
            .is_err()
        );
        assert_eq!(
            world.rows[&(Kind::Person, "p1".to_owned())].date,
            Stamp::parse("2026-11-29")
        );
        assert_eq!(bin.len(), 1);
    }
}
