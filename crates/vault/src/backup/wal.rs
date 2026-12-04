use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use super::{Result, invariant};

const WAL_HEADER: u64 = 32;
const FRAME_HEADER: u64 = 24;
const MAGIC_LE: u32 = 0x377f_0682;
const MAGIC_BE: u32 = 0x377f_0683;

#[must_use]
pub fn wal_path(db: &Path) -> PathBuf {
    let mut path = db.as_os_str().to_owned();
    path.push("-wal");
    PathBuf::from(path)
}

pub const MAX_RANGES: u64 = (super::tree::LEAF_RANGES * super::tree::LEAF_RANGES) as u64;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RangeSet {
    words: Vec<u64>,
    count: usize,
}
impl RangeSet {
    pub fn insert(&mut self, index: u64) -> Result<()> {
        if index >= MAX_RANGES {
            return Err(invariant("database range exceeds the physical tree"));
        }
        self.union_word(index as usize / 64, 1 << (index % 64));
        Ok(())
    }
    fn union_word(&mut self, index: usize, mask: u64) {
        if self.words.len() <= index {
            let capacity = (index + 1).next_power_of_two();
            self.words.reserve_exact(capacity - self.words.len());
            self.words.resize(index + 1, 0);
        }
        self.count += (mask & !self.words[index]).count_ones() as usize;
        self.words[index] |= mask;
    }
    #[must_use]
    pub const fn len(&self) -> usize {
        self.count
    }
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.count == 0
    }
    pub fn iter(&self) -> impl Iterator<Item = u64> + '_ {
        self.words.iter().enumerate().flat_map(|(index, word)| {
            let mut word = *word;
            std::iter::from_fn(move || {
                if word == 0 {
                    return None;
                }
                let bit = word.trailing_zeros();
                word &= word - 1;
                Some(index as u64 * 64 + u64::from(bit))
            })
        })
    }
    #[must_use]
    pub fn storage_bytes(&self) -> usize {
        self.words.capacity() * std::mem::size_of::<u64>()
    }
}

pub struct RangeIntoIter {
    words: std::iter::Enumerate<std::vec::IntoIter<u64>>,
    current: u64,
    base: u64,
}
impl Iterator for RangeIntoIter {
    type Item = u64;
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if self.current != 0 {
                let bit = self.current.trailing_zeros();
                self.current &= self.current - 1;
                return Some(self.base + u64::from(bit));
            }
            let (index, word) = self.words.next()?;
            self.base = index as u64 * 64;
            self.current = word;
        }
    }
}
impl IntoIterator for RangeSet {
    type Item = u64;
    type IntoIter = RangeIntoIter;
    fn into_iter(self) -> Self::IntoIter {
        RangeIntoIter {
            words: self.words.into_iter().enumerate(),
            current: 0,
            base: 0,
        }
    }
}

pub fn frame_ranges(db: &Path) -> Result<RangeSet> {
    Ok(frames_after(db, None)?.ranges)
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WalTail {
    pub salts: Option<[u8; 8]>,
    pub consumed_frames: u64,
    pub ranges: RangeSet,
    pub frames_read: u64,
    pub invalid_tail: bool,
    #[cfg(any(test, feature = "backup-test-support"))]
    pub peak_range_memory_bytes: usize,
}

fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes.try_into().expect("four-byte WAL word"))
}
fn stored_checksum(bytes: &[u8]) -> [u32; 2] {
    [be32(&bytes[..4]), be32(&bytes[4..8])]
}
fn checksum(bytes: &[u8], little: bool, mut sum: [u32; 2]) -> [u32; 2] {
    for pair in bytes.chunks_exact(8) {
        let a = if little {
            u32::from_le_bytes(pair[..4].try_into().expect("four-byte checksum word"))
        } else {
            be32(&pair[..4])
        };
        let b = if little {
            u32::from_le_bytes(pair[4..].try_into().expect("four-byte checksum word"))
        } else {
            be32(&pair[4..])
        };
        sum[0] = sum[0].wrapping_add(a).wrapping_add(sum[1]);
        sum[1] = sum[1].wrapping_add(b).wrapping_add(sum[0]);
    }
    sum
}

