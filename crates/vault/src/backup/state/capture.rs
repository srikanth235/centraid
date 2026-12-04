use centraid_media::sealed::{Name, PlaintextHash, RecordsRef};
use rusqlite::{OptionalExtension, params};

use super::{DeviceState, signed, unsigned};
use crate::backup::tree::{BlobSetItem, BlobSetStats};
use crate::backup::{Result, invariant};

pub struct CaptureBlobSource<'a> {
    pub state: &'a DeviceState,
}

fn prefix_bounds(prefix: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let mut lower = vec![0_u8; 32];
    lower[..prefix.len()].copy_from_slice(prefix);
    let mut upper = lower.clone();
    for i in (0..prefix.len()).rev() {
        if upper[i] != 255 {
            upper[i] += 1;
            upper[i + 1..].fill(0);
            return (lower, upper);
        }
    }
    (lower, vec![255; 33])
}
impl DeviceState {
    pub fn has_blob_baseline(&self, root: &Name) -> Result<bool> {
        let stored: Option<Vec<u8>> = self
            .connection
            .query_row(
                "SELECT root FROM snapshot_blob_baseline WHERE id=1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        Ok(stored.as_deref() == Some(root.as_bytes().as_slice()))
    }
    pub fn captured_blob_changes(&self) -> Result<u64> {
        Ok(unsigned(self.connection.query_row(
            "SELECT count(*) FROM snapshot_blob_delta",
            [],
            |r| r.get(0),
        )?))
    }
    pub fn begin_range_capture(&self, initial: bool) -> Result<()> {
        self.connection.execute("DELETE FROM snapshot_range", [])?;
        self.connection.execute("DELETE FROM snapshot_dirty", [])?;
        self.connection.execute("INSERT INTO snapshot_dirty(range_index,noted_ms) SELECT range_index,noted_ms FROM dirty_range",[])?;
        self.connection
            .execute("DELETE FROM snapshot_blob_delta", [])?;
        if initial {
            self.connection
                .execute("DELETE FROM snapshot_blob_set", [])?;
            self.connection.execute(
                "INSERT INTO snapshot_blob_set(hash,size) SELECT hash,size FROM blob_state",
                [],
            )?;
        } else {
            self.connection.execute("INSERT INTO snapshot_blob_delta(hash,size,prior_size) SELECT d.hash,d.size,s.size FROM blob_set_delta d LEFT JOIN snapshot_blob_set s USING(hash)",[])?;
        }
        Ok(())
    }
    pub fn stage_range_capture(
        &self,
        index: u64,
        reference: &RecordsRef,
        tag: &[u8; 32],
    ) -> Result<()> {
        self.connection.execute("INSERT INTO snapshot_range(range_index,range_ref,range_tag) VALUES(?1,?2,?3) ON CONFLICT(range_index) DO UPDATE SET range_ref=excluded.range_ref,range_tag=excluded.range_tag",params![signed(index),reference.encode().as_slice(),tag.as_slice()])?;
        Ok(())
    }
    pub fn captured_range_leaf(&self, first: u64, count: usize) -> Result<Vec<(u64, RecordsRef)>> {
        let mut q=self.connection.prepare("SELECT range_index,range_ref FROM snapshot_range WHERE range_index>=?1 AND range_index<?2 ORDER BY range_index")?;
        let rows = q.query_map(params![signed(first), signed(first + count as u64)], |r| {
            Ok((unsigned(r.get(0)?), r.get::<_, Vec<u8>>(1)?))
        })?;
        rows.map(|r| {
            let (i, bytes) = r?;
            Ok((i, RecordsRef::decode(&bytes)?))
        })
        .collect()
    }
    pub fn promote_range_capture(&self, count: u64, root: &Name) -> Result<()> {
        self.connection.execute("INSERT INTO range_state(range_index,range_ref,range_tag) SELECT range_index,CAST(substr(range_ref,1,68)||X'01'||substr(range_ref,69,1) AS BLOB),range_tag FROM snapshot_range WHERE 1 ON CONFLICT(range_index) DO UPDATE SET range_ref=excluded.range_ref,range_tag=excluded.range_tag",[])?;
        self.connection.execute(
            "DELETE FROM range_state WHERE range_index>=?1",
            [signed(count)],
        )?;
        self.connection.execute("DELETE FROM snapshot_range", [])?;
        self.connection.execute("DELETE FROM snapshot_blob_set WHERE hash IN(SELECT hash FROM snapshot_blob_delta WHERE size IS NULL)",[])?;
        self.connection.execute("INSERT INTO snapshot_blob_set(hash,size) SELECT hash,size FROM snapshot_blob_delta WHERE size IS NOT NULL ON CONFLICT(hash) DO UPDATE SET size=excluded.size",[])?;
        self.connection
            .execute("DELETE FROM snapshot_blob_delta", [])?;
        self.connection.execute("INSERT INTO snapshot_blob_baseline(id,root) VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET root=excluded.root",[root.as_bytes().as_slice()])?;
        Ok(())
    }
    pub fn captured_dirty_ranges(&self, ranges: &mut crate::backup::wal::RangeSet) -> Result<()> {
        let mut query = self
            .connection
            .prepare("SELECT range_index FROM snapshot_dirty ORDER BY range_index")?;
        let mut rows = query.query([])?;
        while let Some(row) = rows.next()? {
            ranges.insert(unsigned(row.get(0)?))?;
        }
        Ok(())
    }
    pub fn clear_captured_dirty_ranges(&self) -> Result<()> {
        self.connection.execute("DELETE FROM dirty_range WHERE EXISTS(SELECT 1 FROM snapshot_dirty d WHERE d.range_index=dirty_range.range_index AND d.noted_ms=dirty_range.noted_ms)",[])?;
        self.connection.execute("DELETE FROM snapshot_dirty", [])?;
        Ok(())
    }
    pub fn visit_range_tags(
        &self,
        first: u64,
        end: u64,
        visit: &mut dyn FnMut(u64, &[u8; 32]) -> Result<()>,
    ) -> Result<()> {
        let mut query=self.connection.prepare("SELECT range_index,range_tag FROM range_state WHERE range_index>=?1 AND range_index<?2 AND range_tag IS NOT NULL ORDER BY range_index")?;
        let mut rows = query.query(params![signed(first), signed(end)])?;
        while let Some(row) = rows.next()? {
            let index = unsigned(row.get(0)?);
            let tag: Vec<u8> = row.get(1)?;
            let tag: [u8; 32] = tag.try_into().map_err(|_| invariant("invalid range tag"))?;
            visit(index, &tag)?;
        }
        Ok(())
    }
}
impl crate::backup::tree::BlobSetSource for CaptureBlobSource<'_> {
    fn stats(&self, prefix: &[u8], prior: Option<BlobSetStats>) -> Result<BlobSetStats> {
        let (low, high) = prefix_bounds(prefix);
        match prior {
            None => {
                let(count,size):(i64,i64)=self.state.connection.query_row("SELECT count(*),COALESCE(sum(size),0) FROM (SELECT s.hash,s.size FROM snapshot_blob_set s WHERE s.hash>=?1 AND s.hash<?2 AND NOT EXISTS(SELECT 1 FROM snapshot_blob_delta d WHERE d.hash=s.hash) UNION ALL SELECT hash,size FROM snapshot_blob_delta WHERE hash>=?1 AND hash<?2 AND size IS NOT NULL)",params![low,high],|r|Ok((r.get(0)?,r.get(1)?)))?;
                Ok(BlobSetStats {
                    blob_count: unsigned(count),
                    total_bytes: unsigned(size),
                })
            }
            Some(prior) => {
                let(count,size):(i64,i64)=self.state.connection.query_row("SELECT COALESCE(sum((size IS NOT NULL)-(prior_size IS NOT NULL)),0),COALESCE(sum(COALESCE(size,0)-COALESCE(prior_size,0)),0) FROM snapshot_blob_delta WHERE hash>=?1 AND hash<?2",params![low,high],|r|Ok((r.get(0)?,r.get(1)?)))?;
                Ok(BlobSetStats {
                    blob_count: prior
                        .blob_count
                        .checked_add_signed(count)
                        .ok_or_else(|| invariant("blob count overflow"))?,
                    total_bytes: prior
                        .total_bytes
                        .checked_add_signed(size)
                        .ok_or_else(|| invariant("blob bytes overflow"))?,
                })
            }
        }
    }
    fn changed(&self, prefix: &[u8]) -> Result<bool> {
        let (low, high) = prefix_bounds(prefix);
        Ok(self.state.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM snapshot_blob_delta WHERE hash>=?1 AND hash<?2)",
            params![low, high],
            |r| r.get(0),
        )?)
    }
    fn entries(&self, prefix: &[u8]) -> Result<Vec<BlobSetItem>> {
        let (low, high) = prefix_bounds(prefix);
        let mut q=self.state.connection.prepare("SELECT hash,size FROM (SELECT s.hash,s.size FROM snapshot_blob_set s WHERE s.hash>=?1 AND s.hash<?2 AND NOT EXISTS(SELECT 1 FROM snapshot_blob_delta d WHERE d.hash=s.hash) UNION ALL SELECT hash,size FROM snapshot_blob_delta WHERE hash>=?1 AND hash<?2 AND size IS NOT NULL) ORDER BY hash LIMIT 257")?;
        let rows = q.query_map(params![low, high], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, i64>(1)?))
        })?;
        rows.map(|r| {
            let (hash, size) = r?;
            Ok(BlobSetItem {
                h: PlaintextHash::from_bytes(
                    hash.try_into()
                        .map_err(|_| invariant("invalid blob hash"))?,
                ),
                size: unsigned(size),
            })
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::wal::{MAX_RANGES, RangeSet};

    #[test]
    fn pending_dirty_stamps_and_removed_tags_stream_across_the_entire_range_space() {
        let directory = tempfile::tempdir().expect("directory");
        let state = DeviceState::open(directory.path().join("state.db")).expect("state");
        state.connection.execute_batch("WITH RECURSIVE n(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM n WHERE i<65535) INSERT INTO dirty_range(range_index,noted_ms) SELECT i*16,100 FROM n; INSERT INTO range_state(range_index,range_tag) SELECT range_index,zeroblob(32) FROM dirty_range;").expect("synthetic dirty metadata");
        state
            .transaction(|s| s.begin_range_capture(false))
            .expect("capture stamps");
        let mut ranges = RangeSet::default();
        state.captured_dirty_ranges(&mut ranges).expect("bitmap");
        assert_eq!(ranges.len(), 65_536);
        assert!(ranges.storage_bytes() <= 128 * 1024);
        for (index, range) in ranges.iter().enumerate() {
            assert_eq!(range, index as u64 * 16);
        }
        let mut visited = 0;
        state
            .visit_range_tags(0, MAX_RANGES, &mut |index, tag| {
                assert_eq!(index, visited * 16);
                assert_eq!(*tag, [0; 32]);
                visited += 1;
                Ok(())
            })
            .expect("stream removed tags");
        assert_eq!(visited, 65_536);
        state.add_dirty_ranges([32], 200).expect("later write");
        state
            .transaction(|s| s.clear_captured_dirty_ranges())
            .expect("promote");
        assert_eq!(
            state
                .connection
                .query_row("SELECT count(*) FROM dirty_range", [], |row| row
                    .get::<_, i64>(0))
                .expect("dirty count"),
            1
        );
        assert_eq!(
            state
                .connection
                .query_row("SELECT range_index FROM dirty_range", [], |row| row
                    .get::<_, i64>(0))
                .expect("remaining write"),
            32
        );
        assert_eq!(
            state
                .connection
                .query_row("SELECT count(*) FROM snapshot_dirty", [], |row| row
                    .get::<_, i64>(0))
                .expect("pending count"),
            0
        );
    }
}
