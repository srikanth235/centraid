use std::collections::BTreeSet;
use std::io::Write;

use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Accounts, CommandCtx, Decision, Term, TermInput, money, payment_days, receipt, refused,
};
use crate::Result;
use crate::commands::txn_portable::{write_array_item, write_array_start, write_json_value};
use crate::id::{get_id, get_opt_id, parse_id_bytes};

#[derive(Serialize, Deserialize)]
struct Schedule {
    #[serde(flatten)]
    accounts: Accounts,
    stopped_on: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct Version<T> {
    effective_on: String,
    term: T,
}

#[derive(Deserialize)]
struct Entry<T> {
    schedule: Schedule,
    terms: Vec<Version<T>>,
    days: Vec<Decision>,
}

#[derive(Deserialize)]
struct Import {
    item: Entry<TermInput>,
}

fn entry(ctx: &CommandCtx<'_, '_>) -> Result<Entry<Term>> {
    let Import {
        item: Entry {
            schedule,
            terms,
            days,
        },
    } = ctx.parse_input()?;
    let connection = ctx.connection();
    let accounts = &schedule.accounts;
    accounts.validate_new(connection)?;
    let terms = terms
        .into_iter()
        .map(|version| {
            Ok(Version {
                effective_on: version.effective_on,
                term: version.term.term(connection, accounts)?,
            })
        })
        .collect::<Result<_>>()?;
    Ok(Entry {
        schedule,
        terms,
        days,
    })
}

pub(super) fn check(ctx: &CommandCtx<'_, '_>) -> Result<()> {
    let Entry {
        schedule,
        terms,
        days,
    } = entry(ctx)?;
    let connection = ctx.connection();
    let accounts = &schedule.accounts;
    if let Some(stop) = schedule.stopped_on.as_deref()
        && !money::is_day(connection, stop)?
    {
        return Err(refused("Choose a real day to stop this payment."));
    }
    if terms.is_empty()
        || terms
            .windows(2)
            .any(|pair| pair[0].effective_on >= pair[1].effective_on)
    {
        return Err(refused("Give the payment its repeat rules in date order."));
    }
    for version in &terms {
        if !money::is_day(connection, &version.effective_on)? {
            return Err(refused("Choose a real day for the change."));
        }
    }
    let mut seen = BTreeSet::new();
    let mut ids = BTreeSet::new();
    for decision in &days {
        let term = terms.iter().rev().find(|v| v.effective_on <= decision.day);
        if !seen.insert(&decision.day)
            || !money::is_day(connection, &decision.day)?
            || !matches!(
                decision.decision.as_str(),
                "auto" | "add" | "change" | "skip"
            )
            || (decision.decision == "skip"
                && (decision.txn_id.is_some() || decision.other_id.is_some()))
            || (decision.decision != "skip"
                && (schedule
                    .stopped_on
                    .as_ref()
                    .is_some_and(|stop| decision.day >= *stop)
                    || term.is_none_or(|v| {
                        payment_days(
                            &v.term.rrule,
                            &v.term.starts_on,
                            &decision.day,
                            &decision.day,
                            1,
                        )
                        .is_empty()
                            || (v.term.mode == super::Mode::Auto) != (decision.decision == "auto")
                    })))
        {
            return Err(refused("Check the saved payment days for this repeat."));
        }
        for (line, account) in [
            (&decision.txn_id, Some(&accounts.account_id)),
            (&decision.other_id, accounts.to_account_id.as_ref()),
        ] {
            let Some(line) = line else {
                continue;
            };
            let Some(account) = account else {
                return Err(refused("Choose an account for the transfer."));
            };
            let line = parse_id_bytes(line)?;
            if !ids.insert(line) || !connection.query_row(
                "SELECT EXISTS(SELECT 1 FROM txn t WHERE t.id=?1 AND t.account_id=?2
                   AND NOT EXISTS (SELECT 1 FROM money_repeat_day d WHERE d.txn_id=t.id OR d.other_id=t.id))",
                params![line,parse_id_bytes(account)?], |row| row.get::<_,bool>(0))? {
                return Err(refused("Import each payment into its account before its repeat."));
            }
        }
    }
    Ok(())
}

