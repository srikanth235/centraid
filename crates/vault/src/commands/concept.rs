//! `concept.merge`: two names of one kind that are one (a tag, a category, a kind of workout or
//! touch, a relation, a list, a notebook). Everything that named the one that goes names the one
//! that stays, and then the one that goes is purged: the edges and links it was on, the parts of
//! lines filed under it, its rules and budgets, the workouts and touches of its kind, the headings
//! of a task list, the filters that look for it, the concepts inside it and what is homed in it.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::{Value as Json, json};

use crate::commands::entity::{lookup_live, purge_one, repoint_homes};
use crate::commands::{
    CommandCondition, CommandCtx, CommandDefinition, Idempotency, task_filter, txn,
};
use crate::error::Result;
use crate::links;
use crate::model::Kind;

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum BudgetResolution {
    Source,
    Destination,
    Combine,
}

#[derive(Debug, Deserialize)]
struct BudgetChoice {
    month: String,
    #[serde(default)]
    currency: Option<String>,
    choice: BudgetResolution,
    carry: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct MergeInput {
    from: String,
    into: String,
    #[serde(default)]
    budget_choices: Vec<BudgetChoice>,
}

#[derive(Debug)]
struct BudgetConflict {
    month: String,
    currency: String,
    source_amount: i64,
    source_carry: bool,
    destination_amount: i64,
    destination_carry: bool,
}

const fn is_merged(kind: Kind) -> bool {
    kind.is_concept() || matches!(kind, Kind::List | Kind::TaskList | Kind::Notebook)
}

fn default_merge_currency(connection: &rusqlite::Connection) -> Result<String> {
    use rusqlite::OptionalExtension;
    Ok(connection
        .query_row("SELECT currency FROM vault WHERE id = 1", [], |row| {
            row.get::<_, String>(0)
        })
        .optional()?
        .unwrap_or_else(|| "USD".to_owned()))
}

fn budget_conflicts(
    connection: &rusqlite::Connection,
    source: &str,
    destination: &str,
) -> Result<Vec<BudgetConflict>> {
    let source_bytes = crate::id::parse_id_bytes(source)?;
    let destination_bytes = crate::id::parse_id_bytes(destination)?;
    Ok(connection
        .prepare_cached(
            "SELECT source.month, source.currency, source.amount_minor, source.carry, \
                    destination.amount_minor, destination.carry \
               FROM budget source JOIN budget destination \
                 ON destination.month = source.month \
                AND destination.currency = source.currency \
                AND destination.category_id = ?2 \
              WHERE source.category_id = ?1 ORDER BY source.month, source.currency",
        )?
        .query_map(rusqlite::params![source_bytes, destination_bytes], |row| {
            Ok(BudgetConflict {
                month: row.get(0)?,
                currency: row.get(1)?,
                source_amount: row.get(2)?,
                source_carry: row.get(3)?,
                destination_amount: row.get(4)?,
                destination_carry: row.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?)
}

fn budget_choice_refusal(
    connection: &rusqlite::Connection,
    source: &str,
    destination: &str,
    choices: &[BudgetChoice],
) -> Result<Option<String>> {
    let conflicts = budget_conflicts(connection, source, destination)?;
    let default_currency = default_merge_currency(connection)?;
    let mut by_key = BTreeMap::new();
    for choice in choices {
        let currency = choice.currency.as_deref().unwrap_or(&default_currency);
        if by_key
            .insert((choice.month.as_str(), currency), choice)
            .is_some()
        {
            return Ok(Some(format!(
                "The budget choice for {} ({currency}) appears more than once.",
                choice.month
            )));
        }
    }
    let conflict_keys: BTreeSet<(&str, &str)> = conflicts
        .iter()
        .map(|row| (row.month.as_str(), row.currency.as_str()))
        .collect();
    for row in &conflicts {
        let Some(choice) = by_key.get(&(row.month.as_str(), row.currency.as_str())) else {
            return Ok(Some(format!(
                "The budgets for {} ({}) overlap. Choose the source budget, the destination budget, or combine them.",
                row.month, row.currency
            )));
        };
        match choice.choice {
            BudgetResolution::Combine => {
                if row
                    .source_amount
                    .checked_add(row.destination_amount)
                    .is_none()
                {
                    return Ok(Some(format!(
                        "The combined budget for {} ({}) is too large. Check both amounts.",
                        row.month, row.currency
                    )));
                }
                if row.source_carry != row.destination_carry && choice.carry.is_none() {
                    return Ok(Some(format!(
                        "Combining the budgets for {} ({}) also needs a carry choice.",
                        row.month, row.currency
                    )));
                }
            }
            BudgetResolution::Source | BudgetResolution::Destination if choice.carry.is_some() => {
                return Ok(Some(format!(
                    "The carry choice for {} ({}) only applies when combining budgets.",
                    row.month, row.currency
                )));
            }
            _ => {}
        }
    }
    if let Some(extra) = choices.iter().find(|choice| {
        let currency = choice.currency.as_deref().unwrap_or(&default_currency);
        !conflict_keys.contains(&(choice.month.as_str(), currency))
    }) {
        return Ok(Some(format!(
            "There is no overlapping budget for {} ({}) to resolve.",
            extra.month,
            extra.currency.as_deref().unwrap_or(&default_currency)
        )));
    }
    Ok(None)
}

fn apply_budget_choices(
    connection: &rusqlite::Connection,
    source: &str,
    destination: &str,
    choices: &[BudgetChoice],
) -> Result<()> {
    let source_bytes = crate::id::parse_id_bytes(source)?;
    let destination_bytes = crate::id::parse_id_bytes(destination)?;
    let default_currency = default_merge_currency(connection)?;
    let conflicts = budget_conflicts(connection, source, destination)?;
    let by_key: BTreeMap<(&str, &str), &BudgetChoice> = choices
        .iter()
        .map(|choice| {
            (
                (
                    choice.month.as_str(),
                    choice.currency.as_deref().unwrap_or(&default_currency),
                ),
                choice,
            )
        })
        .collect();
    connection.execute(
        "UPDATE budget SET category_id = ?2 \
          WHERE category_id = ?1 AND NOT EXISTS ( \
            SELECT 1 FROM budget destination \
             WHERE destination.category_id = ?2 AND destination.month = budget.month \
               AND destination.currency = budget.currency)",
        rusqlite::params![source_bytes, destination_bytes],
    )?;
    for conflict in conflicts {
        let choice = by_key
            .get(&(conflict.month.as_str(), conflict.currency.as_str()))
            .expect("preflight resolved every budget conflict");
        match choice.choice {
            BudgetResolution::Source => {
                connection.execute(
                    "DELETE FROM budget WHERE category_id = ?1 AND month = ?2 AND currency = ?3",
                    rusqlite::params![
                        destination_bytes,
                        conflict.month.as_str(),
                        conflict.currency.as_str()
                    ],
                )?;
                connection.execute(
                    "UPDATE budget SET category_id = ?2 WHERE category_id = ?1 AND month = ?3 AND currency = ?4",
                    rusqlite::params![source_bytes, destination_bytes, conflict.month.as_str(), conflict.currency.as_str()],
                )?;
            }
            BudgetResolution::Destination => {
                connection.execute(
                    "DELETE FROM budget WHERE category_id = ?1 AND month = ?2 AND currency = ?3",
                    rusqlite::params![
                        source_bytes,
                        conflict.month.as_str(),
                        conflict.currency.as_str()
                    ],
                )?;
            }
            BudgetResolution::Combine => {
                let amount = conflict
                    .source_amount
                    .checked_add(conflict.destination_amount)
                    .expect("preflight checked the combined amount");
                let carry = choice.carry.unwrap_or(conflict.destination_carry);
                connection.execute(
                    "UPDATE budget SET amount_minor = ?1, carry = ?2 \
                      WHERE category_id = ?3 AND month = ?4 AND currency = ?5",
                    rusqlite::params![
                        amount,
                        i64::from(carry),
                        destination_bytes,
                        conflict.month,
                        conflict.currency
                    ],
                )?;
                connection.execute(
                    "DELETE FROM budget WHERE category_id = ?1 AND month = ?2 AND currency = ?3",
                    rusqlite::params![
                        source_bytes,
                        conflict.month.as_str(),
                        conflict.currency.as_str()
                    ],
                )?;
            }
        }
    }
    Ok(())
}

fn pre_merge(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let (from, into) = (ctx.required_str("from")?, ctx.required_str("into")?);
    if from == into {
        return Ok(Some("Choose two different items.".to_owned()));
    }
    let mut kinds = Vec::new();
    for id in [from, into] {
        let found = match lookup_live(ctx.connection(), id)? {
            Ok(found) => found,
            Err(sentence) => return Ok(Some(sentence)),
        };
        if !is_merged(found.kind) {
            return Ok(Some(format!(
                "“{}” is a {}, which can’t be merged.",
                found.title,
                found.kind.noun()
            )));
        }
        kinds.push(found.kind);
    }
    if kinds[0] != kinds[1] {
        return Ok(Some(format!(
            "a {} can only be merged into another {}",
            kinds[0].noun(),
            kinds[0].noun()
        )));
    }
    if kinds[0] == Kind::Category {
        let input: MergeInput = ctx.parse_input()?;
        if let Some(sentence) =
            budget_choice_refusal(ctx.connection(), from, into, &input.budget_choices)?
        {
            return Ok(Some(sentence));
        }
    }
    Ok(None)
}

/// A task that changes list leaves its heading, so a merge puts each back under its own.
fn tasks_under_headings(
    connection: &rusqlite::Connection,
    list: [u8; 16],
) -> Result<Vec<(Vec<u8>, Vec<u8>)>> {
    Ok(connection
        .prepare_cached(
            "SELECT t.id, t.section_id FROM task_section s JOIN task t ON t.section_id = s.id
              WHERE s.list_id = ?1",
        )?
        .query_map([list], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?)
}

fn merge(ctx: &CommandCtx<'_, '_>) -> Result<Json> {
    let input: MergeInput = ctx.parse_input()?;
    let (loser, winner) = (input.from.as_str(), input.into.as_str());
    let loser_bytes = crate::id::parse_id_bytes(loser)?;
    let winner_bytes = crate::id::parse_id_bytes(winner)?;
    let connection = ctx.connection();
    let kind = lookup_live(connection, loser)?
        .map_err(|sentence| crate::error::VaultError::Invariant { context: sentence })?
        .kind;
    let named: Vec<String> = connection
        .prepare_cached("SELECT from_id FROM edge WHERE to_id = ?1 OR label_id = ?1")?
        .query_map([loser_bytes], |row| crate::id::get_id(row, 0))?
        .collect::<rusqlite::Result<_>>()?;
    match kind {
        Kind::Category => {
            txn::refile_parts_into(ctx, loser, winner)?;
            apply_budget_choices(connection, loser, winner, &input.budget_choices)?;
            connection.execute(
                "UPDATE money_repeat_term SET category_id=?2 WHERE category_id=?1",
                rusqlite::params![loser_bytes, winner_bytes],
            )?;
            connection.execute(
                "UPDATE rule SET category_id = ?2 WHERE category_id = ?1",
                rusqlite::params![loser_bytes, winner_bytes],
            )?;
        }
        Kind::WorkoutKind | Kind::TouchKind => {
            connection.execute(
                "UPDATE activity SET type_id = ?2 WHERE type_id = ?1",
                rusqlite::params![loser_bytes, winner_bytes],
            )?;
        }
        _ => {}
    }
    let repointed = links::repoint(connection, loser, winner)?;
    if kind == Kind::Tag {
        let loser_title = lookup_live(connection, loser)?
            .map_err(|sentence| crate::error::VaultError::Invariant { context: sentence })?
            .title;
        let winner_title = lookup_live(connection, winner)?
            .map_err(|sentence| crate::error::VaultError::Invariant { context: sentence })?
            .title;
        crate::commands::note::retag_notes(ctx, winner, &loser_title, Some(&winner_title))?;
    }
    task_filter::repoint(ctx, kind, loser_bytes, winner_bytes)?;
    let under_headings = tasks_under_headings(connection, loser_bytes)?;
    let homed = repoint_homes(ctx, loser, winner)?;
    connection.execute(
        "UPDATE task_section SET list_id = ?2, position = position
           + (SELECT COALESCE(MAX(position), 0) + 1 FROM task_section WHERE list_id = ?2)
          WHERE list_id = ?1",
        rusqlite::params![loser_bytes, winner_bytes],
    )?;
    let mut keep_heading =
        connection.prepare_cached("UPDATE task SET section_id = ?2 WHERE id = ?1")?;
    for (task, heading) in under_headings {
        keep_heading.execute(rusqlite::params![task, heading])?;
    }
    let mut purged = Vec::new();
    purge_one(ctx, loser, &mut purged)?;
    for id in named {
        ctx.mark_for_index(&id);
    }
    ctx.touch(winner)?;
    ctx.mark_for_index(winner);
    Ok(json!({
        "into": winner,
        "edges": repointed.edges,
        "homed": homed,
    }))
}

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    let mut merge = CommandDefinition::plain(
        "concept.merge",
        "concept",
        r#"{
          "type": "object",
          "required": ["from", "into"],
          "additionalProperties": false,
          "properties": {
            "from": { "type": "string", "minLength": 1 },
            "into": { "type": "string", "minLength": 1 },
            "budget_choices": { "type": "array", "items": {
              "type": "object", "required": ["month", "choice"], "additionalProperties": false,
              "properties": {
                "month": { "type": "string", "pattern": "^[0-9]{4}-[0-9]{2}$" },
                "currency": { "type": "string", "pattern": "^[A-Z]{3}$" },
                "choice": { "type": "string", "enum": ["source", "destination", "combine"] },
                "carry": { "type": "boolean" }
              }
            } }
          }
        }"#,
        Idempotency::Once,
        &[CommandCondition {
            predicate: "both_are_words_of_one_kind",
            check: pre_merge,
        }],
        merge,
    );
    merge.risk = crate::commands::Risk::Medium;
    merge.confirm = true;
    vec![merge]
}
