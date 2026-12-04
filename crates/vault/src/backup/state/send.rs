use std::collections::BTreeSet;

use centraid_media::sealed::{Name, RecordsRef};
use rusqlite::{OptionalExtension as _, params};

use super::DeviceState;
use crate::backup::{Result, invariant};

pub(crate) struct RecordQueue<'a> {
    state: &'a DeviceState,
    walk: String,
    wanted: String,
}

impl<'a> RecordQueue<'a> {
    pub fn new(state: &'a DeviceState) -> Result<Self> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let walk = format!("record_walk_{id}");
        let wanted = format!("record_wanted_{id}");
        state.connection().execute_batch(&format!(
            "CREATE TEMP TABLE {walk}(name BLOB PRIMARY KEY,reference BLOB NOT NULL CHECK(length(reference)=69),prior BLOB CHECK(prior IS NULL OR length(prior)=69),done INTEGER NOT NULL DEFAULT 0 CHECK(done IN(0,1))) STRICT,WITHOUT ROWID;
             CREATE TEMP TABLE {wanted}(name BLOB PRIMARY KEY,reference BLOB NOT NULL CHECK(length(reference)=69),checked INTEGER NOT NULL DEFAULT 0 CHECK(checked IN(0,1))) STRICT,WITHOUT ROWID;
             CREATE INDEX temp.record_walk_pending_{id} ON {walk}(name) WHERE done=0;
             CREATE INDEX temp.record_unchecked_{id} ON {wanted}(name) WHERE checked=0;"
        ))?;
        Ok(Self {
            state,
            walk,
            wanted,
        })
    }

    pub fn reset(&self) -> Result<()> {
        self.state.connection().execute_batch(&format!(
            "DELETE FROM {};DELETE FROM {};",
            self.walk, self.wanted
        ))?;
        Ok(())
    }

    pub fn enqueue(&self, reference: &RecordsRef, prior: Option<&RecordsRef>) -> Result<()> {
        if prior.is_some_and(|prior| prior.name == reference.name) {
            return Ok(());
        }
        self.state.connection().execute(
            &format!("INSERT INTO {}(name,reference,prior) VALUES(?1,?2,?3) ON CONFLICT(name) DO NOTHING", self.walk),
            params![reference.name.as_bytes().as_slice(),reference.encode().as_slice(),prior.map(|prior|prior.encode().to_vec())],
        )?;
        Ok(())
    }

    pub fn emit(&self, reference: &RecordsRef) -> Result<()> {
        self.state.connection().execute(
            &format!(
                "INSERT INTO {}(name,reference) VALUES(?1,?2) ON CONFLICT(name) DO NOTHING",
                self.wanted
            ),
            params![
                reference.name.as_bytes().as_slice(),
                reference.encode().as_slice()
            ],
        )?;
        Ok(())
    }

    pub fn next_walk(&self) -> Result<Option<(RecordsRef, Option<RecordsRef>)>> {
        let row: Option<(Vec<u8>, Option<Vec<u8>>)> = self
            .state
            .connection()
            .query_row(
                &format!(
                    "SELECT reference,prior FROM {} WHERE done=0 ORDER BY name LIMIT 1",
                    self.walk
                ),
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        row.map(|(reference, prior)| {
            Ok((
                RecordsRef::decode(&reference)?,
                prior.as_deref().map(RecordsRef::decode).transpose()?,
            ))
        })
        .transpose()
    }

    pub fn expanded(&self, name: &Name) -> Result<()> {
        self.state.connection().execute(
            &format!("UPDATE {} SET done=1 WHERE name=?1", self.walk),
            [name.as_bytes().as_slice()],
        )?;
        Ok(())
    }

    fn page(&self, unchecked: bool, limit: usize) -> Result<Vec<RecordsRef>> {
        let mut statement = self.state.connection().prepare(&format!(
            "SELECT reference FROM {} WHERE checked={} ORDER BY name LIMIT ?1",
            self.wanted,
            u8::from(!unchecked)
        ))?;
        let rows = statement.query_map(
            [limit.min(crate::backup::store::NAMES_PER_CALL) as u32],
            |row| row.get::<_, Vec<u8>>(0),
        )?;
        rows.map(|row| Ok(RecordsRef::decode(&row?)?)).collect()
    }

    pub fn unchecked(&self) -> Result<Vec<RecordsRef>> {
        self.page(true, crate::backup::store::NAMES_PER_CALL)
    }

    pub fn needed(&self, limit: usize) -> Result<Vec<RecordsRef>> {
        self.page(false, limit)
    }

    pub fn checked(&self, references: &[RecordsRef], missing: &BTreeSet<Name>) -> Result<()> {
        self.state.transaction(|state| {
            for reference in references {
                if missing.contains(&reference.name) {
                    state.connection().execute(
                        &format!("UPDATE {} SET checked=1 WHERE name=?1", self.wanted),
                        [reference.name.as_bytes().as_slice()],
                    )?;
                } else {
                    state.connection().execute(
                        &format!("DELETE FROM {} WHERE name=?1", self.wanted),
                        [reference.name.as_bytes().as_slice()],
                    )?;
                }
            }
            Ok(())
        })
    }

    pub fn sent(&self, references: &[RecordsRef]) -> Result<()> {
        self.state.transaction(|state| {
            for reference in references {
                if state.connection().execute(
                    &format!("DELETE FROM {} WHERE name=?1 AND checked=1", self.wanted),
                    [reference.name.as_bytes().as_slice()],
                )? != 1
                {
                    return Err(invariant(
                        "an acknowledged records frame was absent from its queue",
                    ));
                }
            }
            Ok(())
        })
    }

    pub fn has_needed(&self) -> Result<bool> {
        Ok(self.state.connection().query_row(
            &format!(
                "SELECT EXISTS(SELECT 1 FROM {} WHERE checked=1)",
                self.wanted
            ),
            [],
            |row| row.get(0),
        )?)
    }
}

impl Drop for RecordQueue<'_> {
    fn drop(&mut self) {
        let _ = self.state.connection().execute_batch(&format!(
            "DROP TABLE IF EXISTS {};DROP TABLE IF EXISTS {};",
            self.walk, self.wanted
        ));
    }
}