pub(super) fn import(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let Entry {
        schedule,
        terms,
        days,
    } = entry(ctx)?;
    let connection = ctx.connection();
    let accounts = &schedule.accounts;
    accounts.insert(ctx, 1, schedule.stopped_on.as_deref())?;
    for version in &terms {
        version
            .term
            .insert(connection, &accounts.id, 1, &version.effective_on)?;
    }
    for decision in &days {
        decision.insert(connection, &accounts.id, 0)?;
    }
    Ok(receipt(&accounts.id, 1))
}

macro_rules! export_rows {
    ($select:literal, $order:literal) => {
        concat!(
            $select,
            " JOIN entity a ON a.id=r.account_id LEFT JOIN entity b ON b.id=r.to_account_id
              WHERE (?1 IS NULL OR r.account_id=?1 OR r.to_account_id=?1)
              AND (?2 OR (a.deleted_at IS NULL AND b.deleted_at IS NULL)) ",
            $order
        )
    };
}

pub(crate) fn export<W: Write>(
    connection: &Connection,
    account: Option<[u8; 16]>,
    include_trashed: bool,
    writer: &mut W,
) -> Result<()> {
    let mut heads = connection.prepare_cached(export_rows!(
        "SELECT r.id, r.account_id, r.to_account_id, r.source_id, r.stopped_on, src.currency, dst.currency
           FROM money_repeat r JOIN account src ON src.id=r.account_id LEFT JOIN account dst ON dst.id=r.to_account_id",
        "ORDER BY r.id"
    ))?;
    let mut terms = connection.prepare_cached(export_rows!(
        "SELECT t.* FROM money_repeat_term t JOIN money_repeat r ON r.id=t.repeat_id",
        "AND t.revision=(SELECT max(revision) FROM money_repeat_term v
             WHERE v.repeat_id=t.repeat_id AND v.effective_on=t.effective_on)
         ORDER BY t.repeat_id,t.effective_on"
    ))?;
    let mut decisions = connection.prepare_cached(export_rows!(
        "SELECT d.repeat_id, d.day, coalesce(d.decision,'skip'), d.txn_id, d.other_id
           FROM money_repeat_day d JOIN money_repeat r ON r.id=d.repeat_id",
        "ORDER BY d.repeat_id,d.day"
    ))?;
    let mut schedules = heads.query(params![account, include_trashed])?;
    let mut versions = terms.query(params![account, include_trashed])?;
    let mut days = decisions.query(params![account, include_trashed])?;
    let mut next_version = versions.next()?;
    let mut next_day = days.next()?;
    write_array_start(writer, "repeats")?;
    let mut first = true;
    while let Some(row) = schedules.next()? {
        let schedule = Schedule {
            accounts: Accounts::of(row)?,
            stopped_on: row.get(4)?,
        };
        let id = &schedule.accounts.id;
        let currency: String = row.get(5)?;
        let to_currency: Option<String> = row.get(6)?;
        if !first {
            writer.write_all(b",")?;
        }
        first = false;
        writer.write_all(br#"{"schedule":"#)?;
        write_json_value(writer, &schedule)?;
        write_array_start(writer, "terms")?;
        let mut first_term = true;
        while let Some(version) = next_version {
            if get_id(version, 0)? != *id {
                break;
            }
            write_array_item(
                writer,
                &mut first_term,
                &Version {
                    effective_on: version.get("effective_on")?,
                    term: Term::of(version)?.input(&currency, to_currency.as_deref()),
                },
            )?;
            next_version = versions.next()?;
        }
        writer.write_all(b"]")?;
        write_array_start(writer, "days")?;
        let mut first_day = true;
        while let Some(day) = next_day {
            if get_id(day, 0)? != *id {
                break;
            }
            write_array_item(
                writer,
                &mut first_day,
                &Decision {
                    day: day.get(1)?,
                    decision: day.get(2)?,
                    txn_id: get_opt_id(day, 3)?,
                    other_id: get_opt_id(day, 4)?,
                },
            )?;
            next_day = days.next()?;
        }
        writer.write_all(b"]}")?;
    }
    writer.write_all(b"]")?;
    Ok(())
}
