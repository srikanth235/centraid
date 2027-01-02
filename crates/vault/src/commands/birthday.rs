//! `person.set_birthday_alerts`: the one choice that alerts for every birthday, and who is left out
//! of it. It answers with what it replaced, which is its own Undo.

use rusqlite::{Connection, params};
use serde_json::{Value as Json, json};

use crate::alerts::birthdays::{BEFORE_DAYS, Rule};
use crate::commands::entity::lookup_live;
use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency};
use crate::error::Result;
use crate::model::Kind;

#[derive(serde::Deserialize, serde::Serialize)]
struct Choice {
    on: bool,
    minute: i64,
    before_days: Option<i64>,
    people: Vec<Person>,
}

#[derive(serde::Deserialize, serde::Serialize)]
struct Person {
    id: String,
    remind: bool,
}

fn pre_set(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let input: Choice = ctx.parse_input()?;
    if input
        .before_days
        .is_some_and(|days| !BEFORE_DAYS.contains(&days))
    {
        return Ok(Some(
            "The earlier alert can be 1 day, 3 days, 1 week or 2 weeks before.".to_owned(),
        ));
    }
    for person in &input.people {
        match lookup_live(ctx.connection(), &person.id)? {
            Ok(found) if found.kind == Kind::Person => {}
            Ok(found) => return Ok(Some(format!("“{}” is not a person.", found.title))),
            Err(sentence) => return Ok(Some(sentence)),
        }
    }
    Ok(None)
}

fn set(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: Choice = ctx.parse_input()?;
    let connection = ctx.connection();
    let held = Rule::read(connection)?;
    let wants = Rule {
        on: input.on,
        minute: input.minute,
        before_days: input.before_days,
    };
    if wants != held {
        connection.execute(
            "INSERT INTO birthday_alert (id, is_on, minute, before_days) VALUES (1, ?1, ?2, ?3)
             ON CONFLICT (id) DO UPDATE SET is_on = excluded.is_on, minute = excluded.minute,
                                            before_days = excluded.before_days",
            params![wants.on, wants.minute, wants.before_days],
        )?;
        connection.execute("DELETE FROM birthday_snooze", [])?;
    }
    let mut leave_out = connection.prepare_cached(
        "INSERT INTO birthday_alert_off (person_id) VALUES (?1) ON CONFLICT DO NOTHING",
    )?;
    let mut include =
        connection.prepare_cached("DELETE FROM birthday_alert_off WHERE person_id = ?1")?;
    let mut before = Vec::new();
    for person in input.people {
        let id = crate::id::parse_id_bytes(&person.id)?;
        let moved = if person.remind {
            include.execute([id])?
        } else {
            leave_out.execute([id])?
        };
        if moved > 0 {
            before.push(Person {
                id: person.id,
                remind: !person.remind,
            });
        }
    }
    if wants == held && before.is_empty() {
        return Ok(json!({ "changed": false }));
    }
    before.reverse();
    Ok(json!({
        "changed": true,
        "replaced": Choice {
            on: held.on,
            minute: held.minute,
            before_days: held.before_days,
            people: before,
        }
    }))
}

/// Move the birthday alert of a person until `until`. A snooze that has passed is dropped here, so
/// the table holds only those still waiting.
pub(super) fn snooze(connection: &Connection, person: &str, until: i64, now: i64) -> Result<()> {
    connection.execute("DELETE FROM birthday_snooze WHERE until < ?1", [now])?;
    connection.execute(
        "INSERT INTO birthday_snooze (person_id, until) VALUES (?1, ?2)
         ON CONFLICT (person_id) DO UPDATE SET until = excluded.until",
        params![crate::id::parse_id_bytes(person)?, until],
    )?;
    Ok(())
}

/// Two people who are one keep the choice made about the birthday that stays.
pub(super) fn merge(connection: &Connection, loser: &str, winner: &str) -> Result<()> {
    let ids = params![
        crate::id::parse_id_bytes(loser)?,
        crate::id::parse_id_bytes(winner)?
    ];
    let theirs: bool = connection.query_row(
        "SELECT EXISTS (SELECT 1 FROM person_date WHERE person_id = ?1 AND kind = 'birthday')
            AND NOT EXISTS (SELECT 1 FROM person_date WHERE person_id = ?2 AND kind = 'birthday')",
        ids,
        |row| row.get(0),
    )?;
    if theirs {
        for table in ["birthday_alert_off", "birthday_snooze"] {
            connection.execute(
                &format!("DELETE FROM {table} WHERE person_id = ?1"),
                [ids[1]],
            )?;
            connection.execute(
                &format!("UPDATE {table} SET person_id = ?2 WHERE person_id = ?1"),
                ids,
            )?;
        }
    }
    Ok(())
}

pub fn definitions() -> Vec<CommandDefinition> {
    vec![CommandDefinition::plain(
        "person.set_birthday_alerts",
        "person",
        r#"{
          "type": "object",
          "required": ["on", "minute", "before_days", "people"],
          "additionalProperties": false,
          "properties": {
            "on": { "type": "boolean" },
            "minute": { "type": "integer", "minimum": 0, "maximum": 1439,
              "description": "When it sounds on the day, in minutes after midnight." },
            "before_days": { "type": ["integer", "null"],
              "description": "An earlier alert too: 1, 3, 7 or 14 days before; null is none." },
            "people": { "type": "array", "maxItems": 1000,
              "description": "Only the people to change: remind false leaves one out.",
              "items": {
                "type": "object",
                "required": ["id", "remind"],
                "additionalProperties": false,
                "properties": {
                  "id": { "type": "string", "minLength": 1 },
                  "remind": { "type": "boolean" }
                }
              } }
          }
        }"#,
        Idempotency::Idempotent,
        &[CommandCondition {
            predicate: "the_lead_is_offered_and_the_people_are_here",
            check: pre_set,
        }],
        set,
    )]
}
