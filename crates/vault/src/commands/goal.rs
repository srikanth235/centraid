use rusqlite::params;
use serde::Deserialize;
use serde_json::{Value as Json, json};

use super::{
    CommandCondition, CommandCtx, CommandDefinition, Idempotency,
    entity::{self, STALE_GUARD, with_rev},
    money,
};
use crate::{
    error::Result,
    id::parse_id_bytes,
    model::{Kind, is_minted_id},
};

#[derive(Deserialize)]
struct Plan {
    id: String,
    title: String,
    account_id: String,
    currency: String,
    target_minor: i64,
    by_day: Option<String>,
    starting_minor: i64,
    monthly_minor: Option<i64>,
}

#[derive(Deserialize)]
struct Deposit {
    id: String,
    entry_id: String,
    day: String,
    amount_minor: i64,
}

fn check_plan(ctx: &CommandCtx<'_, '_>, new: bool) -> Result<Option<String>> {
    let plan: Plan = ctx.parse_input()?;
    let db = ctx.connection();
    if new {
        if !is_minted_id(&plan.id) || !money::is_free(db, &plan.id)? {
            return Ok(Some("Use a new identifier for this goal.".into()));
        }
    } else if !money::is_live(db, &plan.id, Kind::Goal)? {
        return Ok(Some("Choose a goal that is still here.".into()));
    }
    if money::squash(&plan.title).is_empty() {
        return Ok(Some("Give the goal a name.".into()));
    }
    if plan.target_minor <= 0
        || plan.starting_minor < 0
        || plan.monthly_minor.is_some_and(|v| v <= 0)
    {
        return Ok(Some(
            "Enter a positive target and monthly amount, and start from zero or more.".into(),
        ));
    }
    if let Some(ref by) = plan.by_day
        && !money::is_day(db, by)?
    {
        return Ok(Some("Choose a real date for this goal.".into()));
    }
    if !money::is_live(db, &plan.account_id, Kind::Account)? {
        return Ok(Some("Choose an account that is still here.".into()));
    }
    let matches: bool = db.query_row(
        "SELECT currency=?2 FROM account WHERE id=?1",
        params![parse_id_bytes(&plan.account_id)?, plan.currency],
        |r| r.get(0),
    )?;
    if !matches {
        return Ok(Some(
            "Use the currency of the account holding this goal.".into(),
        ));
    }
    if !new {
        if let Some(sentence) =
            entity::home_refusal(db, Kind::Goal, Some(&plan.id), Some(&plan.account_id))?
        {
            return Ok(Some(sentence));
        }
        return check_total(ctx, &plan.id, Some(plan.starting_minor), 0);
    }
    Ok(None)
}

