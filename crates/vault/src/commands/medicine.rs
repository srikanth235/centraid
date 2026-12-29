use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{CommandCtx, CommandDefinition, Idempotency, entity, health_log};
use crate::error::Result;
use crate::id::parse_id_bytes;
use crate::model::Kind;
use crate::time::recurrence::{ExpandInput, Semantics, expand};
use crate::time::rrule::{self, Freq};
use crate::time::zone::{FireZone, add_wall_days, parse_wall_iso, wall_iso};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub starts_on: String,
    pub dose: String,
    pub note: Option<String>,
    pub rule: String,
    pub times: Vec<String>,
    pub supply: Option<i64>,
}

impl Plan {
    pub fn on(&self, day: &str) -> bool {
        let Some(date) = parse_wall_iso(day) else {
            return false;
        };
        let end = wall_iso(add_wall_days(date, 1), false);
        !expand(
            &ExpandInput::new(&self.rule, &self.starts_on, day, &end)
                .with_semantics(Semantics::AllDay)
                .at_most(1),
        )
        .is_empty()
    }

    fn validate(&mut self) -> Result<()> {
        if !health_log::day(&self.starts_on) {
            return Err(health_log::refuse("Choose a real start day."));
        }
        if self.dose.trim().is_empty() || self.dose.chars().count() > 200 {
            return Err(health_log::refuse("Enter a dose of up to 200 characters."));
        }
        if self
            .note
            .as_ref()
            .is_some_and(|note| note.chars().count() > 4096)
        {
            return Err(health_log::refuse("Shorten the medicine note."));
        }
        if self.rule.len() > 300
            || !rrule::parse(&self.rule).is_some_and(|r| {
                matches!(r.freq, Freq::Daily | Freq::Weekly)
                    && (1..=366).contains(&r.interval)
                    && r.count.is_none()
                    && r.until.is_none()
                    && r.by_month.is_empty()
                    && r.by_month_day.is_empty()
                    && r.by_year_day.is_empty()
                    && r.by_week_no.is_empty()
                    && r.by_set_pos.is_empty()
            })
        {
            return Err(health_log::refuse(
                "Choose a daily or weekly repeat and the days to take it.",
            ));
        }
        self.times.sort();
        if !(1..=24).contains(&self.times.len())
            || self.times.windows(2).any(|pair| pair[0] == pair[1])
            || self.times.iter().any(|time| {
                time.len() != 5 || health_log::instant(&format!("2000-01-01T{time}Z")).is_none()
            })
        {
            return Err(health_log::refuse(
                "Choose up to 24 different times in the day.",
            ));
        }
        if self.supply.is_some_and(|n| !(0..=1_000_000).contains(&n)) {
            return Err(health_log::refuse("Enter the number you have left."));
        }
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Dose {
    pub day: String,
    pub slot: String,
    pub status: String,
    pub at: String,
}

impl Dose {
    fn validate(&self, plans: &[Plan]) -> Result<i64> {
        if !health_log::day(&self.day)
            || !plans
                .iter()
                .rev()
                .find(|p| p.starts_on <= self.day)
                .is_some_and(|plan| plan.on(&self.day) && plan.times.contains(&self.slot))
        {
            return Err(health_log::refuse(
                "Choose a dose on the medicine plan for that day.",
            ));
        }
        if !matches!(self.status.as_str(), "taken" | "skipped") {
            return Err(health_log::refuse("Choose Taken or Skip."));
        }
        health_log::instant(&self.at)
            .filter(|at| *at >= 0)
            .ok_or_else(|| health_log::refuse("Enter when the dose was taken or skipped."))
    }
}

fn put_plan(db: &Connection, id: [u8; 16], plan: &Plan) -> Result<()> {
    db.execute("INSERT INTO medicine_plan(medicine_id,starts_on,dose,note,rule,times,supply)
        VALUES (?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(medicine_id,starts_on) DO UPDATE SET
        dose=excluded.dose,note=excluded.note,rule=excluded.rule,times=excluded.times,supply=excluded.supply",
        params![id,plan.starts_on,plan.dose,plan.note,plan.rule,json!(plan.times).to_string(),plan.supply])?;
    Ok(())
}

fn put_dose(db: &Connection, id: [u8; 16], dose: &Dose, at: i64) -> Result<()> {
    db.execute(
        "INSERT INTO medicine_dose(medicine_id,day,slot,status,at) VALUES (?1,?2,?3,?4,?5)",
        params![id, dose.day, dose.slot, dose.status, at],
    )?;
    Ok(())
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub id: String,
    pub name: String,
    pub low_at: Option<i64>,
    pub plans: Vec<Plan>,
    pub doses: Vec<Dose>,
}

impl Record {
    pub fn create(mut self, ctx: &CommandCtx<'_, '_>) -> Result<Value> {
        if self.name.trim().is_empty() || self.name.chars().count() > 200 {
            return Err(health_log::refuse(
                "Enter a medicine name of up to 200 characters.",
            ));
        }
        if self.plans.is_empty()
            || self
                .plans
                .windows(2)
                .any(|p| p[0].starts_on >= p[1].starts_on)
        {
            return Err(health_log::refuse(
                "Choose one medicine plan for each start day.",
            ));
        }
        if self
            .low_at
            .is_some_and(|n| !(0..=1_000_000).contains(&n) || self.plans[0].supply.is_none())
        {
            return Err(health_log::refuse(
                "Enter your supply before choosing a low supply reminder.",
            ));
        }
        for plan in &mut self.plans {
            plan.validate()?;
        }
        let mut slots = BTreeSet::new();
        let mut stamps = Vec::new();
        for dose in &self.doses {
            if !slots.insert((&dose.day, &dose.slot)) {
                return Err(health_log::refuse("This dose is already recorded."));
            }
            stamps.push(dose.validate(&self.plans)?);
        }
        health_log::new_id(ctx, &self.id)?;
        let id = parse_id_bytes(&self.id)?;
        ctx.insert_entity_as(&self.id, Kind::Medicine, self.name.trim())?;
        ctx.connection().execute(
            "INSERT INTO medicine(id,low_at) VALUES (?1,?2)",
            params![id, self.low_at],
        )?;
        for plan in &self.plans {
            put_plan(ctx.connection(), id, plan)?;
        }
        for (dose, stamp) in self.doses.iter().zip(stamps) {
            put_dose(ctx.connection(), id, dose, stamp)?;
        }
        health_log::saved(ctx, &self.id)
    }
}

fn add(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    Record {
        id: ctx.required_str("id")?.into(),
        name: ctx.required_str("name")?.into(),
        low_at: ctx.input["low_at"].as_i64(),
        plans: vec![health_log::parse(&ctx.input["plan"])?],
        doses: vec![],
    }
    .create(ctx)
}

fn edit(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let id = ctx.required_str("id")?;
    let key = health_log::live(ctx, id, Kind::Medicine)?;
    let mut plan: Plan = health_log::parse(&ctx.input["plan"])?;
    plan.validate()?;
    let vault_zone: Option<String> =
        ctx.connection()
            .query_row("SELECT zone FROM vault WHERE id=1", [], |row| row.get(0))?;
    let zone = FireZone::resolve(ctx.optional_str("zone"), vault_zone.as_deref())
        .map_err(|_| health_log::refuse("Choose a time zone for this medicine."))?;
    let today = wall_iso(zone.zoned_parts(ctx.now_ms), false);
    let taken: bool = ctx.connection().query_row(
        "SELECT EXISTS(SELECT 1 FROM medicine_dose WHERE medicine_id=?1 AND day>=?2)",
        params![key, plan.starts_on],
        |row| row.get(0),
    )?;
    if plan.starts_on <= today || taken {
        return Err(health_log::refuse(
            "Choose a future day after the last recorded dose.",
        ));
    }
    ctx.connection().execute(
        "DELETE FROM medicine_plan WHERE medicine_id=?1 AND starts_on>?2",
        params![key, plan.starts_on],
    )?;
    put_plan(ctx.connection(), key, &plan)?;
    ctx.touch(id)?;
    health_log::saved(ctx, id)
}

pub fn plan_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<Plan> {
    Ok(Plan {
        starts_on: row.get("starts_on")?,
        dose: row.get("dose")?,
        note: row.get("note")?,
        rule: row.get("rule")?,
        times: health_log::column(row, "times")?,
        supply: row.get("supply")?,
    })
}

fn record(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let id = ctx.required_str("id")?;
    let key = health_log::live(ctx, id, Kind::Medicine)?;
    let dose: Dose = health_log::parse(&ctx.input["dose"])?;
    let plan=ctx.connection().query_row(
        "SELECT * FROM medicine_plan WHERE medicine_id=?1 AND starts_on<=?2 ORDER BY starts_on DESC LIMIT 1",
        params![key,dose.day],plan_of
    ).optional()?;
    let at = dose.validate(plan.as_slice())?;
    let already: bool = ctx.connection().query_row(
        "SELECT EXISTS(SELECT 1 FROM medicine_dose WHERE medicine_id=?1 AND day=?2 AND slot=?3)",
        params![key, dose.day, dose.slot],
        |row| row.get(0),
    )?;
    if already {
        return Err(health_log::refuse("This dose is already recorded."));
    }
    put_dose(ctx.connection(), key, &dose, at)?;
    ctx.touch(id)?;
    health_log::saved(ctx, id)
}

pub fn definitions() -> Vec<CommandDefinition> {
    vec![
        CommandDefinition::plain(
            "medicine.add",
            "medicine",
            r#"{"type":"object","required":["id","name","plan"],"additionalProperties":false,"properties":{
          "id":{"type":"string"},"name":{"type":"string"},"low_at":{"type":"integer","minimum":0,"maximum":1000000},"plan":{"type":"object"}
        }}"#,
            Idempotency::Once,
            &[],
            add,
        ),
        CommandDefinition::plain(
            "medicine.edit",
            "medicine",
            r#"{"type":"object","required":["id","expected_rev","plan"],"additionalProperties":false,"properties":{
          "id":{"type":"string"},"expected_rev":{"type":"integer","minimum":0},"zone":{"type":"string"},"plan":{"type":"object"}
        }}"#,
            Idempotency::Idempotent,
            &entity::STALE_GUARD,
            edit,
        ),
        CommandDefinition::plain(
            "medicine.record",
            "medicine",
            r#"{"type":"object","required":["id","expected_rev","dose"],"additionalProperties":false,"properties":{
          "id":{"type":"string"},"expected_rev":{"type":"integer","minimum":0},"dose":{"type":"object"}
        }}"#,
            Idempotency::Once,
            &entity::STALE_GUARD,
            record,
        ),
    ]
}
