use super::{DeviceState, Result, invariant};
use rusqlite::params;
use std::collections::BTreeMap;

impl DeviceState {
    pub fn retry_assets(&self, now: i64, limit: u32) -> Result<Vec<String>> {
        let mut q = self.connection.prepare(
            "SELECT asset FROM library_retry WHERE due_ms<=?1 ORDER BY due_ms,asset LIMIT ?2",
        )?;
        Ok(q.query_map(params![now, limit], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn waiting_ids(&self) -> Result<std::collections::BTreeSet<String>> {
        let mut q = self.connection.prepare("SELECT asset FROM library_retry")?;
        Ok(q.query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn library_waiting(&self) -> Result<u64> {
        Ok(self
            .connection
            .query_row("SELECT count(*) FROM library_retry", [], |r| {
                r.get::<_, i64>(0)
            })? as u64)
    }

    pub fn defer_assets(&self, now: i64, failed: &BTreeMap<String, String>) -> Result<()> {
        if failed.len() > 256
            || failed.iter().any(|(id, why)| {
                id.is_empty() || id.len() > 4096 || why.is_empty() || why.len() > 96
            })
        {
            return Err(invariant("invalid library retry page"));
        }
        let tx = self.connection.unchecked_transaction()?;
        for (id, reason) in failed {
            if reason == "pending" {
                tx.execute(
                    "INSERT OR IGNORE INTO library_retry VALUES (?1,?2,0,0)",
                    params![id, reason],
                )?;
            } else {
                tx.execute(
                    "INSERT INTO library_retry VALUES (?1,?2,1,?3+60000)
                    ON CONFLICT(asset) DO UPDATE SET reason=excluded.reason,
                    due_ms=?3+min(21600000,60000 << min(attempts,9)), attempts=attempts+1",
                    params![id, reason, now],
                )?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn resolve_assets(&self, ids: &[String]) -> Result<()> {
        let tx = self.connection.unchecked_transaction()?;
        for id in ids {
            tx.execute("DELETE FROM library_retry WHERE asset=?1", [id])?;
        }
        tx.commit()?;
        Ok(())
    }
}