fn check_total(
    ctx: &CommandCtx<'_, '_>,
    id: &str,
    start: Option<i64>,
    change: i64,
) -> Result<Option<String>> {
    let db = ctx.connection();
    let (opening,net):(i64,i64)=db.query_row(
        "SELECT starting_minor, COALESCE((SELECT sum(amount_minor) FROM goal_entry WHERE goal_id=?1),0)
          FROM goal WHERE id=?1",[parse_id_bytes(id)?],|r|Ok((r.get(0)?,r.get(1)?)))?;
    let Some(after) = net
        .checked_add(change)
        .and_then(|n| start.unwrap_or(opening).checked_add(n))
    else {
        return Ok(Some(
            "This amount would make the goal total too large.".into(),
        ));
    };
    Ok(money::unless(
        after >= 0,
        "You cannot take more out of a goal than you have put in.",
    ))
}

fn check_entry(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let entry: Deposit = ctx.parse_input()?;
    let db = ctx.connection();
    if !money::is_live(db, &entry.id, Kind::Goal)? {
        return Ok(Some("Choose a goal that is still here.".into()));
    }
    if !money::is_day(db, &entry.day)? || entry.amount_minor == 0 {
        return Ok(Some(
            "Enter a date and a nonzero amount for this entry.".into(),
        ));
    }
    if !is_minted_id(&entry.entry_id)
        || db.query_row(
            "SELECT EXISTS(SELECT 1 FROM goal_entry WHERE goal_id=?1 AND entry_id=?2)",
            params![parse_id_bytes(&entry.id)?, parse_id_bytes(&entry.entry_id)?],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Ok(Some("Use a new identifier for this entry.".into()));
    }
    check_total(ctx, &entry.id, None, entry.amount_minor)
}

fn save_plan(ctx: &CommandCtx<'_, '_>, new: bool) -> Result<Json> {
    let plan: Plan = ctx.parse_input()?;
    let id = &plan.id;
    let title = money::squash(&plan.title);
    let values = params![
        parse_id_bytes(id)?,
        plan.target_minor,
        plan.by_day,
        plan.starting_minor,
        plan.monthly_minor
    ];
    if new {
        ctx.insert_entity_in(id, Kind::Goal, &title, Some(&plan.account_id))?;
        ctx.connection().execute("INSERT INTO goal(id,target_minor,by_day,starting_minor,monthly_minor) VALUES(?1,?2,?3,?4,?5)",values)?;
        Ok(json!({"id":id}))
    } else {
        let moved = entity::move_home(ctx, id, Some(&plan.account_id))?;
        let renamed = entity::rename(ctx, id, &title)?;
        let changed=ctx.connection().execute("UPDATE goal SET target_minor=?2,by_day=?3,starting_minor=?4,monthly_minor=?5 WHERE id=?1 AND (target_minor,by_day,starting_minor,monthly_minor) IS NOT (?2,?3,?4,?5)",values)?>0;
        if changed {
            ctx.touch(id)?;
        }
        with_rev(
            ctx,
            id,
            json!({"id":id,"changed":changed || moved || renamed}),
        )
    }
}

fn record(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let entry: Deposit = ctx.parse_input()?;
    ctx.connection().execute(
        "INSERT INTO goal_entry(goal_id,entry_id,day,amount_minor) VALUES(?1,?2,?3,?4)",
        params![
            parse_id_bytes(&entry.id)?,
            parse_id_bytes(&entry.entry_id)?,
            entry.day,
            entry.amount_minor
        ],
    )?;
    ctx.touch(&entry.id)?;
    with_rev(
        ctx,
        &entry.id,
        json!({"id":entry.id,"entry_id":entry.entry_id}),
    )
}

pub fn definitions() -> Vec<CommandDefinition> {
    const NEW: &[CommandCondition] = &[CommandCondition {
        predicate: "new_goal_has_a_name_and_account",
        check: |ctx| check_plan(ctx, true),
    }];
    const EDIT: &[CommandCondition] = &[
        STALE_GUARD[0],
        STALE_GUARD[1],
        CommandCondition {
            predicate: "goal_stays_in_one_currency",
            check: |ctx| check_plan(ctx, false),
        },
    ];
    const RECORD: &[CommandCondition] = &[
        STALE_GUARD[0],
        STALE_GUARD[1],
        CommandCondition {
            predicate: "goal_has_the_amount_to_take",
            check: check_entry,
        },
    ];
    vec![
        CommandDefinition::plain(
            "goal.add",
            "goal",
            r#"{
  "type": "object",
  "required": [
    "id",
    "account_id",
    "currency",
    "title",
    "target_minor",
    "starting_minor"
  ],
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1
    },
    "account_id": {
      "type": "string",
      "minLength": 1
    },
    "currency": {
      "type": "string",
      "minLength": 3,
      "maxLength": 3
    },
    "title": {
      "type": "string",
      "minLength": 1,
      "maxLength": 100
    },
    "target_minor": {
      "type": "integer"
    },
    "starting_minor": {
      "type": "integer"
    },
    "by_day": {
      "type": [
        "string",
        "null"
      ]
    },
    "monthly_minor": {
      "type":"integer"
    }
  }
}"#,
            Idempotency::Once,
            NEW,
            |ctx| save_plan(ctx, true),
        ),
        CommandDefinition::plain(
            "goal.edit",
            "goal",
            r#"{
  "type": "object",
  "required": [
    "id",
    "account_id",
    "currency",
    "title",
    "target_minor",
    "starting_minor"
  ],
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string",
      "minLength": 1
    },
    "account_id": {
      "type": "string",
      "minLength": 1
    },
    "currency": {
      "type": "string",
      "minLength": 3,
      "maxLength": 3
    },
    "title": {
      "type": "string",
      "minLength": 1,
      "maxLength": 100
    },
    "target_minor": {
      "type": "integer"
    },
    "starting_minor": {
      "type": "integer"
    },
    "by_day": {
      "type": [
        "string",
        "null"
      ]
    },
    "monthly_minor": {
      "type":"integer"
    },
    "expected_rev": {
      "type": "integer",
      "minimum": 0
    }
  }
}"#,
            Idempotency::Once,
            EDIT,
            |ctx| save_plan(ctx, false),
        ),
        CommandDefinition::plain(
            "goal.record",
            "goal",
            r#"{
  "type": "object",
  "required": [
    "id",
    "entry_id",
    "day",
    "amount_minor"
  ],
  "additionalProperties": false,
  "properties": {
    "id": {
      "type": "string"
    },
    "entry_id": {
      "type": "string"
    },
    "day": {
      "type": "string"
    },
    "amount_minor": {
      "type": "integer"
    },
    "expected_rev": {
      "type": "integer",
      "minimum": 0
    }
  }
}"#,
            Idempotency::Once,
            RECORD,
            record,
        ),
    ]
}
