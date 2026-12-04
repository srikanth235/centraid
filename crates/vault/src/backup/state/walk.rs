use centraid_media::sealed::{Name, RecordsRef};
use rusqlite::params;

use super::{DeviceState, name_from_bytes, unsigned};
use crate::backup::{Result, invariant};

pub(crate) struct TreeWindow<'a> {
    state: &'a DeviceState,
}
impl<'a> TreeWindow<'a> {
    pub(crate) fn new(state: &'a DeviceState) -> Result<Self> {
        state.connection.execute_batch("CREATE TEMP TABLE IF NOT EXISTS backup_walk(name BLOB PRIMARY KEY CHECK(length(name)=32),reference BLOB NOT NULL CHECK(length(reference)=69 AND substr(reference,1,32)=name)) STRICT, WITHOUT ROWID; DELETE FROM temp.backup_walk; CREATE TEMP TABLE IF NOT EXISTS backup_walk_roots(name BLOB PRIMARY KEY CHECK(length(name)=32),reference BLOB CHECK(reference IS NULL OR (length(reference)=69 AND substr(reference,1,32)=name))) STRICT, WITHOUT ROWID; DELETE FROM temp.backup_walk_roots;")?;
        Ok(Self { state })
    }
    pub(crate) fn insert(&self, reference: &RecordsRef) -> Result<bool> {
        let encoded = reference.encode();
        let inserted = self.state.connection.prepare_cached("INSERT INTO temp.backup_walk(name,reference) VALUES(?1,?2) ON CONFLICT(name) DO NOTHING")?.execute(params![reference.name.as_bytes().as_slice(),encoded.as_slice()])?;
        if inserted == 0 {
            let prior: Vec<u8> = self.state.connection.query_row(
                "SELECT reference FROM temp.backup_walk WHERE name=?1",
                [reference.name.as_bytes().as_slice()],
                |row| row.get(0),
            )?;
            if prior != encoded {
                return Err(invariant("one records name has conflicting references"));
            }
        }
        Ok(inserted != 0)
    }
    pub(crate) fn count(&self) -> Result<u64> {
        Ok(unsigned(self.state.connection.query_row(
            "SELECT count(*) FROM temp.backup_walk",
            [],
            |row| row.get(0),
        )?))
    }
    pub(crate) fn page(&self, after: Option<&Name>) -> Result<Vec<RecordsRef>> {
        let lower = after.map_or_else(|| vec![0; 31], |name| name.as_bytes().to_vec());
        let mut query = self.state.connection.prepare(
            "SELECT reference FROM temp.backup_walk WHERE name>?1 ORDER BY name LIMIT 500",
        )?;
        let mut rows = query.query([lower])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let bytes: Vec<u8> = row.get(0)?;
            out.push(RecordsRef::decode(&bytes)?);
        }
        Ok(out)
    }
    pub(crate) fn select(&self, ordinals: &[u64]) -> Result<Vec<RecordsRef>> {
        if ordinals.len() > crate::backup::engine::SAMPLE_CHUNKS
            || ordinals.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err(invariant(
                "records sample ordinals are not bounded and distinct",
            ));
        }
        let mut ordinals = ordinals.iter().copied().peekable();
        let mut selected = Vec::new();
        let mut cursor = None;
        let mut ordinal = 0;
        while ordinals.peek().is_some() {
            let page = self.page(cursor.as_ref())?;
            if page.is_empty() {
                return Err(invariant("the sampled records population changed"));
            }
            for reference in page {
                if ordinals.peek() == Some(&ordinal) {
                    selected.push(reference);
                    ordinals.next();
                }
                ordinal += 1;
                cursor = Some(reference.name);
            }
        }
        Ok(selected)
    }
    pub(crate) fn root(&self, reference: &RecordsRef) -> Result<()> {
        self.state.connection.execute("INSERT INTO temp.backup_walk_roots(name,reference) VALUES(?1,?2) ON CONFLICT(name) DO UPDATE SET reference=COALESCE(backup_walk_roots.reference,excluded.reference)",params![reference.name.as_bytes().as_slice(),reference.encode().as_slice()])?;
        Ok(())
    }
    pub(crate) fn pinned_roots(&self) -> Result<()> {
        self.state.connection.execute("INSERT INTO temp.backup_walk_roots(name) SELECT p.root_name FROM pinned_checkpoint p JOIN gateway g ON g.gateway_id=p.gateway_id WHERE 1 ON CONFLICT(name) DO NOTHING",[])?;
        Ok(())
    }
    pub(crate) fn root_page(
        &self,
        after: Option<&Name>,
    ) -> Result<Vec<(Name, Option<RecordsRef>)>> {
        let lower = after.map_or_else(|| vec![0; 31], |name| name.as_bytes().to_vec());
        let mut query=self.state.connection.prepare("SELECT name,reference FROM temp.backup_walk_roots WHERE name>?1 ORDER BY name LIMIT 500")?;
        let mut rows = query.query([lower])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let name: Vec<u8> = row.get(0)?;
            let reference: Option<Vec<u8>> = row.get(1)?;
            out.push((
                name_from_bytes(&name)?,
                reference.as_deref().map(RecordsRef::decode).transpose()?,
            ));
        }
        Ok(out)
    }
    pub(crate) fn prune_nodes(&self) -> Result<usize> {
        Ok(self.state.connection.execute("DELETE FROM node WHERE NOT EXISTS(SELECT 1 FROM temp.backup_walk w WHERE w.name=node.name)",[])?)
    }
}
impl Drop for TreeWindow<'_> {
    fn drop(&mut self) {
        let _ = self.state.connection.execute_batch(
            "DROP TABLE IF EXISTS temp.backup_walk; DROP TABLE IF EXISTS temp.backup_walk_roots",
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::{engine, tree};
    use centraid_media::sealed::{BackupKeys, Digest, EncodingProfile};

    #[test]
    fn disk_windows_deduplicate_records_preserve_sample_ordinals_and_prune_only_unkept_nodes() {
        let keys = BackupKeys::from_root(&[3; 32], &[4; 32]);
        let ranges = (0_u64..2000)
            .map(|index| {
                let mut bytes = [0; 32];
                bytes[..8].copy_from_slice(&(index % 777).to_be_bytes());
                RecordsRef {
                    name: Name::from_bytes(bytes),
                    digest: Digest::of(&bytes),
                    len: 65536,
                    profile: EncodingProfile::Raw,
                }
            })
            .collect::<Vec<_>>();
        let built = tree::assemble(
            &keys,
            tree::Header {
                writes: 7,
                user_version: 1,
                page_size: 4096,
                page_count: ranges.len() as u64 * 16,
                schema_digest: [11; 32],
                taken_at_ms: 1000,
                db_accumulator: [0; 32],
                parent_root: None,
                ancestors: Vec::new(),
            },
            &ranges,
            &[],
        )
        .expect("tree");
        let directory = tempfile::tempdir().expect("directory");
        let state = DeviceState::open(directory.path().join("state.db")).expect("state");
        for node in &built.nodes {
            state
                .put_node(&node.sealed.name, &node.plaintext)
                .expect("cache");
        }
        let source = tree::VerifiedSource {
            keys: &keys,
            source: &state,
        };
        let expected = tree::records_of(&source, &built.root).expect("small golden population");
        let window = TreeWindow::new(&state).expect("window");
        tree::visit_records(
            &source,
            &built.root,
            tree::WalkMode::Records,
            &mut |reference| window.insert(reference),
        )
        .expect("bounded walk");
        assert_eq!(window.count().expect("count"), expected.len() as u64);
        assert_eq!(
            window.page(None).expect("page")[0].name,
            Name::from_bytes([0; 32])
        );
        let mut cursor = None;
        let mut visited = 0;
        let mut pages = 0;
        loop {
            let page = window.page(cursor.as_ref()).expect("page");
            if page.is_empty() {
                break;
            }
            assert!(page.len() <= 500);
            visited += page.len();
            pages += 1;
            cursor = page.last().map(|reference| reference.name);
        }
        assert_eq!(visited, expected.len());
        assert_eq!(pages, 2);
        let mut ordinals = engine::draw(&keys, 3, expected.len() as u64, engine::SAMPLE_CHUNKS);
        ordinals.sort_unstable();
        let golden = expected
            .values()
            .copied()
            .enumerate()
            .filter_map(|(index, reference)| {
                ordinals
                    .binary_search(&(index as u64))
                    .is_ok()
                    .then_some(reference)
            })
            .collect::<Vec<_>>();
        assert_eq!(window.select(&ordinals).expect("selected"), golden);
        assert!(window.select(&[0, 0]).is_err());
        drop(window);
        state
            .put_node(&Name::from_bytes([255; 32]), b"orphan")
            .expect("orphan");
        let window = TreeWindow::new(&state).expect("node window");
        tree::visit_records(
            &source,
            &built.root,
            tree::WalkMode::Nodes,
            &mut |reference| window.insert(reference),
        )
        .expect("metadata walk");
        assert_eq!(
            window.count().expect("node count"),
            built.nodes.len() as u64
        );
        assert_eq!(window.prune_nodes().expect("prune"), 1);
        assert_eq!(
            state.node_count().expect("retained"),
            built.nodes.len() as u64
        );
        drop(window);
        assert_eq!(state.connection.query_row("SELECT count(*) FROM sqlite_temp_schema WHERE name IN('backup_walk','backup_walk_roots')",[],|row|row.get::<_,i64>(0)).expect("temporary cleanup"),0);
    }
}
