use rusqlite::{Connection, params};

use crate::{Result, id::parse_id_bytes};

pub(in crate::commands) fn currency_check(
    connection: &Connection,
    id: &str,
    currency: &str,
    scaled: Option<(bool, i64)>,
) -> Result<Option<String>> {
    let (up, factor) = scaled.unwrap_or((true, 1));
    let mut statement = connection.prepare_cached(
        "SELECT a.id=?1, CASE WHEN a.id=?1 THEN b.currency ELSE a.currency END,
                -t.amount_minor, coalesce(t.to_amount_minor, -t.amount_minor)
           FROM money_repeat r JOIN money_repeat_term t ON t.repeat_id=r.id
           JOIN account a ON a.id=r.account_id JOIN account b ON b.id=r.to_account_id
          WHERE r.account_id=?1 OR r.to_account_id=?1",
    )?;
    let mut rows = statement.query([parse_id_bytes(id)?])?;
    while let Some(row) = rows.next()? {
        let from = row.get::<_, bool>(0)?;
        let peer = row.get::<_, String>(1)?;
        let (amount, other) = if from { (2, 3) } else { (3, 2) };
        let amount = row.get::<_, i64>(amount)?;
        let corrected = if up {
            amount.checked_mul(factor)
        } else {
            (amount % factor == 0).then_some(amount / factor)
        };
        let Some(corrected) = corrected else {
            return Ok(Some(format!(
                "A repeating transfer amount cannot be written exactly in {currency}."
            )));
        };
        if currency == peer && corrected != row.get::<_, i64>(other)? {
            return Ok(Some(format!(
                "The two sides of a repeating transfer would have different amounts in {currency}."
            )));
        }
    }
    Ok(None)
}

pub(in crate::commands) fn relabel(
    connection: &Connection,
    id: [u8; 16],
    currency: &str,
) -> Result<()> {
    connection.execute(
        "UPDATE money_repeat_term SET to_amount_minor = CASE WHEN to_amount_minor IS NULL THEN -amount_minor ELSE NULL END
          WHERE repeat_id IN (
            SELECT r.id FROM money_repeat r
              JOIN account a ON a.id=r.account_id JOIN account b ON b.id=r.to_account_id
             WHERE (r.account_id=?1 OR r.to_account_id=?1)
               AND (a.currency=b.currency) <> (CASE WHEN a.id=?1 THEN b.currency ELSE a.currency END = ?2)
          )",
        params![id,currency],
    )?;
    connection.execute(
        "UPDATE money_repeat SET revision=revision+1
        WHERE (account_id=?1 OR to_account_id=?1)
          AND (SELECT currency FROM account WHERE id=?1)<>?2",
        params![id, currency],
    )?;
    Ok(())
}
