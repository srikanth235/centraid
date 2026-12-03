use super::super::{
    store::{LIST_PAGE, NAMES_PER_CALL, Store},
    tree::{self, Edge, NodeSource},
};
use super::{DeviceState, Name, Ref, Result, invariant, name_from_bytes, optional_name};
use centraid_media::sealed::Class;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeSet;

pub(crate) struct Walk<'a> {
    db: &'a Connection,
    id: &'a str,
    purpose: &'static str,
}

impl DeviceState {
    pub fn collecting(&self, id: &str) -> Result<bool> {
        Ok(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM walk WHERE gateway_id=?1 AND purpose='collect')",
            [id],
            |r| r.get(0),
        )?)
    }

    pub(crate) fn walk<'a>(
        &'a self,
        id: &'a str,
        purpose: &'static str,
        target: &[u8],
    ) -> Result<Walk<'a>> {
        let tx = self.connection.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM walk WHERE gateway_id=?1 AND purpose=?2 AND target<>?3",
            params![id, purpose, target],
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO walk(gateway_id,purpose,target) VALUES(?1,?2,?3)",
            params![id, purpose, target],
        )?;
        tx.commit()?;
        Ok(Walk {
            db: &self.connection,
            id,
            purpose,
        })
    }
}

impl Walk<'_> {
    pub fn finish(&self) -> Result<()> {
        self.db.execute(
            "DELETE FROM walk WHERE gateway_id=?1 AND purpose=?2",
            [self.id, self.purpose],
        )?;
        Ok(())
    }

    pub fn count(&self) -> Result<usize> {
        Ok(self.db.query_row(
            "SELECT coalesce(max(ordinal)+1,0) FROM walk_object WHERE gateway_id=?1 AND purpose=?2",
            [self.id, self.purpose],
            |r| r.get::<_, i64>(0),
        )? as usize)
    }

    fn insert(&self, rows: impl IntoIterator<Item = (Ref, Edge)>) -> Result<()> {
        let mut next = self.count()?;
        let mut insert = self
            .db
            .prepare_cached("INSERT OR IGNORE INTO walk_object VALUES(?1,?2,?3,?4,?5,?6,?7)")?;
        for (r, kind) in rows {
            next += insert.execute(params![
                self.id,
                self.purpose,
                r.name.as_bytes(),
                r.encode().as_slice(),
                kind as u8,
                kind != Edge::Data,
                next as i64
            ])?;
        }
        Ok(())
    }

    pub fn seed(&self, root: Ref) -> Result<()> {
        self.insert([(root, Edge::Root)])
    }

    pub fn expand(&self, source: &dyn NodeSource, include: impl Fn(Class) -> bool) -> Result<bool> {
        let row=self.db.query_row("SELECT ref,kind FROM walk_object WHERE gateway_id=?1 AND purpose=?2 AND pending=1 ORDER BY name LIMIT 1",[self.id,self.purpose],|r|Ok((r.get::<_,Vec<u8>>(0)?,r.get::<_,u8>(1)?))).optional()?;
        let Some((bytes, code)) = row else {
            return Ok(false);
        };
        let kind = [
            Edge::Root,
            Edge::Leaf,
            Edge::Blobs,
            Edge::Originals,
            Edge::Thumbnails,
        ]
        .into_iter()
        .find(|k| *k as u8 == code)
        .ok_or_else(|| invariant("invalid pending tree edge"))?;
        let r = Ref::decode(&bytes)?;
        let rows = tree::children(source, &r, kind)?;
        let tx = self.db.unchecked_transaction()?;
        self.insert(rows.into_iter().filter(|(r, _)| include(r.class)))?;
        tx.execute(
            "UPDATE walk_object SET pending=0 WHERE gateway_id=?1 AND purpose=?2 AND name=?3",
            params![self.id, self.purpose, r.name.as_bytes()],
        )?;
        tx.commit()?;
        Ok(true)
    }

    pub fn at(&self, index: usize) -> Result<Ref> {
        let bytes: Vec<u8> = self.db.query_row(
            "SELECT ref FROM walk_object WHERE gateway_id=?1 AND purpose=?2 AND ordinal=?3",
            params![self.id, self.purpose, index as i64],
            |r| r.get(0),
        )?;
        Ok(Ref::decode(&bytes)?)
    }

    pub fn following(&self, after: Option<Name>, limit: usize) -> Result<Vec<Ref>> {
        let mut q=self.db.prepare("SELECT ref FROM walk_object WHERE gateway_id=?1 AND purpose=?2 AND name>?3 ORDER BY name LIMIT ?4")?;
        let bound = after.as_ref().map_or(&[][..], |n| n.as_bytes().as_slice());
        q.query_map(params![self.id, self.purpose, bound, limit as i64], |r| {
            r.get::<_, Vec<u8>>(0)
        })?
        .map(|row| Ok(Ref::decode(&row?)?))
        .collect()
    }

    pub fn list_page(&self, store: &dyn Store) -> Result<bool> {
        let (after, done) = self.db.query_row(
            "SELECT after_name,enumerated FROM walk WHERE gateway_id=?1 AND purpose=?2",
            [self.id, self.purpose],
            |r| Ok((r.get(0)?, r.get::<_, bool>(1)?)),
        )?;
        if done {
            return Ok(false);
        }
        let page = store.list(optional_name(after)?.as_ref(), LIST_PAGE)?;
        let tx = self.db.unchecked_transaction()?;
        {
            let mut put = tx.prepare(
                "INSERT OR IGNORE INTO collect_candidate(gateway_id,name) VALUES(?1,?2)",
            )?;
            for item in &page {
                put.execute(params![self.id, item.name.as_bytes()])?;
            }
        }
        tx.execute("UPDATE walk SET after_name=?3,enumerated=?4,listed=listed+?5 WHERE gateway_id=?1 AND purpose=?2",params![self.id,self.purpose,page.last().map(|e|e.name.as_bytes()),page.is_empty(),page.len() as i64])?;
        tx.commit()?;
        Ok(true)
    }

    pub fn candidates(&self, undone: &BTreeSet<Name>) -> Result<Vec<(Name, bool)>> {
        let mut q=self.db.prepare("SELECT c.name,o.name IS NULL FROM collect_candidate c LEFT JOIN walk_object o USING(gateway_id,purpose,name) WHERE c.gateway_id=?1 AND c.purpose=?2 ORDER BY c.name LIMIT ?3")?;
        q.query_map(params![self.id, self.purpose, NAMES_PER_CALL as i64], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, bool>(1)?))
        })?
        .map(|row| {
            let (bytes, unused) = row?;
            let name = name_from_bytes(&bytes)?;
            Ok((name, unused && !undone.contains(&name)))
        })
        .collect()
    }

    pub fn swept(&self, through: Name, deleted: usize) -> Result<()> {
        let tx = self.db.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM collect_candidate WHERE gateway_id=?1 AND purpose=?2 AND name<=?3",
            params![self.id, self.purpose, through.as_bytes()],
        )?;
        tx.execute(
            "UPDATE walk SET deleted=deleted+?3 WHERE gateway_id=?1 AND purpose=?2",
            params![self.id, self.purpose, deleted as i64],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn totals(&self) -> Result<(usize, usize)> {
        Ok(self.db.query_row(
            "SELECT listed,deleted FROM walk WHERE gateway_id=?1 AND purpose=?2",
            [self.id, self.purpose],
            |r| Ok((r.get::<_, i64>(0)? as usize, r.get::<_, i64>(1)? as usize)),
        )?)
    }
}
