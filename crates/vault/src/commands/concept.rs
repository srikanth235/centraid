//! `concept.merge`: two words of one kind that are one (a tag, a category, a kind of workout or
//! touch, a relation). Everything that named the one that goes names the one that stays, and then
//! the one that goes is purged: the edges and links it was on, the parts of lines filed under it,
//! its rules and budgets, the workouts and touches of its kind, the concepts inside it and what is
//! homed in it.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::{Value as Json, json};

use crate::commands::entity::{lookup_live, purge_one, repoint_homes};
use crate::commands::{CommandCondition, CommandCtx, CommandDefinition, Idempotency, txn};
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
    source_amount: i64,
    source_carry: bool,
    destination_amount: i64,
    destination_carry: bool,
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
            "SELECT source.month, source.amount_minor, source.carry, \
                    destination.amount_minor, destination.carry \
               FROM budget source JOIN budget destination \
                 ON destination.month = source.month AND destination.category_id = ?2 \
              WHERE source.category_id = ?1 ORDER BY source.month",
        )?
        .query_map(rusqlite::params![source_bytes, destination_bytes], |row| {
            Ok(BudgetConflict {
                month: row.get(0)?,
                source_amount: row.get(1)?,
                source_carry: row.get(2)?,
                destination_amount: row.get(3)?,
                destination_carry: row.get(4)?,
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
    let mut by_month = BTreeMap::new();
    for choice in choices {
        if by_month.insert(choice.month.as_str(), choice).is_some() {
            return Ok(Some(format!(
                "The budget choice for {} appears more than once.",
                choice.month
            )));
        }
    }
    let conflict_months: BTreeSet<&str> = conflicts.iter().map(|row| row.month.as_str()).collect();
    for row in &conflicts {
        let Some(choice) = by_month.get(row.month.as_str()) else {
            return Ok(Some(format!(
                "The budgets for {} overlap. Choose the source budget, the destination budget, or combine them.",
                row.month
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
                        "The combined budget for {} is too large to represent.",
                        row.month
                    )));
                }
                if row.source_carry != row.destination_carry && choice.carry.is_none() {
                    return Ok(Some(format!(
                        "Combining the budgets for {} also needs a carry choice.",
                        row.month
                    )));
                }
            }
            BudgetResolution::Source | BudgetResolution::Destination if choice.carry.is_some() => {
                return Ok(Some(format!(
                    "The carry choice for {} only applies when combining budgets.",
                    row.month
                )));
            }
            _ => {}
        }
    }
    if let Some(extra) = choices
        .iter()
        .find(|choice| !conflict_months.contains(choice.month.as_str()))
    {
        return Ok(Some(format!(
            "There is no overlapping budget for {} to resolve.",
            extra.month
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
    let conflicts = budget_conflicts(connection, source, destination)?;
    let by_month: BTreeMap<&str, &BudgetChoice> = choices
        .iter()
        .map(|choice| (choice.month.as_str(), choice))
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
        let choice = by_month
            .get(conflict.month.as_str())
            .expect("preflight resolved every budget conflict");
        match choice.choice {
            BudgetResolution::Source => {
                connection.execute(
                    "DELETE FROM budget WHERE category_id = ?1 AND month = ?2",
                    rusqlite::params![destination_bytes, conflict.month.as_str()],
                )?;
                connection.execute(
                    "UPDATE budget SET category_id = ?2 WHERE category_id = ?1 AND month = ?3",
                    rusqlite::params![source_bytes, destination_bytes, conflict.month.as_str()],
                )?;
            }
            BudgetResolution::Destination => {
                connection.execute(
                    "DELETE FROM budget WHERE category_id = ?1 AND month = ?2",
                    rusqlite::params![source_bytes, conflict.month.as_str()],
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
                      WHERE category_id = ?3 AND month = ?4",
                    rusqlite::params![amount, i64::from(carry), destination_bytes, conflict.month],
                )?;
                connection.execute(
                    "DELETE FROM budget WHERE category_id = ?1 AND month = ?2",
                    rusqlite::params![source_bytes, conflict.month.as_str()],
                )?;
            }
        }
    }
    Ok(())
}

fn pre_merge(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let (from, into) = (ctx.required_str("from")?, ctx.required_str("into")?);
    if from == into {
        return Ok(Some("a word cannot be merged into itself".to_owned()));
    }
    let mut kinds = Vec::new();
    for id in [from, into] {
        let found = match lookup_live(ctx.connection(), id)? {
            Ok(found) => found,
            Err(sentence) => return Ok(Some(sentence)),
        };
        if !found.kind.is_concept() {
            return Ok(Some(format!(
                "“{}” is a {}, and only a tag, category, kind of workout or touch, or relation is merged",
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
                "UPDATE rule SET category_id = ?2 WHERE category_id = ?1",
                rusqlite::params![loser_bytes, winner_bytes],
            )?;
        }
        Kind::WorkoutKind => {
            connection.execute(
                "UPDATE workout SET type_id = ?2 WHERE type_id = ?1",
                rusqlite::params![loser_bytes, winner_bytes],
            )?;
        }
        Kind::TouchKind => {
            connection.execute(
                "UPDATE touch SET type_id = ?2 WHERE type_id = ?1",
                rusqlite::params![loser_bytes, winner_bytes],
            )?;
        }
        _ => {}
    }
    let repointed = links::repoint(connection, loser, winner)?;
    let homed = repoint_homes(ctx, loser, winner)?;
    connection.execute(
        "UPDATE concept SET color = (SELECT color FROM concept WHERE id = ?1)
          WHERE id = ?2 AND color IS NULL AND EXISTS (
            SELECT 1 FROM concept_kind WHERE code = concept.kind AND takes_color = 1)",
        rusqlite::params![loser_bytes, winner_bytes],
    )?;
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