pub fn frames_after(db: &Path, position: Option<super::state::WalPosition>) -> Result<WalTail> {
    let mut file = match File::open(wal_path(db)) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(WalTail::default()),
        Err(e) => return Err(e.into()),
    };
    let mut header = [0_u8; WAL_HEADER as usize];
    let length = file.metadata()?.len();
    if length == 0 {
        return Ok(WalTail::default());
    }
    if file.read_exact(&mut header).is_err() {
        return Ok(WalTail {
            invalid_tail: true,
            ..WalTail::default()
        });
    }
    let magic = be32(&header[..4]);
    let page_size = u64::from(be32(&header[8..12]));
    let little = magic == MAGIC_LE;
    if !matches!(magic, MAGIC_LE | MAGIC_BE)
        || !(512..=65536).contains(&page_size)
        || !page_size.is_power_of_two()
        || checksum(&header[..24], little, [0; 2]) != stored_checksum(&header[24..])
    {
        return Ok(WalTail {
            invalid_tail: true,
            ..WalTail::default()
        });
    }
    let salts: [u8; 8] = header[16..24].try_into().expect("eight-byte WAL salts");
    let stride = FRAME_HEADER + page_size;
    let maximum = length.saturating_sub(WAL_HEADER) / stride;
    let start = position
        .filter(|p| {
            p.salt1.to_be_bytes() == salts[..4]
                && p.salt2.to_be_bytes() == salts[4..]
                && p.consumed_frames <= maximum
        })
        .map_or(0, |p| p.consumed_frames);
    let mut sum = stored_checksum(&header[24..]);
    let mut frame = [0_u8; FRAME_HEADER as usize];
    if start > 0 {
        file.seek(SeekFrom::Start(WAL_HEADER + (start - 1) * stride))?;
        file.read_exact(&mut frame)?;
        if frame[8..16] != salts || be32(&frame[..4]) == 0 || be32(&frame[4..8]) == 0 {
            return Ok(WalTail {
                salts: Some(salts),
                invalid_tail: true,
                ..WalTail::default()
            });
        }
        sum = stored_checksum(&frame[16..]);
    }
    let mut out = WalTail {
        salts: Some(salts),
        consumed_frames: start,
        ..WalTail::default()
    };
    let mut page = vec![0_u8; page_size as usize];
    let mut pending = RangeSet::default();
    let mut touched = Vec::<u16>::new();
    file.seek(SeekFrom::Start(WAL_HEADER + start * stride))?;
    for index in start..maximum {
        if file.read_exact(&mut frame).is_err() || frame[8..16] != salts {
            break;
        }
        if file.read_exact(&mut page).is_err() {
            break;
        }
        out.frames_read += 1;
        let number = be32(&frame[..4]);
        if number == 0 {
            break;
        }
        sum = checksum(&page, little, checksum(&frame[..8], little, sum));
        if sum != stored_checksum(&frame[16..]) {
            out.invalid_tail = true;
            break;
        }
        let range = (u64::from(number - 1) * page_size) / super::tree::RANGE_BYTES as u64;
        let word = range as usize / 64;
        if pending.words.get(word).copied().unwrap_or(0) == 0 {
            touched.push(u16::try_from(word).map_err(|_| invariant("invalid WAL range"))?);
        }
        pending.insert(range)?;
        if be32(&frame[4..8]) != 0 {
            out.consumed_frames = index + 1;
            for word in touched.drain(..) {
                let mask = std::mem::take(&mut pending.words[usize::from(word)]);
                out.ranges.union_word(usize::from(word), mask);
            }
            pending.count = 0;
        }
        #[cfg(any(test, feature = "backup-test-support"))]
        {
            out.peak_range_memory_bytes = out.peak_range_memory_bytes.max(
                pending.storage_bytes()
                    + out.ranges.storage_bytes()
                    + touched.capacity() * std::mem::size_of::<u16>(),
            );
        }
    }
    Ok(out)
}

