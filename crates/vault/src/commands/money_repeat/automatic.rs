use std::collections::BTreeSet;

use rusqlite::{Connection, Row, params};
use serde_json::{Value, json};

use super::{Accounts, CommandCtx, Decision, Held, Term, payment_days, refused, today};
use crate::id::{get_id, parse_id_bytes};
use crate::{Command, CommandStatus, Principal, Registry, Result, Vault, VaultError};

const BATCH: usize = 100;

const AUTOMATIC: &str = "
    SELECT t.*, r.revision AS head,
           max(t.effective_on, t.starts_on, coalesce(
               date((SELECT max(d.day) FROM money_repeat_day d
                       WHERE d.repeat_id=t.repeat_id AND d.decision='auto'), '+1 day'),
               t.starts_on)) AS first_day,
           min(?1, coalesce(date(r.stopped_on,'-1 day'),?1),
               coalesce(date((SELECT n.effective_on FROM money_repeat_term n
                    WHERE n.repeat_id=t.repeat_id
                      AND (n.effective_on,n.revision)>(t.effective_on,t.revision)
                    ORDER BY n.effective_on,n.revision LIMIT 1),'-1 day'),?1)) AS last_day,
           (SELECT json_group_array(d.day) FROM money_repeat_day d
             WHERE d.repeat_id=t.repeat_id AND d.day BETWEEN t.effective_on AND ?1
               AND d.decision IS NOT 'auto') AS handled
      FROM money_repeat_term t
      CROSS JOIN money_repeat r ON r.id=t.repeat_id
      CROSS JOIN entity a ON a.id=r.account_id
      LEFT JOIN entity b ON b.id=r.to_account_id
     WHERE a.deleted_at IS NULL AND b.deleted_at IS NULL AND t.mode='auto' AND t.mode_domain='repeat_mode'
       AND t.starts_on<=?1 AND t.effective_on<=?1
       AND (t.repeat_id,t.effective_on,t.revision)>(?2,?3,?4)
       AND t.repeat_id<=?5
     ORDER BY t.repeat_id,t.effective_on,t.revision LIMIT 64";

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Cursor {
    id: String,
    effective_on: String,
    revision: i64,
}

struct Automatic {
    cursor: Cursor,
    head: i64,
    term: Term,
    from: String,
    through: String,
    handled: BTreeSet<String>,
}

impl Automatic {
    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        let handled = row.get::<_, String>("handled")?;
        Ok(Self {
            cursor: Cursor {
                id: get_id(row, 0)?,
                effective_on: row.get("effective_on")?,
                revision: row.get("revision")?,
            },
            head: row.get("head")?,
            term: Term::of(row)?,
            from: row.get("first_day")?,
            through: row.get("last_day")?,
            handled: serde_json::from_str(&handled).map_err(|_| rusqlite::Error::InvalidQuery)?,
        })
    }

    fn due(&self, limit: usize) -> Vec<String> {
        let mut days = Vec::new();
        let mut from = self.from.clone();
        while days.len() < limit && from <= self.through {
            let window = payment_days(
                &self.term.rrule,
                &self.term.starts_on,
                &from,
                &self.through,
                BATCH + 1,
            );
            let Some(last) = window.last() else {
                break;
            };
            from = format!("{last}T00:00:01");
            let more = window.len() == BATCH + 1;
            days.extend(
                window
                    .into_iter()
                    .filter(|day| !self.handled.contains(day))
                    .take(limit - days.len()),
            );
            if !more {
                break;
            }
        }
        days
    }
}

fn page(
    connection: &Connection,
    today: &str,
    cursor: &Cursor,
    through_id: [u8; 16],
) -> Result<Vec<Automatic>> {
    let after = if cursor.id.is_empty() {
        [0; 16]
    } else {
        parse_id_bytes(&cursor.id)?
    };
    Ok(connection
        .prepare_cached(AUTOMATIC)?
        .query_map(
            params![
                today,
                after,
                cursor.effective_on,
                cursor.revision,
                through_id
            ],
            Automatic::of,
        )?
        .collect::<rusqlite::Result<_>>()?)
}

pub(super) fn post(
    ctx: &CommandCtx<'_, '_>,
    accounts: &Accounts,
    rev: i64,
    result: &mut Value,
) -> Result<()> {
    let today = today(ctx.connection(), &ctx.now)?;
    let mut cursor = Cursor {
        id: accounts.id.clone(),
        ..Cursor::default()
    };
    let through = parse_id_bytes(&accounts.id)?;
    let mut added = Vec::new();
    let mut more = false;
    'batch: loop {
        let terms = page(ctx.connection(), &today, &cursor, through)?;
        let next_page = terms.len() == 64;
        for plan in terms {
            for day in plan.due(BATCH + 1 - added.len()) {
                if added.len() == BATCH {
                    more = true;
                    break 'batch;
                }
                added.push(Decision::record(
                    ctx,
                    accounts,
                    rev,
                    &day,
                    "auto",
                    Some(&plan.term.payment),
                )?);
            }
            cursor = plan.cursor;
        }
        if !next_page {
            break;
        }
    }
    result["more"] = json!(more);
    result["added"] = json!(added);
    Ok(())
}

pub(super) fn apply(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let held = Held::load(ctx)?;
    let mut result = super::receipt(&held.accounts.id, held.rev + 1);
    post(ctx, &held.accounts, held.rev + 1, &mut result)?;
    if result["added"].as_array().is_none_or(Vec::is_empty) {
        result["revision"] = json!(held.rev);
        result["undo"] = Value::Null;
    } else {
        held.advance(ctx, held.stopped_on.as_deref())?;
    }
    Ok(result)
}

pub struct CatchUp {
    pub added: usize,
    pub next: Option<String>,
    pub tables: Vec<String>,
}

pub fn catch_up_batch(
    vault: &Vault,
    registry: &Registry,
    principal: &Principal,
    after: &str,
) -> Result<CatchUp> {
    let mut cursor = if after.is_empty() {
        Cursor::default()
    } else {
        serde_json::from_str(after)
            .map_err(|_| refused("Start checking repeating payments again."))?
    };
    let terms = vault.read(|connection| {
        let now = today(connection, &vault.clock().now_text())?;
        page(connection, &now, &cursor, [255; 16])
    })?;
    let mut more = terms.len() == 64;
    let mut batch = CatchUp {
        added: 0,
        next: None,
        tables: Vec::new(),
    };
    for plan in terms {
        if !plan.due(1).is_empty() {
            let result = vault.execute(
                registry,
                principal,
                &Command::new(
                    "transaction.apply_repeat",
                    json!({"id":plan.cursor.id, "expected_rev":plan.head}),
                ),
            )?;
            if result.status != CommandStatus::Executed {
                return Err(refused(
                    result
                        .reason
                        .as_deref()
                        .unwrap_or("Check this repeating payment."),
                ));
            }
            batch.tables = result.tables;
            batch.added = result.output["added"].as_array().map_or(0, Vec::len);
            if result.output["more"] != true {
                cursor = plan.cursor;
            }
            more = true;
            break;
        }
        cursor = plan.cursor;
    }
    if more {
        batch.next = Some(
            serde_json::to_string(&cursor).map_err(|source| VaultError::Json {
                context: "repeating payment".to_owned(),
                source,
            })?,
        );
    }
    Ok(batch)
}
