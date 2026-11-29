//! Park projection for unlinking an already represented transaction transfer.

use serde_json::{Value, json};

use crate::native::door::Ran;
use crate::native::meta::Kind;
use crate::native::world::{Val, World};

pub(crate) fn unlink(world: &mut World, input: &Value) -> Result<Ran, String> {
    let object = input
        .as_object()
        .ok_or_else(|| "error: txn.unlink_transfer input is not an object".to_owned())?;
    if object.keys().any(|key| key != "id") {
        return Err("error: txn.unlink_transfer takes only id".to_owned());
    }
    let id = input
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| "error: txn.unlink_transfer needs id".to_owned())?;
    let key = (Kind::Transaction, id.to_owned());
    let Some(row) = world.rows.get(&key) else {
        return Ok(Ran {
            ok: false,
            output: Value::Null,
            reason: Some("that transaction is not here".to_owned()),
            predicate: Some("entity_is_live".to_owned()),
            inverse: None,
        });
    };
    let Some(Val::Text(other_id)) = row.field("transfer") else {
        return Ok(Ran {
            ok: true,
            output: json!({"unlinked": false, "replaced": null}),
            reason: None,
            predicate: None,
            inverse: None,
        });
    };
    let other_id = other_id.clone();
    if world
        .rows
        .get(&(Kind::Transaction, other_id.clone()))
        .is_some_and(|partner| {
            !matches!(partner.field("transfer"), Some(Val::Text(partner_id)) if partner_id.as_str() == id)
        })
    {
        return Err("error: transfer partner projection is inconsistent".to_owned());
    }
    // The active transaction's World row carries the typed target ID. Clear both halves when both
    // are in the current bounded window; no ledger-wide partner scan is needed to alter rows the
    // model can currently see.
    for ((kind, _), row) in &mut world.rows {
        if *kind == Kind::Transaction {
            let matches_pair = row.id == id
                || matches!(row.field("transfer"), Some(Val::Text(partner)) if partner == id);
            if matches_pair {
                row.fields.remove("transfer");
            }
        }
    }
    Ok(Ran {
        ok: true,
        output: json!({"unlinked": true, "replaced": {"other_id": other_id}}),
        reason: None,
        predicate: None,
        inverse: None,
    })
}

pub(crate) fn link(world: &mut World, input: &Value) -> Result<Ran, String> {
    let object = input
        .as_object()
        .ok_or_else(|| "error: txn.link_transfer input is not an object".to_owned())?;
    if object
        .keys()
        .any(|key| !matches!(key.as_str(), "id" | "other_id"))
    {
        return Err("error: txn.link_transfer takes id and other_id".to_owned());
    }
    let id = input
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| "error: txn.link_transfer needs id".to_owned())?;
    let other_id = input
        .get("other_id")
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| "error: txn.link_transfer needs other_id".to_owned())?;
    if id == other_id {
        return Ok(Ran {
            ok: false,
            output: Value::Null,
            reason: Some("A transfer is between two different transactions.".to_owned()),
            predicate: Some("lines_make_a_transfer".to_owned()),
            inverse: None,
        });
    }
    let selected = world.rows.get(&(Kind::Transaction, id.to_owned()));
    let other = world.rows.get(&(Kind::Transaction, other_id.to_owned()));
    if selected.is_none_or(|row| row.trashed) {
        return Ok(Ran {
            ok: false,
            output: Value::Null,
            reason: Some("Both must be transactions.".to_owned()),
            predicate: Some("lines_make_a_transfer".to_owned()),
            inverse: None,
        });
    }
    if let (Some(selected), Some(other)) = (selected, other) {
        let selected_account = selected.extra.get("txn_account_id");
        let other_account = other.extra.get("txn_account_id");
        let selected_amount = selected.field("amount");
        let other_amount = other.field("amount");
        if selected_account.is_some() && selected_account == other_account {
            return Ok(Ran {
                ok: false,
                output: Value::Null,
                reason: Some("A transfer moves money between two accounts.".to_owned()),
                predicate: Some("lines_make_a_transfer".to_owned()),
                inverse: None,
            });
        }
        if let (Some(Val::Money(first, _)), Some(Val::Money(second, _))) =
            (selected_amount, other_amount)
            && (first < &0) == (second < &0)
        {
            return Ok(Ran {
                ok: false,
                output: Value::Null,
                reason: Some(
                    "One side of a transfer is money out and the other money in.".to_owned(),
                ),
                predicate: Some("lines_make_a_transfer".to_owned()),
                inverse: None,
            });
        }
    }
    for (row_id, partner_id) in [(id, other_id), (other_id, id)] {
        if let Some(row) = world.rows.get_mut(&(Kind::Transaction, row_id.to_owned())) {
            if row.trashed {
                return Ok(Ran {
                    ok: false,
                    output: Value::Null,
                    reason: Some("Both must be transactions.".to_owned()),
                    predicate: Some("lines_make_a_transfer".to_owned()),
                    inverse: None,
                });
            }
            if let Some(Val::Text(existing)) = row.field("transfer")
                && existing != partner_id
            {
                return Ok(Ran {
                    ok: false,
                    output: Value::Null,
                    reason: Some("One of those is already part of another transfer.".to_owned()),
                    predicate: Some("lines_make_a_transfer".to_owned()),
                    inverse: None,
                });
            }
            row.fields
                .insert("transfer", Val::Text(partner_id.to_owned()));
        }
    }
    Ok(Ran {
        ok: true,
        output: json!({"linked": true}),
        reason: None,
        predicate: None,
        inverse: None,
    })
}