impl WalTail {
    #[must_use]
    pub fn position(&self) -> Option<super::state::WalPosition> {
        self.salts.map(|s| super::state::WalPosition {
            salt1: be32(&s[..4]),
            salt2: be32(&s[4..]),
            consumed_frames: self.consumed_frames,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufWriter, Write};
    fn database() -> (tempfile::TempDir, PathBuf, rusqlite::Connection) {
        let directory = tempfile::tempdir().expect("directory");
        let path = directory.path().join("vault.db");
        let c = rusqlite::Connection::open(&path).expect("connection");
        c.pragma_update(None, "journal_mode", "wal").expect("WAL");
        c.pragma_update(None, "wal_autocheckpoint", 0)
            .expect("manual checkpoint");
        c.execute_batch("CREATE TABLE item(id INTEGER PRIMARY KEY, data BLOB); INSERT INTO item(data) VALUES(X'010203');").expect("initial commit");
        (directory, path, c)
    }
    fn copy_wal(directory: &Path, name: &str, bytes: &[u8]) -> PathBuf {
        let path = directory.join(name);
        std::fs::write(wal_path(&path), bytes).expect("writes WAL");
        path
    }
    #[test]
    fn rollback_tail_is_not_consumed_before_replacement_commit() {
        let (_dir, path, c) = database();
        let before = frames_after(&path, None).expect("initial");
        c.pragma_update(None, "cache_size", -64)
            .expect("small cache");
        c.execute_batch("BEGIN IMMEDIATE; INSERT INTO item(data) VALUES(zeroblob(4194304));")
            .expect("uncommitted spill");
        let allocated = std::fs::metadata(wal_path(&path)).expect("WAL").len();
        assert!(allocated > 32 + (before.consumed_frames + 16) * 4120);
        let uncommitted = frames_after(&path, before.position()).expect("uncommitted");
        assert!(uncommitted.frames_read > 16);
        assert_eq!(uncommitted.consumed_frames, before.consumed_frames);
        assert!(uncommitted.ranges.is_empty());
        c.execute_batch("ROLLBACK; INSERT INTO item(data) VALUES(X'040506');")
            .expect("replacement commit");
        let committed = frames_after(&path, uncommitted.position()).expect("committed");
        assert_eq!(committed.salts, before.salts);
        assert!(committed.consumed_frames > before.consumed_frames);
        assert!(!committed.ranges.is_empty());
        assert!(committed.consumed_frames < (allocated - 32) / 4120);
        assert_eq!(
            c.query_row("SELECT count(*) FROM item", [], |r| r.get::<_, i64>(0))
                .expect("rows"),
            2
        );
    }
    #[test]
    fn corrupt_commit_and_truncated_frame_never_advance_the_cursor() {
        let (dir, path, c) = database();
        let before = frames_after(&path, None).expect("initial");
        c.execute("INSERT INTO item(data) VALUES(X'99')", [])
            .expect("new commit");
        let bytes = std::fs::read(wal_path(&path)).expect("WAL");
        let page_size = u64::from(be32(&bytes[8..12]));
        let stride = 24 + page_size;
        let start = 32 + before.consumed_frames * stride;
        let mut corrupt = bytes.clone();
        corrupt[start as usize + 24] ^= 1;
        let bad = copy_wal(dir.path(), "corrupt.db", &corrupt);
        let tail = frames_after(&bad, before.position()).expect("corrupt tail");
        assert!(tail.invalid_tail);
        assert_eq!(tail.consumed_frames, before.consumed_frames);
        assert!(tail.ranges.is_empty());
        let truncated = copy_wal(
            dir.path(),
            "truncated.db",
            &bytes[..(start + stride - 1) as usize],
        );
        let tail = frames_after(&truncated, before.position()).expect("truncated tail");
        assert_eq!(tail.consumed_frames, before.consumed_frames);
        assert!(tail.ranges.is_empty());
    }
    #[test]
    fn stale_commit_marker_with_a_wrong_checksum_is_rejected() {
        let (dir, path, c) = database();
        let before = frames_after(&path, None).expect("initial");
        c.pragma_update(None, "cache_size", -64).expect("cache");
        c.execute_batch("BEGIN IMMEDIATE; INSERT INTO item(data) VALUES(zeroblob(4194304));")
            .expect("spill");
        let mut bytes = std::fs::read(wal_path(&path)).expect("WAL");
        let stride = 24 + u64::from(be32(&bytes[8..12]));
        let at = (32 + before.consumed_frames * stride) as usize;
        bytes[at + 4..at + 8].copy_from_slice(&4_u32.to_be_bytes());
        let path = copy_wal(dir.path(), "stale.db", &bytes);
        let tail = frames_after(&path, before.position()).expect("tail");
        assert!(tail.invalid_tail);
        assert!(tail.ranges.is_empty());
        assert_eq!(tail.consumed_frames, before.consumed_frames);
        c.execute_batch("ROLLBACK").expect("rollback");
    }
    #[test]
    fn both_checksum_byte_orders_validate_and_quiet_cursor_reads_no_frames() {
        let (dir, path, _c) = database();
        let normal = frames_after(&path, None).expect("normal");
        let quiet = frames_after(&path, normal.position()).expect("quiet");
        assert_eq!(quiet.frames_read, 0);
        assert!(quiet.ranges.is_empty());
        let original = std::fs::read(wal_path(&path)).expect("WAL");
        let page_size = be32(&original[8..12]) as usize;
        for magic in [MAGIC_LE, MAGIC_BE] {
            let mut bytes = original.clone();
            bytes[..4].copy_from_slice(&magic.to_be_bytes());
            let little = magic == MAGIC_LE;
            let mut sum = checksum(&bytes[..24], little, [0; 2]);
            bytes[24..28].copy_from_slice(&sum[0].to_be_bytes());
            bytes[28..32].copy_from_slice(&sum[1].to_be_bytes());
            for index in 0..normal.consumed_frames as usize {
                let at = 32 + index * (24 + page_size);
                sum = checksum(
                    &bytes[at + 24..at + 24 + page_size],
                    little,
                    checksum(&bytes[at..at + 8], little, sum),
                );
                bytes[at + 16..at + 20].copy_from_slice(&sum[0].to_be_bytes());
                bytes[at + 20..at + 24].copy_from_slice(&sum[1].to_be_bytes());
            }
            let path = copy_wal(dir.path(), &format!("endian-{magic}.db"), &bytes);
            let tail = frames_after(&path, None).expect("byte order");
            assert_eq!(tail.ranges, normal.ranges);
            assert_eq!(tail.consumed_frames, normal.consumed_frames);
            assert!(!tail.invalid_tail);
        }
    }

    #[test]
    fn many_committed_and_uncommitted_frames_keep_bounded_sorted_range_metadata() {
        let directory = tempfile::tempdir().expect("directory");
        let path = directory.path().join("synthetic.db");
        let mut file = BufWriter::new(File::create(wal_path(&path)).expect("WAL"));
        let salts = [1_u8, 2, 3, 4, 5, 6, 7, 8];
        let mut header = [0_u8; 32];
        header[..4].copy_from_slice(&MAGIC_LE.to_be_bytes());
        header[4..8].copy_from_slice(&3_007_000_u32.to_be_bytes());
        header[8..12].copy_from_slice(&512_u32.to_be_bytes());
        header[16..24].copy_from_slice(&salts);
        let mut sum = checksum(&header[..24], true, [0; 2]);
        header[24..28].copy_from_slice(&sum[0].to_be_bytes());
        header[28..32].copy_from_slice(&sum[1].to_be_bytes());
        file.write_all(&header).expect("header");
        let committed = MAX_RANGES / 64;
        let mut page = [0_u8; 512];
        for index in 0..committed * 2 {
            let range = if index < committed {
                MAX_RANGES - 1 - index * 64
            } else {
                (index - committed) * 64
            };
            let number = u32::try_from(range * 128 + 1).expect("page number");
            let mut frame = [0_u8; 24];
            frame[..4].copy_from_slice(&number.to_be_bytes());
            if index < committed {
                frame[4..8].copy_from_slice(&number.to_be_bytes());
            }
            frame[8..16].copy_from_slice(&salts);
            page[..8].copy_from_slice(&index.to_be_bytes());
            sum = checksum(&page, true, checksum(&frame[..8], true, sum));
            frame[16..20].copy_from_slice(&sum[0].to_be_bytes());
            frame[20..24].copy_from_slice(&sum[1].to_be_bytes());
            file.write_all(&frame).expect("frame");
            file.write_all(&page).expect("page");
        }
        file.flush().expect("WAL flush");
        drop(file);
        let tail = frames_after(&path, None).expect("tail");
        assert_eq!(tail.frames_read, committed * 2);
        assert_eq!(tail.consumed_frames, committed);
        assert_eq!(tail.ranges.len(), committed as usize);
        assert!(tail.ranges.storage_bytes() <= 128 * 1024);
        assert!(tail.peak_range_memory_bytes <= 2 * 128 * 1024 + 32 * 1024);
        for (index, range) in tail.ranges.iter().enumerate() {
            assert_eq!(range, index as u64 * 64 + 63);
        }
        let uncommitted = frames_after(&path, tail.position()).expect("uncommitted tail");
        assert_eq!(uncommitted.frames_read, committed);
        assert_eq!(uncommitted.consumed_frames, committed);
        assert!(uncommitted.ranges.is_empty());
        let mut full = RangeSet::default();
        for range in (0..MAX_RANGES).rev() {
            full.insert(range).expect("range");
        }
        assert_eq!(full.len() as u64, MAX_RANGES);
        assert!(full.storage_bytes() <= 128 * 1024);
        assert!(full.insert(MAX_RANGES).is_err());
        assert!(full.into_iter().eq(0..MAX_RANGES));
    }
}
