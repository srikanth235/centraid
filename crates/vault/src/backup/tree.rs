//! The tree (manifest v6): a snapshot as a set of small content-addressed
//! nodes ([#1212](https://github.com/srikanth235/centraid/issues/1212), spec §3).
//!
//! ```text
//! Root       writes, user_version, page_size, page_count, taken_at_ms, census,
//!            db_hash (or none), range_leaves: [Ref], blobs: Ref, directory: Ref
//! RangeLeaf  first_range_index, [Ref]   (at most 1024 ranges of 64 KiB, class records)
//! BlobsNode  depth, prefix, stats: BlobsStats,
//!            either children: [(byte, Ref)] (at most 256, by the next byte of h)
//!            or entries: [Entry] (at most 256, sorted by h)
//! Entry      h, kind: EntryKind, size, media_type, taken_at_ms (i64), original: [Ref], thumbnail: [Ref]
//! ```
//!
//! Every node is a pure function of its content, sealed as one chunk of class
//! `records`, so one changed range rewrites one leaf and the root, and one new
//! photo rewrites one path of blobs nodes plus its own chunks.
//!
//! ## ENCODING
//!
//! The signing scheme's canonical form: every field is `u32be(len) ‖ bytes`,
//! an unsigned integer is a field of eight `u64be` bytes, a signed timestamp
//! is a field of eight `i64be` bytes, a list is `u32be(count)` and
//! then its items, and the first two fields are the node-kind tag and
//! `u8(6)`. A decoder refuses anything the encoder would not have written:
//! trailing bytes, an unsorted or oversized list, a ref of the wrong class,
//! mismatched `EntryKind`/refs, or mismatched leaf `BlobsStats`; internal
//! branch `BlobsStats` rollups are verified on full traversal ([`entries_of`]).
//!
//! ## WHERE A BLOB GOES
//!
//! A blob that is a derivative (the `out` of a thumb, preview or poster row)
//! carries its own chunks in `thumbnail` (class thumbnails) and an empty
//! `original`; an original carries `original` (class originals) and an empty
//! `thumbnail`; an excluded original carries neither. A blob whose bytes the
//! phone could not read has empty refs and is unheld.

use std::collections::{BTreeMap, BTreeSet};

use centraid_media::sealed::{
    self, BackupKeys, CHUNK_BYTES, Class, Name, PlaintextHash, REF_BYTES, Ref, Sealed,
};

use super::{PlaneError, Result, invariant};

/// The tree format's version byte.
pub const TREE_VERSION: u8 = 6;

/// Ranges one leaf names.
pub const LEAF_RANGES: usize = 1024;

/// Entries one blobs leaf holds before it splits by the next byte of `h`.
pub const LEAF_ENTRIES: usize = 256;

/// Maximum chunk refs stored inline in a [`BlobsNode`] leaf entry before spilling to a
/// [`ChunksNode`].
pub const INLINE_CHUNKS: usize = 64;

/// Maximum chunk refs stored in a single [`ChunksNode`].
pub const CHUNKS_PER_NODE: usize = 16_384;

/// The vault range: 64 KiB, a whole number of pages at any page size.
pub const RANGE_BYTES: usize = 64 * 1024;

/// Maximum ancestor checkpoint names carried in a [`Root`] (in addition to `parent_root`).
pub const MAX_ANCESTORS: usize = 64;

const KIND_ROOT: u8 = 1;
const KIND_LEAF: u8 = 2;
const KIND_BLOBS: u8 = 3;
const KIND_CHUNKS: u8 = 4;

/// What kind of blob an [`Entry`] represents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum EntryKind {
    Original = 1,
    Thumbnail = 2,
    ExcludedOriginal = 3,
}

impl EntryKind {
    #[must_use]
    pub const fn byte(self) -> u8 {
        self as u8
    }

    #[must_use]
    pub const fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            1 => Some(Self::Original),
            2 => Some(Self::Thumbnail),
            3 => Some(Self::ExcludedOriginal),
            _ => None,
        }
    }
}

/// One blob the vault claims, as the tree lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub h: PlaintextHash,
    pub kind: EntryKind,
    pub size: u64,
    pub media_type: String,
    pub taken_at_ms: i64,
    pub original: Vec<Ref>,
    pub thumbnail: Vec<Ref>,
}

/// How a stored [`LeafEntry`] references its sealed chunks: inline when at most
/// [`INLINE_CHUNKS`] chunks, or indirect through a [`ChunksNode`] (class `records`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChunksRef {
    Inline(Vec<Ref>),
    Indirect(Ref),
}

impl ChunksRef {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Inline(refs) => refs.is_empty(),
            Self::Indirect(_) => false,
        }
    }
}

/// One blob entry as stored inside a [`BlobsNode`] leaf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeafEntry {
    pub h: PlaintextHash,
    pub kind: EntryKind,
    pub size: u64,
    pub media_type: String,
    pub taken_at_ms: i64,
    pub original: ChunksRef,
    pub thumbnail: ChunksRef,
}

impl LeafEntry {
    /// The single-entry contribution to [`BlobsStats`].
    #[must_use]
    pub fn stats(&self) -> BlobsStats {
        let mut stats = BlobsStats::default();
        match self.kind {
            EntryKind::Original => {
                stats.orig_files = 1;
                stats.orig_bytes = self.size;
                if self.size > 0 && self.original.is_empty() {
                    stats.unheld_orig_files = 1;
                    stats.unheld_orig_bytes = self.size;
                }
            }
            EntryKind::Thumbnail => {
                stats.thumb_files = 1;
                stats.thumb_bytes = self.size;
                if self.size > 0 && self.thumbnail.is_empty() {
                    stats.unheld_thumb_files = 1;
                    stats.unheld_thumb_bytes = self.size;
                }
            }
            EntryKind::ExcludedOriginal => {
                stats.excluded_orig_files = 1;
                stats.excluded_orig_bytes = self.size;
            }
        }
        stats
    }
}

impl From<Entry> for LeafEntry {
    fn from(entry: Entry) -> Self {
        Self {
            h: entry.h,
            kind: entry.kind,
            size: entry.size,
            media_type: entry.media_type,
            taken_at_ms: entry.taken_at_ms,
            original: ChunksRef::Inline(entry.original),
            thumbnail: ChunksRef::Inline(entry.thumbnail),
        }
    }
}

/// An indirect chunk-list node for an entry with more than [`INLINE_CHUNKS`] chunks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunksNode {
    pub class: Class,
    pub chunks: Vec<Ref>,
    pub next: Option<Ref>,
}

/// Rolled-up counts and byte sizes across a [`BlobsNode`] subtree.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BlobsStats {
    pub orig_files: u64,
    pub orig_bytes: u64,
    pub thumb_files: u64,
    pub thumb_bytes: u64,
    pub unheld_orig_files: u64,
    pub unheld_orig_bytes: u64,
    pub unheld_thumb_files: u64,
    pub unheld_thumb_bytes: u64,
    pub excluded_orig_files: u64,
    pub excluded_orig_bytes: u64,
}

impl BlobsStats {
    /// Accumulate `other` into `self` with saturating addition.
    pub fn add_assign(&mut self, other: Self) {
        self.orig_files = self.orig_files.saturating_add(other.orig_files);
        self.orig_bytes = self.orig_bytes.saturating_add(other.orig_bytes);
        self.thumb_files = self.thumb_files.saturating_add(other.thumb_files);
        self.thumb_bytes = self.thumb_bytes.saturating_add(other.thumb_bytes);
        self.unheld_orig_files = self
            .unheld_orig_files
            .saturating_add(other.unheld_orig_files);
        self.unheld_orig_bytes = self
            .unheld_orig_bytes
            .saturating_add(other.unheld_orig_bytes);
        self.unheld_thumb_files = self
            .unheld_thumb_files
            .saturating_add(other.unheld_thumb_files);
        self.unheld_thumb_bytes = self
            .unheld_thumb_bytes
            .saturating_add(other.unheld_thumb_bytes);
        self.excluded_orig_files = self
            .excluded_orig_files
            .saturating_add(other.excluded_orig_files);
        self.excluded_orig_bytes = self
            .excluded_orig_bytes
            .saturating_add(other.excluded_orig_bytes);
    }

    fn sub_assign_checked(&mut self, other: Self) -> bool {
        let Some(orig_files) = self.orig_files.checked_sub(other.orig_files) else {
            return false;
        };
        let Some(orig_bytes) = self.orig_bytes.checked_sub(other.orig_bytes) else {
            return false;
        };
        let Some(thumb_files) = self.thumb_files.checked_sub(other.thumb_files) else {
            return false;
        };
        let Some(thumb_bytes) = self.thumb_bytes.checked_sub(other.thumb_bytes) else {
            return false;
        };
        let Some(unheld_orig_files) = self.unheld_orig_files.checked_sub(other.unheld_orig_files)
        else {
            return false;
        };
        let Some(unheld_orig_bytes) = self.unheld_orig_bytes.checked_sub(other.unheld_orig_bytes)
        else {
            return false;
        };
        let Some(unheld_thumb_files) = self
            .unheld_thumb_files
            .checked_sub(other.unheld_thumb_files)
        else {
            return false;
        };
        let Some(unheld_thumb_bytes) = self
            .unheld_thumb_bytes
            .checked_sub(other.unheld_thumb_bytes)
        else {
            return false;
        };
        let Some(excluded_orig_files) = self
            .excluded_orig_files
            .checked_sub(other.excluded_orig_files)
        else {
            return false;
        };
        let Some(excluded_orig_bytes) = self
            .excluded_orig_bytes
            .checked_sub(other.excluded_orig_bytes)
        else {
            return false;
        };
        self.orig_files = orig_files;
        self.orig_bytes = orig_bytes;
        self.thumb_files = thumb_files;
        self.thumb_bytes = thumb_bytes;
        self.unheld_orig_files = unheld_orig_files;
        self.unheld_orig_bytes = unheld_orig_bytes;
        self.unheld_thumb_files = unheld_thumb_files;
        self.unheld_thumb_bytes = unheld_thumb_bytes;
        self.excluded_orig_files = excluded_orig_files;
        self.excluded_orig_bytes = excluded_orig_bytes;
        true
    }
}

impl Entry {
    /// Whether the bytes the entry names are all listed (it is not an entry
    /// the phone could not read or an excluded original).
    #[must_use]
    pub fn has_bytes(&self) -> bool {
        match self.kind {
            EntryKind::Original => !self.original.is_empty() || self.size == 0,
            EntryKind::Thumbnail => !self.thumbnail.is_empty() || self.size == 0,
            EntryKind::ExcludedOriginal => false,
        }
    }

    /// Whether this in-scope entry has non-zero size yet lacks sealed chunk refs.
    #[must_use]
    pub fn is_unheld(&self) -> bool {
        match self.kind {
            EntryKind::Original => self.size > 0 && self.original.is_empty(),
            EntryKind::Thumbnail => self.size > 0 && self.thumbnail.is_empty(),
            EntryKind::ExcludedOriginal => false,
        }
    }

    /// The single-entry contribution to [`BlobsStats`].
    #[must_use]
    pub fn stats(&self) -> BlobsStats {
        let mut stats = BlobsStats::default();
        match self.kind {
            EntryKind::Original => {
                stats.orig_files = 1;
                stats.orig_bytes = self.size;
                if self.size > 0 && self.original.is_empty() {
                    stats.unheld_orig_files = 1;
                    stats.unheld_orig_bytes = self.size;
                }
            }
            EntryKind::Thumbnail => {
                stats.thumb_files = 1;
                stats.thumb_bytes = self.size;
                if self.size > 0 && self.thumbnail.is_empty() {
                    stats.unheld_thumb_files = 1;
                    stats.unheld_thumb_bytes = self.size;
                }
            }
            EntryKind::ExcludedOriginal => {
                stats.excluded_orig_files = 1;
                stats.excluded_orig_bytes = self.size;
            }
        }
        stats
    }

    /// The refs of one media class.
    #[must_use]
    pub fn refs(&self, class: Class) -> &[Ref] {
        match class {
            Class::Originals => &self.original,
            Class::Thumbnails => &self.thumbnail,
            Class::Records => &[],
        }
    }
}

/// A snapshot's root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    pub writes: u64,
    pub user_version: u64,
    pub page_size: u64,
    pub page_count: u64,
    pub taken_at_ms: u64,
    pub census: BTreeMap<String, u64>,
    /// BLAKE3 over every page, set only by a full read (spec §5).
    pub db_hash: Option<[u8; 32]>,
    pub range_leaves: Vec<Ref>,
    pub blobs: Ref,
    pub directory: Ref,
    /// Immediate predecessor checkpoint root name, or `None` for a founding snapshot.
    pub parent_root: Option<Name>,
    /// Bounded list (up to [`MAX_ANCESTORS`]) of earlier ancestor checkpoint root names so
    /// lineage remains verifiable even after intermediate unkept snapshots are pruned.
    pub ancestors: Vec<Name>,
}

impl Root {
    /// How many 64 KiB ranges the vault is.
    #[must_use]
    pub const fn range_count(&self) -> u64 {
        self.page_size
            .saturating_mul(self.page_count)
            .div_ceil(RANGE_BYTES as u64)
    }

    /// Whether `name` appears as this root's immediate parent or in its bounded ancestor list.
    #[must_use]
    pub fn has_ancestor(&self, name: &Name) -> bool {
        self.parent_root.as_ref() == Some(name) || self.ancestors.contains(name)
    }
}

/// How two checkpoints relate by immutable parent ancestry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineageOrder {
    /// Both names refer to the exact same checkpoint.
    Same,
    /// The first checkpoint descends from the second.
    FirstNewer,
    /// The second checkpoint descends from the first.
    SecondNewer,
    /// Neither checkpoint appears in the other's ancestry (divergent branches or disjoint history).
    Divergent,
}

/// Compare two checkpoints purely from their names and embedded ancestry.
#[must_use]
pub fn compare_lineage(a_name: &Name, a: &Root, b_name: &Name, b: &Root) -> LineageOrder {
    if a_name == b_name {
        return LineageOrder::Same;
    }
    match (a.has_ancestor(b_name), b.has_ancestor(a_name)) {
        (true, false) => LineageOrder::FirstNewer,
        (false, true) => LineageOrder::SecondNewer,
        _ => LineageOrder::Divergent,
    }
}

/// Derive a child checkpoint's bounded `ancestors` list from its immediate parent checkpoint.
#[must_use]
pub fn ancestors_from_parent(parent_name: &Name, parent: &Root) -> Vec<Name> {
    let mut out = Vec::with_capacity(MAX_ANCESTORS);
    let mut seen = BTreeSet::new();
    seen.insert(*parent_name);
    for name in parent.parent_root.iter().chain(parent.ancestors.iter()) {
        if out.len() >= MAX_ANCESTORS {
            break;
        }
        if seen.insert(*name) {
            out.push(*name);
        }
    }
    out
}

/// A leaf of range refs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangeLeaf {
    pub first: u64,
    pub ranges: Vec<Ref>,
}

/// A node of the blobs radix tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobsNode {
    pub depth: u8,
    pub prefix: Vec<u8>,
    pub stats: BlobsStats,
    pub body: BlobsBody,
}

/// What a blobs node holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlobsBody {
    Children(Vec<(u8, Ref)>),
    Entries(Vec<LeafEntry>),
}

/// Any node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Root(Box<Root>),
    Leaf(RangeLeaf),
    Blobs(BlobsNode),
    Chunks(ChunksNode),
}

// ─── canonical encoding ─────────────────────────────────────────────────────

#[derive(Default)]
struct Writer(Vec<u8>);

impl Writer {
    fn field(&mut self, bytes: &[u8]) {
        self.0
            .extend_from_slice(&u32::try_from(bytes.len()).unwrap_or(u32::MAX).to_be_bytes());
        self.0.extend_from_slice(bytes);
    }

    fn int(&mut self, value: u64) {
        self.field(&value.to_be_bytes());
    }

    fn signed_int(&mut self, value: i64) {
        self.field(&value.to_be_bytes());
    }

    fn count(&mut self, count: usize) {
        self.0
            .extend_from_slice(&u32::try_from(count).unwrap_or(u32::MAX).to_be_bytes());
    }

    fn reference(&mut self, reference: &Ref) {
        self.field(&reference.encode());
    }

    fn header(kind: u8) -> Self {
        let mut writer = Self::default();
        writer.field(&[kind]);
        writer.field(&[TREE_VERSION]);
        writer
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.0.len() < n {
            return Err(invariant("a tree node is cut short"));
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn field(&mut self) -> Result<&'a [u8]> {
        let len = u32::from_be_bytes(
            self.take(4)?
                .try_into()
                .map_err(|_| invariant("a tree node is cut short"))?,
        );
        self.take(usize::try_from(len).unwrap_or(usize::MAX))
    }

    fn int(&mut self) -> Result<u64> {
        let bytes: [u8; 8] = self
            .field()?
            .try_into()
            .map_err(|_| invariant("a tree node's integer is not eight bytes"))?;
        Ok(u64::from_be_bytes(bytes))
    }

    fn signed_int(&mut self) -> Result<i64> {
        let bytes: [u8; 8] = self
            .field()?
            .try_into()
            .map_err(|_| invariant("a tree node's signed integer is not eight bytes"))?;
        Ok(i64::from_be_bytes(bytes))
    }

    fn count(&mut self, most: usize, min_item_bytes: usize) -> Result<usize> {
        let count = u32::from_be_bytes(
            self.take(4)?
                .try_into()
                .map_err(|_| invariant("a tree node is cut short"))?,
        );
        let count = usize::try_from(count).unwrap_or(usize::MAX);
        if count > most {
            return Err(invariant("a tree node lists more than it may"));
        }
        if count > self.0.len() / min_item_bytes.max(1) {
            return Err(invariant("a tree node is cut short"));
        }
        Ok(count)
    }

    fn reference(&mut self, class: Class) -> Result<Ref> {
        let reference = Ref::decode(self.field()?)?;
        if reference.class != class {
            return Err(invariant("a tree node names an object of the wrong class"));
        }
        Ok(reference)
    }

    fn byte(&mut self) -> Result<u8> {
        match self.field()? {
            [one] => Ok(*one),
            _ => Err(invariant("a tree node's byte field is not one byte")),
        }
    }

    fn finish(self) -> Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(invariant("bytes follow a tree node"))
        }
    }
}

fn encode_chunks_ref(w: &mut Writer, chunks: &ChunksRef) {
    match chunks {
        ChunksRef::Inline(refs) => {
            w.field(&[0]);
            w.count(refs.len());
            for chunk in refs {
                w.reference(chunk);
            }
        }
        ChunksRef::Indirect(reference) => {
            w.field(&[1]);
            w.reference(reference);
        }
    }
}

fn decode_chunks_ref(r: &mut Reader<'_>, class: Class) -> Result<ChunksRef> {
    match r.byte()? {
        0 => {
            let count = r.count(INLINE_CHUNKS, 4 + REF_BYTES)?;
            let mut refs = Vec::with_capacity(count);
            for _ in 0..count {
                refs.push(r.reference(class)?);
            }
            Ok(ChunksRef::Inline(refs))
        }
        1 => Ok(ChunksRef::Indirect(r.reference(Class::Records)?)),
        _ => Err(invariant("a chunks ref has an invalid tag")),
    }
}

impl Node {
    /// The canonical plaintext.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::Root(root) => {
                let mut w = Writer::header(KIND_ROOT);
                w.int(root.writes);
                w.int(root.user_version);
                w.int(root.page_size);
                w.int(root.page_count);
                w.int(root.taken_at_ms);
                w.count(root.census.len());
                for (table, rows) in &root.census {
                    w.field(table.as_bytes());
                    w.int(*rows);
                }
                w.field(root.db_hash.as_ref().map_or(&[][..], |hash| &hash[..]));
                w.count(root.range_leaves.len());
                for leaf in &root.range_leaves {
                    w.reference(leaf);
                }
                w.reference(&root.blobs);
                w.reference(&root.directory);
                w.field(
                    root.parent_root
                        .as_ref()
                        .map_or(&[][..], |name| name.as_bytes().as_slice()),
                );
                w.count(root.ancestors.len());
                for ancestor in &root.ancestors {
                    w.field(ancestor.as_bytes());
                }
                w.0
            }
            Self::Leaf(leaf) => {
                let mut w = Writer::header(KIND_LEAF);
                w.int(leaf.first);
                w.count(leaf.ranges.len());
                for range in &leaf.ranges {
                    w.reference(range);
                }
                w.0
            }
            Self::Blobs(node) => {
                let mut w = Writer::header(KIND_BLOBS);
                w.field(&[node.depth]);
                w.field(&node.prefix);
                w.int(node.stats.orig_files);
                w.int(node.stats.orig_bytes);
                w.int(node.stats.thumb_files);
                w.int(node.stats.thumb_bytes);
                w.int(node.stats.unheld_orig_files);
                w.int(node.stats.unheld_orig_bytes);
                w.int(node.stats.unheld_thumb_files);
                w.int(node.stats.unheld_thumb_bytes);
                w.int(node.stats.excluded_orig_files);
                w.int(node.stats.excluded_orig_bytes);
                match &node.body {
                    BlobsBody::Children(children) => {
                        w.field(&[0]);
                        w.count(children.len());
                        for (byte, child) in children {
                            w.field(&[*byte]);
                            w.reference(child);
                        }
                    }
                    BlobsBody::Entries(entries) => {
                        w.field(&[1]);
                        w.count(entries.len());
                        for entry in entries {
                            w.field(entry.h.as_bytes());
                            w.field(&[entry.kind.byte()]);
                            w.int(entry.size);
                            w.field(entry.media_type.as_bytes());
                            w.signed_int(entry.taken_at_ms);
                            encode_chunks_ref(&mut w, &entry.original);
                            encode_chunks_ref(&mut w, &entry.thumbnail);
                        }
                    }
                }
                w.0
            }
            Self::Chunks(node) => {
                let mut w = Writer::header(KIND_CHUNKS);
                w.field(&[node.class.byte()]);
                w.count(node.chunks.len());
                for chunk in &node.chunks {
                    w.reference(chunk);
                }
                match &node.next {
                    None => w.field(&[0]),
                    Some(next) => {
                        w.field(&[1]);
                        w.reference(next);
                    }
                }
                w.0
            }
        }
    }

    /// Read a node back, refusing anything the encoder would not write.
    ///
    /// # Errors
    /// A malformed, cut-short or non-canonical node.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader(bytes);
        let kind = r.byte()?;
        if r.byte()? != TREE_VERSION {
            return Err(invariant("a tree node is not version 6"));
        }
        let node = match kind {
            KIND_ROOT => {
                let writes = r.int()?;
                let user_version = r.int()?;
                let page_size = r.int()?;
                let page_count = r.int()?;
                if page_size.checked_mul(page_count).is_none() {
                    return Err(invariant("a root's page_size * page_count overflows"));
                }
                let taken_at_ms = r.int()?;
                let tables = r.count(100_000, 4 + 12)?;
                let mut census = BTreeMap::new();
                for _ in 0..tables {
                    let table = std::str::from_utf8(r.field()?)
                        .map_err(|_| invariant("a census table is not text"))?
                        .to_owned();
                    let rows = r.int()?;
                    if census.insert(table, rows).is_some() {
                        return Err(invariant("a census names a table twice"));
                    }
                }
                let db_hash = match r.field()? {
                    [] => None,
                    other => Some(
                        <[u8; 32]>::try_from(other)
                            .map_err(|_| invariant("a db_hash is not 32 bytes"))?,
                    ),
                };
                let leaves = r.count(1 << 20, 4 + REF_BYTES)?;
                let mut range_leaves = Vec::with_capacity(leaves);
                for _ in 0..leaves {
                    range_leaves.push(r.reference(Class::Records)?);
                }
                let blobs = r.reference(Class::Records)?;
                let directory = r.reference(Class::Records)?;
                let parent_root = match r.field()? {
                    [] => None,
                    other => Some(Name::from_bytes(
                        <[u8; 32]>::try_from(other)
                            .map_err(|_| invariant("a parent_root is not 32 bytes"))?,
                    )),
                };
                let ancestor_count = r.count(MAX_ANCESTORS, 4 + 32)?;
                if parent_root.is_none() && ancestor_count > 0 {
                    return Err(invariant("a root lists ancestors without a parent_root"));
                }
                let mut ancestors = Vec::with_capacity(ancestor_count);
                let mut seen_ancestors = BTreeSet::new();
                if let Some(parent) = parent_root {
                    seen_ancestors.insert(parent);
                }
                for _ in 0..ancestor_count {
                    let ancestor = Name::from_bytes(
                        <[u8; 32]>::try_from(r.field()?)
                            .map_err(|_| invariant("an ancestor name is not 32 bytes"))?,
                    );
                    if !seen_ancestors.insert(ancestor) {
                        return Err(invariant(
                            "a root's ancestors repeats parent_root or another ancestor",
                        ));
                    }
                    ancestors.push(ancestor);
                }
                Self::Root(Box::new(Root {
                    writes,
                    user_version,
                    page_size,
                    page_count,
                    taken_at_ms,
                    census,
                    db_hash,
                    range_leaves,
                    blobs,
                    directory,
                    parent_root,
                    ancestors,
                }))
            }
            KIND_LEAF => {
                let first = r.int()?;
                let count = r.count(LEAF_RANGES, 4 + REF_BYTES)?;
                let mut ranges = Vec::with_capacity(count);
                for _ in 0..count {
                    ranges.push(r.reference(Class::Records)?);
                }
                Self::Leaf(RangeLeaf { first, ranges })
            }
            KIND_BLOBS => {
                let depth = r.byte()?;
                let prefix = r.field()?.to_vec();
                if prefix.len() != usize::from(depth) {
                    return Err(invariant("a blobs node's prefix is not its depth"));
                }
                let stats = BlobsStats {
                    orig_files: r.int()?,
                    orig_bytes: r.int()?,
                    thumb_files: r.int()?,
                    thumb_bytes: r.int()?,
                    unheld_orig_files: r.int()?,
                    unheld_orig_bytes: r.int()?,
                    unheld_thumb_files: r.int()?,
                    unheld_thumb_bytes: r.int()?,
                    excluded_orig_files: r.int()?,
                    excluded_orig_bytes: r.int()?,
                };
                let body = match r.byte()? {
                    0 => {
                        let count = r.count(256, 5 + 4 + REF_BYTES)?;
                        let mut children: Vec<(u8, Ref)> = Vec::with_capacity(count);
                        for _ in 0..count {
                            let byte = r.byte()?;
                            if children.last().is_some_and(|(last, _)| *last >= byte) {
                                return Err(invariant("a blobs node's children are not sorted"));
                            }
                            children.push((byte, r.reference(Class::Records)?));
                        }
                        BlobsBody::Children(children)
                    }
                    1 => {
                        let count = r.count(LEAF_ENTRIES, 87)?;
                        let mut entries: Vec<LeafEntry> = Vec::with_capacity(count);
                        let mut computed_stats = BlobsStats::default();
                        for _ in 0..count {
                            let h = PlaintextHash::from_bytes(
                                <[u8; 32]>::try_from(r.field()?)
                                    .map_err(|_| invariant("an entry's hash is not 32 bytes"))?,
                            );
                            if entries.last().is_some_and(|last| last.h >= h) {
                                return Err(invariant("a blobs node's entries are not sorted"));
                            }
                            let kind_byte = r.byte()?;
                            let kind = EntryKind::from_byte(kind_byte)
                                .ok_or_else(|| invariant("an entry has an unknown kind"))?;
                            let size = r.int()?;
                            let media_type = std::str::from_utf8(r.field()?)
                                .map_err(|_| invariant("a media type is not text"))?
                                .to_owned();
                            let taken_at_ms = r.signed_int()?;
                            let original = decode_chunks_ref(&mut r, Class::Originals)?;
                            let thumbnail = decode_chunks_ref(&mut r, Class::Thumbnails)?;
                            match kind {
                                EntryKind::Original if !thumbnail.is_empty() => {
                                    return Err(invariant(
                                        "an original entry carries thumbnail refs",
                                    ));
                                }
                                EntryKind::Thumbnail if !original.is_empty() => {
                                    return Err(invariant(
                                        "a thumbnail entry carries original refs",
                                    ));
                                }
                                EntryKind::ExcludedOriginal
                                    if !original.is_empty() || !thumbnail.is_empty() =>
                                {
                                    return Err(invariant("an excluded entry carries refs"));
                                }
                                _ => {}
                            }
                            let entry = LeafEntry {
                                h,
                                kind,
                                size,
                                media_type,
                                taken_at_ms,
                                original,
                                thumbnail,
                            };
                            computed_stats.add_assign(entry.stats());
                            entries.push(entry);
                        }
                        if computed_stats != stats {
                            return Err(invariant("a blobs leaf's stats do not match its entries"));
                        }
                        BlobsBody::Entries(entries)
                    }
                    _ => return Err(invariant("a blobs node is neither children nor entries")),
                };
                Self::Blobs(BlobsNode {
                    depth,
                    prefix,
                    stats,
                    body,
                })
            }
            KIND_CHUNKS => {
                let class = match r.byte()? {
                    2 => Class::Thumbnails,
                    3 => Class::Originals,
                    _ => return Err(invariant("a chunks node has an invalid media class")),
                };
                let count = r.count(CHUNKS_PER_NODE, 4 + REF_BYTES)?;
                if count == 0 {
                    return Err(invariant("a chunks node is empty"));
                }
                let mut chunks = Vec::with_capacity(count);
                for _ in 0..count {
                    chunks.push(r.reference(class)?);
                }
                let next = match r.byte()? {
                    0 => None,
                    1 => Some(r.reference(Class::Records)?),
                    _ => return Err(invariant("a chunks node has an invalid next tag")),
                };
                Self::Chunks(ChunksNode {
                    class,
                    chunks,
                    next,
                })
            }
            _ => return Err(invariant("an unknown tree node kind")),
        };
        r.finish()?;
        Ok(node)
    }

    /// Seal as one chunk of class `records`.
    ///
    /// # Errors
    /// A node larger than a chunk (cannot happen within the node limits).
    pub fn seal(&self, keys: &BackupKeys) -> Result<Sealed> {
        Ok(sealed::seal(keys, Class::Records, &self.encode())?)
    }
}

/// A node whose plaintext is known, and the object it seals to.
#[derive(Debug, Clone)]
pub struct Made {
    pub sealed: Sealed,
    pub plaintext: Vec<u8>,
}

fn make(keys: &BackupKeys, node: &Node, out: &mut Vec<Made>) -> Result<Ref> {
    let plaintext = node.encode();
    if plaintext.len() > CHUNK_BYTES {
        return Err(invariant("a tree node is larger than a chunk"));
    }
    let sealed = sealed::seal(keys, Class::Records, &plaintext)?;
    let reference = sealed.reference();
    out.push(Made { sealed, plaintext });
    Ok(reference)
}

fn make_chunks_ref(
    keys: &BackupKeys,
    class: Class,
    refs: &[Ref],
    out: &mut Vec<Made>,
) -> Result<ChunksRef> {
    if refs.len() <= INLINE_CHUNKS {
        return Ok(ChunksRef::Inline(refs.to_vec()));
    }
    let mut next: Option<Ref> = None;
    for chunk_slice in refs.chunks(CHUNKS_PER_NODE).rev() {
        let node = Node::Chunks(ChunksNode {
            class,
            chunks: chunk_slice.to_vec(),
            next,
        });
        next = Some(make(keys, &node, out)?);
    }
    Ok(ChunksRef::Indirect(next.ok_or_else(|| {
        invariant("an indirect chunk list was empty")
    })?))
}

fn leaf_entry_from(keys: &BackupKeys, entry: &Entry, out: &mut Vec<Made>) -> Result<LeafEntry> {
    let original = make_chunks_ref(keys, Class::Originals, &entry.original, out)?;
    let thumbnail = make_chunks_ref(keys, Class::Thumbnails, &entry.thumbnail, out)?;
    Ok(LeafEntry {
        h: entry.h,
        kind: entry.kind,
        size: entry.size,
        media_type: entry.media_type.clone(),
        taken_at_ms: entry.taken_at_ms,
        original,
        thumbnail,
    })
}

fn build_leaves_incremental(
    keys: &BackupKeys,
    ranges: &[Ref],
    prior: Option<(&dyn NodeSource, &Root)>,
    out: &mut Vec<Made>,
) -> Result<Vec<Ref>> {
    ranges
        .chunks(LEAF_RANGES)
        .enumerate()
        .map(|(n, chunk)| {
            let first = (n * LEAF_RANGES) as u64;
            if let Some((source, prior_root)) = prior
                && let Some(prior_ref) = prior_root.range_leaves.get(n)
                && let Ok(Node::Leaf(prior_leaf)) = node_of(source, prior_ref)
                && prior_leaf.first == first
                && prior_leaf.ranges == chunk
            {
                return Ok(*prior_ref);
            }
            make(
                keys,
                &Node::Leaf(RangeLeaf {
                    first,
                    ranges: chunk.to_vec(),
                }),
                out,
            )
        })
        .collect()
}

/// The blobs radix tree for `entries`, which must be sorted by `h` and
/// distinct. A leaf over [`LEAF_ENTRIES`] splits by the next byte of `h`.
///
/// # Errors
/// Unsorted entries, or a node that does not seal.
pub fn build_blobs(keys: &BackupKeys, entries: &[Entry], out: &mut Vec<Made>) -> Result<Ref> {
    if entries.windows(2).any(|pair| pair[0].h >= pair[1].h) {
        return Err(invariant("blobs entries are not sorted and distinct"));
    }
    let (root_ref, _) = blobs_node(keys, entries, 0, out)?;
    Ok(root_ref)
}

/// Split a blobs leaf before it approaches [`CHUNK_BYTES`] (4 MiB), even when
/// it holds fewer than [`LEAF_ENTRIES`] entries.
const LEAF_TARGET_BYTES: usize = 3 * 1024 * 1024;

fn chunks_ref_encoded_bytes(len: usize) -> usize {
    let ref_bytes = 4 + REF_BYTES;
    if len <= INLINE_CHUNKS {
        5_usize
            .saturating_add(4)
            .saturating_add(len.saturating_mul(ref_bytes))
    } else {
        5_usize.saturating_add(ref_bytes)
    }
}

/// Exact encoded byte length of a [`BlobsNode`] carrying `entries` at `depth`.
fn entries_encoded_bytes(depth: usize, entries: &[Entry]) -> usize {
    // 10 (header) + 5 (depth) + 4 (prefix len) + depth + 120 (10 stats u64 fields) + 5 (body tag) + 4 (count) = 148 + depth
    let mut total = 148_usize.saturating_add(depth);
    for entry in entries {
        // 36 (h) + 5 (kind) + 12 (size) + 4 (media_type len) + 12 (taken_at_ms) = 69
        total = total
            .saturating_add(69)
            .saturating_add(entry.media_type.len())
            .saturating_add(chunks_ref_encoded_bytes(entry.original.len()))
            .saturating_add(chunks_ref_encoded_bytes(entry.thumbnail.len()));
    }
    total
}

fn blobs_node(
    keys: &BackupKeys,
    entries: &[Entry],
    depth: usize,
    out: &mut Vec<Made>,
) -> Result<(Ref, BlobsStats)> {
    let prefix = entries
        .first()
        .map(|entry| entry.h.as_bytes()[..depth].to_vec())
        .unwrap_or_default();
    let depth_byte = u8::try_from(depth).map_err(|_| invariant("a blobs tree is too deep"))?;
    let fits_leaf = entries.len() <= 1
        || depth >= 32
        || (entries.len() <= LEAF_ENTRIES
            && entries_encoded_bytes(depth, entries) <= LEAF_TARGET_BYTES);
    if fits_leaf {
        let mut stats = BlobsStats::default();
        let mut leaf_entries = Vec::with_capacity(entries.len());
        for entry in entries {
            stats.add_assign(entry.stats());
            leaf_entries.push(leaf_entry_from(keys, entry, out)?);
        }
        let reference = make(
            keys,
            &Node::Blobs(BlobsNode {
                depth: depth_byte,
                prefix,
                stats,
                body: BlobsBody::Entries(leaf_entries),
            }),
            out,
        )?;
        return Ok((reference, stats));
    }
    let mut children = Vec::new();
    let mut stats = BlobsStats::default();
    let mut start = 0;
    while start < entries.len() {
        let byte = entries[start].h.as_bytes()[depth];
        let end = start
            + entries[start..]
                .iter()
                .take_while(|entry| entry.h.as_bytes()[depth] == byte)
                .count();
        let (child_ref, child_stats) = blobs_node(keys, &entries[start..end], depth + 1, out)?;
        stats.add_assign(child_stats);
        children.push((byte, child_ref));
        start = end;
    }
    let reference = make(
        keys,
        &Node::Blobs(BlobsNode {
            depth: depth_byte,
            prefix,
            stats,
            body: BlobsBody::Children(children),
        }),
        out,
    )?;
    Ok((reference, stats))
}

fn has_prefix_in(set: &BTreeSet<PlaintextHash>, prefix: &[u8]) -> bool {
    if set.is_empty() {
        return false;
    }
    if prefix.is_empty() {
        return true;
    }
    let mut low = [0_u8; 32];
    low[..prefix.len()].copy_from_slice(prefix);
    let bound = PlaintextHash::from_bytes(low);
    set.range(bound..)
        .next()
        .is_some_and(|h| h.as_bytes().starts_with(prefix))
}

fn chunks_ref_matches(
    source: &dyn NodeSource,
    class: Class,
    stored: &ChunksRef,
    want: &[Ref],
) -> Result<bool> {
    match stored {
        ChunksRef::Inline(refs) => Ok(refs.as_slice() == want),
        ChunksRef::Indirect(_) => {
            if want.len() <= INLINE_CHUNKS {
                return Ok(false);
            }
            Ok(resolve_chunks(source, class, stored.clone())?.as_slice() == want)
        }
    }
}

fn leaf_entry_matches(source: &dyn NodeSource, stored: &LeafEntry, want: &Entry) -> Result<bool> {
    if stored.h != want.h
        || stored.kind != want.kind
        || stored.size != want.size
        || stored.media_type != want.media_type
        || stored.taken_at_ms != want.taken_at_ms
    {
        return Ok(false);
    }
    Ok(
        chunks_ref_matches(source, Class::Originals, &stored.original, &want.original)?
            && chunks_ref_matches(
                source,
                Class::Thumbnails,
                &stored.thumbnail,
                &want.thumbnail,
            )?,
    )
}

fn blobs_node_incremental(
    keys: &BackupKeys,
    entries: &[Entry],
    depth: usize,
    prior: Option<(&dyn NodeSource, &Ref)>,
    dirty: Option<&BTreeSet<PlaintextHash>>,
    out: &mut Vec<Made>,
) -> Result<(Ref, BlobsStats)> {
    let Some((source, prior_ref)) = prior else {
        return blobs_node(keys, entries, depth, out);
    };
    let prefix = entries
        .first()
        .map(|entry| entry.h.as_bytes()[..depth].to_vec())
        .unwrap_or_default();
    let depth_byte = u8::try_from(depth).map_err(|_| invariant("a blobs tree is too deep"))?;
    let fits_leaf = entries.len() <= 1
        || depth >= 32
        || (entries.len() <= LEAF_ENTRIES
            && entries_encoded_bytes(depth, entries) <= LEAF_TARGET_BYTES);
    let prior_node = blobs_node_of(source, prior_ref)?;
    if fits_leaf {
        if let BlobsBody::Entries(prior_leaf_entries) = prior_node.body {
            if dirty.is_some_and(|set| !has_prefix_in(set, &prefix)) {
                return Ok((*prior_ref, prior_node.stats));
            }
            let mut leaf_entries = Vec::with_capacity(entries.len());
            let mut stats = BlobsStats::default();
            for entry in entries {
                stats.add_assign(entry.stats());
                if let Ok(idx) = prior_leaf_entries.binary_search_by(|le| le.h.cmp(&entry.h)) {
                    let unchanged = dirty.is_some_and(|set| !set.contains(&entry.h))
                        || leaf_entry_matches(source, &prior_leaf_entries[idx], entry)?;
                    if unchanged {
                        leaf_entries.push(prior_leaf_entries[idx].clone());
                        continue;
                    }
                }
                leaf_entries.push(leaf_entry_from(keys, entry, out)?);
            }
            if leaf_entries == prior_leaf_entries {
                return Ok((*prior_ref, prior_node.stats));
            }
            let reference = make(
                keys,
                &Node::Blobs(BlobsNode {
                    depth: depth_byte,
                    prefix,
                    stats,
                    body: BlobsBody::Entries(leaf_entries),
                }),
                out,
            )?;
            return Ok((reference, stats));
        }
        return blobs_node(keys, entries, depth, out);
    }

    let BlobsBody::Children(prior_children) = prior_node.body else {
        return blobs_node(keys, entries, depth, out);
    };

    let mut new_children = Vec::new();
    let mut stats = prior_node.stats;
    let mut stats_ok = true;
    let mut changed = false;
    let mut pi = 0;
    let mut start = 0;
    let mut child_prefix = Vec::with_capacity(depth + 1);
    child_prefix.extend_from_slice(&prefix);
    child_prefix.push(0);

    while start < entries.len() {
        let byte = entries[start].h.as_bytes()[depth];
        let end = start
            + entries[start..]
                .iter()
                .take_while(|entry| entry.h.as_bytes()[depth] == byte)
                .count();
        while pi < prior_children.len() && prior_children[pi].0 < byte {
            changed = true;
            let old_stats = blobs_node_of(source, &prior_children[pi].1)?.stats;
            stats_ok &= stats.sub_assign_checked(old_stats);
            pi += 1;
        }
        child_prefix[depth] = byte;
        if pi < prior_children.len() && prior_children[pi].0 == byte {
            let prior_child = prior_children[pi].1;
            pi += 1;
            if dirty.is_some_and(|set| !has_prefix_in(set, &child_prefix)) {
                new_children.push((byte, prior_child));
            } else {
                let old_child_stats = blobs_node_of(source, &prior_child)?.stats;
                let (new_child_ref, new_child_stats) = blobs_node_incremental(
                    keys,
                    &entries[start..end],
                    depth + 1,
                    Some((source, &prior_child)),
                    dirty,
                    out,
                )?;
                if new_child_ref != prior_child {
                    changed = true;
                    stats_ok &= stats.sub_assign_checked(old_child_stats);
                    stats.add_assign(new_child_stats);
                }
                new_children.push((byte, new_child_ref));
            }
        } else {
            changed = true;
            let (new_child_ref, new_child_stats) =
                blobs_node(keys, &entries[start..end], depth + 1, out)?;
            stats.add_assign(new_child_stats);
            new_children.push((byte, new_child_ref));
        }
        start = end;
    }
    while pi < prior_children.len() {
        changed = true;
        let old_stats = blobs_node_of(source, &prior_children[pi].1)?.stats;
        stats_ok &= stats.sub_assign_checked(old_stats);
        pi += 1;
    }
    if !changed {
        return Ok((*prior_ref, prior_node.stats));
    }
    if !stats_ok {
        return Err(invariant("a blobs branch's stats underflowed"));
    }
    let reference = make(
        keys,
        &Node::Blobs(BlobsNode {
            depth: depth_byte,
            prefix,
            stats,
            body: BlobsBody::Children(new_children),
        }),
        out,
    )?;
    Ok((reference, stats))
}

pub(super) fn replace_entries(
    keys: &BackupKeys,
    source: &dyn NodeSource,
    prior: &Ref,
    changed: &BTreeMap<PlaintextHash, Entry>,
    dirty: &BTreeSet<PlaintextHash>,
    out: &mut Vec<Made>,
) -> Result<(Ref, BlobsStats)> {
    let mut node = blobs_node_of(source, prior)?;
    match &mut node.body {
        BlobsBody::Entries(old) => {
            let entries = old
                .iter()
                .map(|leaf| match changed.get(&leaf.h) {
                    Some(entry) => Ok(entry.clone()),
                    None => resolve_leaf_entry(source, leaf.clone()),
                })
                .collect::<Result<Vec<_>>>()?;
            blobs_node_incremental(
                keys,
                &entries,
                usize::from(node.depth),
                Some((source, prior)),
                Some(dirty),
                out,
            )
        }
        BlobsBody::Children(children) => {
            let mut prefix = node.prefix.clone();
            for (byte, child) in children {
                prefix.push(*byte);
                if has_prefix_in(dirty, &prefix) {
                    let previous = blobs_node_of(source, child)?.stats;
                    let (next, stats) = replace_entries(keys, source, child, changed, dirty, out)?;
                    if !node.stats.sub_assign_checked(previous) {
                        return Err(invariant("a blobs branch's stats underflowed"));
                    }
                    node.stats.add_assign(stats);
                    *child = next;
                }
                prefix.pop();
            }
            let stats = node.stats;
            Ok((make(keys, &Node::Blobs(node), out)?, stats))
        }
    }
}

/// Where a walk finds a node by name: the device's node cache, or a map.
pub trait NodeSource {
    /// The node's plaintext, when this source holds it.
    ///
    /// # Errors
    /// The source's own failure.
    fn plaintext(&self, name: &Name) -> Result<Option<Vec<u8>>>;

    fn referenced(&self, reference: &Ref) -> Result<Option<Vec<u8>>> {
        self.plaintext(&reference.name)
    }
}

impl NodeSource for BTreeMap<Name, Vec<u8>> {
    fn plaintext(&self, name: &Name) -> Result<Option<Vec<u8>>> {
        Ok(self.get(name).cloned())
    }
}

/// A node that a walk needed and the source did not hold.
fn node_of(source: &dyn NodeSource, reference: &Ref) -> Result<Node> {
    let plaintext = source
        .referenced(reference)?
        .ok_or_else(|| PlaneError::NodeMissing(reference.name))?;
    Node::decode(&plaintext)
}

fn blobs_node_of(source: &dyn NodeSource, reference: &Ref) -> Result<BlobsNode> {
    match node_of(source, reference)? {
        Node::Blobs(node) => Ok(node),
        _ => Err(invariant("a blobs ref names something else")),
    }
}

fn chunks_node_of(source: &dyn NodeSource, reference: &Ref, class: Class) -> Result<ChunksNode> {
    match node_of(source, reference)? {
        Node::Chunks(node) => {
            if node.class != class {
                return Err(invariant("a chunks node carries refs of the wrong class"));
            }
            Ok(node)
        }
        _ => Err(invariant("a chunks ref names something else")),
    }
}

fn resolve_chunks(source: &dyn NodeSource, class: Class, chunks: ChunksRef) -> Result<Vec<Ref>> {
    match chunks {
        ChunksRef::Inline(refs) => Ok(refs),
        ChunksRef::Indirect(first) => {
            let mut out = Vec::new();
            let mut seen = BTreeSet::new();
            let mut current = Some(first);
            while let Some(reference) = current {
                if !seen.insert(reference.name) {
                    return Err(invariant("a chunks node chain has a cycle"));
                }
                let node = chunks_node_of(source, &reference, class)?;
                out.extend(node.chunks);
                current = node.next;
            }
            Ok(out)
        }
    }
}

fn resolve_leaf_entry(source: &dyn NodeSource, entry: LeafEntry) -> Result<Entry> {
    let original = resolve_chunks(source, Class::Originals, entry.original)?;
    let thumbnail = resolve_chunks(source, Class::Thumbnails, entry.thumbnail)?;
    Ok(Entry {
        h: entry.h,
        kind: entry.kind,
        size: entry.size,
        media_type: entry.media_type,
        taken_at_ms: entry.taken_at_ms,
        original,
        thumbnail,
    })
}

/// The root a ref names.
///
/// # Errors
/// A missing node, or one that is not a root.
pub fn root_of(source: &dyn NodeSource, reference: &Ref) -> Result<Root> {
    match node_of(source, reference)? {
        Node::Root(root) => Ok(*root),
        _ => Err(invariant("a root's name is not a root")),
    }
}

/// The rolled-up [`BlobsStats`] of the blobs subtree at `blobs`, in `O(1)` (1 node read).
///
/// Leaf rollups are verified on [`Node::decode`]; internal branch rollups are verified on full
/// traversal ([`entries_of`]).
///
/// # Errors
/// A missing or malformed node.
pub fn stats_of(source: &dyn NodeSource, blobs: &Ref) -> Result<BlobsStats> {
    Ok(blobs_node_of(source, blobs)?.stats)
}

/// Look up a single blob entry by `h` in `O(depth)`.
///
/// # Errors
/// A missing or malformed node.
pub fn lookup_entry(
    source: &dyn NodeSource,
    blobs: &Ref,
    h: &PlaintextHash,
) -> Result<Option<Entry>> {
    let mut current = *blobs;
    loop {
        let node = blobs_node_of(source, &current)?;
        if !h.as_bytes().starts_with(&node.prefix) {
            return Ok(None);
        }
        match node.body {
            BlobsBody::Entries(entries) => {
                return entries
                    .binary_search_by(|entry| entry.h.cmp(h))
                    .ok()
                    .map(|idx| resolve_leaf_entry(source, entries[idx].clone()))
                    .transpose();
            }
            BlobsBody::Children(children) => {
                let Some(&byte) = h.as_bytes().get(usize::from(node.depth)) else {
                    return Ok(None);
                };
                let Ok(idx) = children.binary_search_by_key(&byte, |(b, _)| *b) else {
                    return Ok(None);
                };
                current = children[idx].1;
            }
        }
    }
}

/// Entries in `new_blobs` that were added or changed relative to `old_blobs`,
/// skipping subtrees with identical [`Ref::name`].
///
/// # Errors
/// A missing or malformed node.
pub fn diff_entries(
    source: &dyn NodeSource,
    old_blobs: Option<&Ref>,
    new_blobs: &Ref,
) -> Result<Vec<Entry>> {
    let Some(old_blobs) = old_blobs else {
        return entries_of(source, new_blobs);
    };
    if old_blobs.name == new_blobs.name {
        return Ok(Vec::new());
    }
    let old_node = blobs_node_of(source, old_blobs)?;
    let new_node = blobs_node_of(source, new_blobs)?;
    match (old_node.body, new_node.body) {
        (BlobsBody::Entries(old_entries), BlobsBody::Entries(new_entries)) => {
            let mut out = Vec::new();
            let mut i = 0;
            let mut j = 0;
            while j < new_entries.len() {
                while i < old_entries.len() && old_entries[i].h < new_entries[j].h {
                    i += 1;
                }
                if i < old_entries.len() && old_entries[i].h == new_entries[j].h {
                    if old_entries[i] != new_entries[j] {
                        out.push(resolve_leaf_entry(source, new_entries[j].clone())?);
                    }
                    i += 1;
                } else {
                    out.push(resolve_leaf_entry(source, new_entries[j].clone())?);
                }
                j += 1;
            }
            Ok(out)
        }
        (BlobsBody::Children(old_children), BlobsBody::Children(new_children)) => {
            let mut out = Vec::new();
            let mut i = 0;
            let mut j = 0;
            while j < new_children.len() {
                let (new_byte, new_child) = new_children[j];
                while i < old_children.len() && old_children[i].0 < new_byte {
                    i += 1;
                }
                if i < old_children.len() && old_children[i].0 == new_byte {
                    let old_child = old_children[i].1;
                    if old_child.name != new_child.name {
                        out.extend(diff_entries(source, Some(&old_child), &new_child)?);
                    }
                    i += 1;
                } else {
                    out.extend(entries_of(source, &new_child)?);
                }
                j += 1;
            }
            Ok(out)
        }
        (BlobsBody::Entries(old_entries), BlobsBody::Children(new_children)) => {
            let new_entries = entries_from_children(source, new_children)?;
            let mut out = Vec::new();
            let mut i = 0;
            for entry in new_entries {
                while i < old_entries.len() && old_entries[i].h < entry.h {
                    i += 1;
                }
                if i < old_entries.len() && old_entries[i].h == entry.h {
                    if !leaf_entry_matches(source, &old_entries[i], &entry)? {
                        out.push(entry);
                    }
                    i += 1;
                } else {
                    out.push(entry);
                }
            }
            Ok(out)
        }
        (BlobsBody::Children(old_children), BlobsBody::Entries(new_entries)) => {
            let old_entries = entries_from_children(source, old_children)?;
            let mut out = Vec::new();
            let mut i = 0;
            for leaf_entry in new_entries {
                while i < old_entries.len() && old_entries[i].h < leaf_entry.h {
                    i += 1;
                }
                if i < old_entries.len() && old_entries[i].h == leaf_entry.h {
                    if !leaf_entry_matches(source, &leaf_entry, &old_entries[i])? {
                        out.push(resolve_leaf_entry(source, leaf_entry)?);
                    }
                    i += 1;
                } else {
                    out.push(resolve_leaf_entry(source, leaf_entry)?);
                }
            }
            Ok(out)
        }
    }
}

fn entries_from_children(source: &dyn NodeSource, children: Vec<(u8, Ref)>) -> Result<Vec<Entry>> {
    let mut out = Vec::new();
    for (_, child) in children {
        out.extend(entries_of(source, &child)?);
    }
    Ok(out)
}

fn collect_blobs_entries(
    source: &dyn NodeSource,
    reference: &Ref,
    out: &mut Vec<Entry>,
) -> Result<BlobsStats> {
    let node = blobs_node_of(source, reference)?;
    match node.body {
        BlobsBody::Entries(entries) => {
            for entry in entries {
                out.push(resolve_leaf_entry(source, entry)?);
            }
            Ok(node.stats)
        }
        BlobsBody::Children(children) => {
            let mut computed = BlobsStats::default();
            for (_, child) in children {
                computed.add_assign(collect_blobs_entries(source, &child, out)?);
            }
            if computed != node.stats {
                return Err(invariant(
                    "a blobs branch's stats do not match its children",
                ));
            }
            Ok(node.stats)
        }
    }
}

/// Every blobs entry of the tree whose blobs ref is `blobs`, sorted by `h`.
///
/// Verifies every internal branch node's rolled-up [`BlobsStats`] against the sum of its
/// children's stats (leaf rollups are verified by [`Node::decode`]).
///
/// # Errors
/// A missing or malformed node, or a blobs branch whose stats do not match its children.
pub fn entries_of(source: &dyn NodeSource, blobs: &Ref) -> Result<Vec<Entry>> {
    let mut out = Vec::new();
    collect_blobs_entries(source, blobs, &mut out)?;
    Ok(out)
}

fn collect_chunks_node_refs(
    source: &dyn NodeSource,
    class: Class,
    chunks: &ChunksRef,
    out: &mut BTreeMap<Name, Ref>,
) -> Result<()> {
    let ChunksRef::Indirect(first) = chunks else {
        return Ok(());
    };
    let mut current = Some(*first);
    while let Some(reference) = current {
        if out.insert(reference.name, reference).is_some() {
            break;
        }
        let node = chunks_node_of(source, &reference, class)?;
        current = node.next;
    }
    Ok(())
}

/// Every records-class ref reachable from a root: the root itself, its range
/// leaves, the range chunks, the blobs nodes, any indirect chunks nodes, and the directory.
///
/// # Errors
/// A missing or malformed node.
pub fn records_of(source: &dyn NodeSource, root_ref: &Ref) -> Result<BTreeMap<Name, Ref>> {
    let root = root_of(source, root_ref)?;
    let mut out = database_records_of(source, root_ref)?;
    let mut stack = vec![root.blobs];
    while let Some(reference) = stack.pop() {
        out.insert(reference.name, reference);
        match blobs_node_of(source, &reference)? {
            BlobsNode {
                body: BlobsBody::Children(children),
                ..
            } => {
                stack.extend(children.into_iter().map(|(_, child)| child));
            }
            BlobsNode {
                body: BlobsBody::Entries(entries),
                ..
            } => {
                for entry in &entries {
                    collect_chunks_node_refs(source, Class::Originals, &entry.original, &mut out)?;
                    collect_chunks_node_refs(
                        source,
                        Class::Thumbnails,
                        &entry.thumbnail,
                        &mut out,
                    )?;
                }
            }
        }
    }
    Ok(out)
}

pub(super) fn database_records_of(
    source: &dyn NodeSource,
    root_ref: &Ref,
) -> Result<BTreeMap<Name, Ref>> {
    let root = root_of(source, root_ref)?;
    let mut out = BTreeMap::new();
    out.insert(root_ref.name, *root_ref);
    out.insert(root.directory.name, root.directory);
    for leaf in &root.range_leaves {
        out.insert(leaf.name, *leaf);
        match node_of(source, leaf)? {
            Node::Leaf(leaf) => {
                for range in leaf.ranges {
                    out.insert(range.name, range);
                }
            }
            _ => return Err(invariant("a range leaf's ref names something else")),
        }
    }
    Ok(out)
}

fn collect_chunks_node_names(
    source: &dyn NodeSource,
    class: Class,
    chunks: &ChunksRef,
    visited: &mut BTreeSet<Name>,
) -> Result<()> {
    let ChunksRef::Indirect(first) = chunks else {
        return Ok(());
    };
    let mut current = Some(*first);
    while let Some(reference) = current {
        if !visited.insert(reference.name) {
            break;
        }
        let node = chunks_node_of(source, &reference, class)?;
        current = node.next;
    }
    Ok(())
}

/// Memoized collection of every node name (root, range leaves, blobs nodes, indirect chunks
/// nodes, directory) reachable from `root`, skipping subtrees whose [`Name`] is already in
/// `visited`.
///
/// # Errors
/// A missing or malformed node.
pub fn collect_nodes_into(
    source: &dyn NodeSource,
    root_ref: &Ref,
    visited: &mut BTreeSet<Name>,
) -> Result<()> {
    if !visited.insert(root_ref.name) {
        return Ok(());
    }
    let root = root_of(source, root_ref)?;
    visited.insert(root.directory.name);
    for leaf in &root.range_leaves {
        visited.insert(leaf.name);
    }
    let mut stack = Vec::new();
    if visited.insert(root.blobs.name) {
        stack.push(root.blobs);
    }
    while let Some(reference) = stack.pop() {
        match blobs_node_of(source, &reference)? {
            BlobsNode {
                body: BlobsBody::Children(children),
                ..
            } => {
                for (_, child) in children {
                    if !visited.insert(child.name) {
                        continue;
                    }
                    stack.push(child);
                }
            }
            BlobsNode {
                body: BlobsBody::Entries(entries),
                ..
            } => {
                for entry in &entries {
                    collect_chunks_node_names(source, Class::Originals, &entry.original, visited)?;
                    collect_chunks_node_names(
                        source,
                        Class::Thumbnails,
                        &entry.thumbnail,
                        visited,
                    )?;
                }
            }
        }
    }
    Ok(())
}

/// Every node (root, range leaves, blobs nodes, indirect chunks nodes, directory) of the tree a
/// root names: what the node cache keeps for it.
///
/// # Errors
/// A missing or malformed node.
pub fn nodes_of(source: &dyn NodeSource, root_ref: &Ref) -> Result<BTreeSet<Name>> {
    let mut visited = BTreeSet::new();
    collect_nodes_into(source, root_ref, &mut visited)?;
    Ok(visited)
}

/// Every ref of one media class reachable from a root's blobs tree.
///
/// # Errors
/// A missing or malformed node.
pub fn media_of(
    source: &dyn NodeSource,
    root_ref: &Ref,
    class: Class,
) -> Result<BTreeMap<Name, Ref>> {
    let root = root_of(source, root_ref)?;
    let mut out = BTreeMap::new();
    for entry in entries_of(source, &root.blobs)? {
        for chunk in entry.refs(class) {
            out.insert(chunk.name, *chunk);
        }
    }
    Ok(out)
}

fn collect_chunks_everything(
    source: &dyn NodeSource,
    class: Class,
    chunks: &ChunksRef,
    visited_nodes: &mut BTreeSet<Name>,
    keep_names: &mut BTreeSet<Name>,
) -> Result<()> {
    match chunks {
        ChunksRef::Inline(refs) => {
            for chunk in refs {
                keep_names.insert(chunk.name);
            }
        }
        ChunksRef::Indirect(first) => {
            let mut current = Some(*first);
            while let Some(reference) = current {
                keep_names.insert(reference.name);
                if !visited_nodes.insert(reference.name) {
                    break;
                }
                let node = chunks_node_of(source, &reference, class)?;
                for chunk in &node.chunks {
                    keep_names.insert(chunk.name);
                }
                current = node.next;
            }
        }
    }
    Ok(())
}

/// Memoized collection of every reachable object name (records, thumbnails, originals)
/// from `root`, skipping decoding any node whose [`Name`] is already in `visited_nodes`.
///
/// # Errors
/// A missing or malformed node.
pub fn collect_everything_into(
    source: &dyn NodeSource,
    root_ref: &Ref,
    visited_nodes: &mut BTreeSet<Name>,
    keep_names: &mut BTreeSet<Name>,
) -> Result<()> {
    keep_names.insert(root_ref.name);
    if !visited_nodes.insert(root_ref.name) {
        return Ok(());
    }
    let root = root_of(source, root_ref)?;
    keep_names.insert(root.directory.name);
    for leaf_ref in &root.range_leaves {
        keep_names.insert(leaf_ref.name);
        if !visited_nodes.insert(leaf_ref.name) {
            continue;
        }
        match node_of(source, leaf_ref)? {
            Node::Leaf(leaf) => {
                for range in leaf.ranges {
                    keep_names.insert(range.name);
                }
            }
            _ => return Err(invariant("a range leaf's ref names something else")),
        }
    }
    keep_names.insert(root.blobs.name);
    let mut stack = Vec::new();
    if visited_nodes.insert(root.blobs.name) {
        stack.push(root.blobs);
    }
    while let Some(reference) = stack.pop() {
        match blobs_node_of(source, &reference)? {
            BlobsNode {
                body: BlobsBody::Children(children),
                ..
            } => {
                for (_, child) in children {
                    keep_names.insert(child.name);
                    if visited_nodes.insert(child.name) {
                        stack.push(child);
                    }
                }
            }
            BlobsNode {
                body: BlobsBody::Entries(entries),
                ..
            } => {
                for entry in &entries {
                    collect_chunks_everything(
                        source,
                        Class::Originals,
                        &entry.original,
                        visited_nodes,
                        keep_names,
                    )?;
                    collect_chunks_everything(
                        source,
                        Class::Thumbnails,
                        &entry.thumbnail,
                        visited_nodes,
                        keep_names,
                    )?;
                }
            }
        }
    }
    Ok(())
}

/// Every name reachable from a root, of every class.
///
/// # Errors
/// A missing or malformed node.
pub fn everything_of(source: &dyn NodeSource, root_ref: &Ref) -> Result<BTreeSet<Name>> {
    let mut visited_nodes = BTreeSet::new();
    let mut names = BTreeSet::new();
    collect_everything_into(source, root_ref, &mut visited_nodes, &mut names)?;
    Ok(names)
}

/// The range refs of a root, in range order.
///
/// # Errors
/// A missing or malformed node.
pub fn ranges_of(source: &dyn NodeSource, root: &Root) -> Result<Vec<Ref>> {
    let mut out = Vec::new();
    for leaf in &root.range_leaves {
        match node_of(source, leaf)? {
            Node::Leaf(leaf) => out.extend(leaf.ranges),
            _ => return Err(invariant("a range leaf's ref names something else")),
        }
    }
    Ok(out)
}

/// A whole tree built in memory.
#[derive(Debug, Clone)]
pub struct Assembled {
    pub root: Ref,
    /// Every node sealed during this assembly, the root last.
    pub nodes: Vec<Made>,
}

impl Assembled {
    /// The nodes as a source for the walks above.
    #[must_use]
    pub fn source(&self) -> BTreeMap<Name, Vec<u8>> {
        self.nodes
            .iter()
            .map(|made| (made.sealed.name, made.plaintext.clone()))
            .collect()
    }
}

/// What a root records besides its children.
#[derive(Debug, Clone)]
pub struct Header {
    pub writes: u64,
    pub user_version: u64,
    pub page_size: u64,
    pub page_count: u64,
    pub taken_at_ms: u64,
    pub census: BTreeMap<String, u64>,
    pub db_hash: Option<[u8; 32]>,
    pub parent_root: Option<Name>,
    pub ancestors: Vec<Name>,
}

/// Build a whole tree from the vault's range refs, its blobs entries (sorted
/// by `h`) and the directory's ref.
///
/// # Errors
/// What [`build_blobs`] refuses, or a node that does not seal.
pub fn assemble(
    keys: &BackupKeys,
    header: Header,
    ranges: &[Ref],
    entries: &[Entry],
    directory: Ref,
) -> Result<Assembled> {
    assemble_incremental(keys, header, ranges, entries, directory, None, None)
}

/// Build a tree incrementally by reusing unchanged `RangeLeaf` and `BlobsNode` subtrees from
/// `prior` (when present) without re-serializing, compressing, or sealing them.
///
/// When `dirty_blobs` is `Some`, any `BlobsNode` subtree whose prefix contains no hash in
/// `dirty_blobs` is reused in `O(1)` without descending into it.
///
/// # Errors
/// Unsorted entries, missing/malformed prior nodes, or a node that does not seal.
pub fn assemble_incremental(
    keys: &BackupKeys,
    header: Header,
    ranges: &[Ref],
    entries: &[Entry],
    directory: Ref,
    prior: Option<(&dyn NodeSource, &Root)>,
    dirty_blobs: Option<&BTreeSet<PlaintextHash>>,
) -> Result<Assembled> {
    if entries.windows(2).any(|pair| pair[0].h >= pair[1].h) {
        return Err(invariant("blobs entries are not sorted and distinct"));
    }
    if header.parent_root.is_none() && !header.ancestors.is_empty() {
        return Err(invariant("a root lists ancestors without a parent_root"));
    }
    if header.ancestors.len() > MAX_ANCESTORS {
        return Err(invariant("a root lists more ancestors than allowed"));
    }
    let mut seen_ancestors = BTreeSet::new();
    if let Some(parent) = header.parent_root {
        seen_ancestors.insert(parent);
    }
    for ancestor in &header.ancestors {
        if !seen_ancestors.insert(*ancestor) {
            return Err(invariant(
                "a root's ancestors repeats parent_root or another ancestor",
            ));
        }
    }
    let mut nodes = Vec::new();
    let range_leaves = build_leaves_incremental(keys, ranges, prior, &mut nodes)?;
    let blobs = match prior {
        Some((_, prior_root)) if dirty_blobs.is_some_and(BTreeSet::is_empty) => prior_root.blobs,
        Some((source, prior_root)) => {
            let (root_ref, _) = blobs_node_incremental(
                keys,
                entries,
                0,
                Some((source, &prior_root.blobs)),
                dirty_blobs,
                &mut nodes,
            )?;
            root_ref
        }
        None => {
            let (root_ref, _) = blobs_node(keys, entries, 0, &mut nodes)?;
            root_ref
        }
    };
    let root = Node::Root(Box::new(Root {
        writes: header.writes,
        user_version: header.user_version,
        page_size: header.page_size,
        page_count: header.page_count,
        taken_at_ms: header.taken_at_ms,
        census: header.census,
        db_hash: header.db_hash,
        range_leaves,
        blobs,
        directory,
        parent_root: header.parent_root,
        ancestors: header.ancestors,
    }));
    let root_ref = make(keys, &root, &mut nodes)?;
    Ok(Assembled {
        root: root_ref,
        nodes,
    })
}

/// `REF_BYTES`, re-exported for callers that size lists.
pub const REF: usize = REF_BYTES;

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_ref(seed: u8) -> Ref {
        let keys = BackupKeys::from_root(&[0x11; 32]);
        sealed::seal(&keys, Class::Records, &[seed; 16])
            .expect("seals")
            .reference()
    }

    fn make_root(writes: u64, parent_root: Option<Name>, ancestors: Vec<Name>) -> (Name, Root) {
        let keys = BackupKeys::from_root(&[0x22; 32]);
        let root = Root {
            writes,
            user_version: 1,
            page_size: 4096,
            page_count: 16,
            taken_at_ms: writes * 1000,
            census: BTreeMap::new(),
            db_hash: None,
            range_leaves: Vec::new(),
            blobs: sample_ref(1),
            directory: sample_ref(2),
            parent_root,
            ancestors,
        };
        let sealed = Node::Root(Box::new(root.clone()))
            .seal(&keys)
            .expect("seals root");
        (sealed.name, root)
    }

    #[test]
    fn compare_lineage_handles_linear_pruned_and_divergent_equal_writes() {
        let (s1_name, s1) = make_root(1, None, Vec::new());
        let (s2_name, s2) = make_root(2, Some(s1_name), ancestors_from_parent(&s1_name, &s1));
        let (s3_name, s3) = make_root(3, Some(s2_name), ancestors_from_parent(&s2_name, &s2));
        let (s4_name, s4) = make_root(4, Some(s3_name), ancestors_from_parent(&s3_name, &s3));

        // Same checkpoint.
        assert_eq!(
            compare_lineage(&s1_name, &s1, &s1_name, &s1),
            LineageOrder::Same
        );
        // Direct parent-child linear ancestry.
        assert_eq!(
            compare_lineage(&s2_name, &s2, &s1_name, &s1),
            LineageOrder::FirstNewer
        );
        assert_eq!(
            compare_lineage(&s1_name, &s1, &s2_name, &s2),
            LineageOrder::SecondNewer
        );
        // Pruned intermediate snapshots (s2 and s3 absent; comparing s4 directly against s1).
        assert_eq!(
            compare_lineage(&s4_name, &s4, &s1_name, &s1),
            LineageOrder::FirstNewer
        );
        assert_eq!(
            compare_lineage(&s1_name, &s1, &s4_name, &s4),
            LineageOrder::SecondNewer
        );

        // Two divergent offline branches forked from s2 with identical `writes = 5`.
        let mut branch_a = Root {
            writes: 5,
            user_version: 1,
            page_size: 4096,
            page_count: 16,
            taken_at_ms: 5000,
            census: BTreeMap::from([("note".to_owned(), 1)]),
            db_hash: None,
            range_leaves: Vec::new(),
            blobs: sample_ref(10),
            directory: sample_ref(2),
            parent_root: Some(s2_name),
            ancestors: ancestors_from_parent(&s2_name, &s2),
        };
        let mut branch_b = branch_a.clone();
        branch_b.blobs = sample_ref(11);
        let keys = BackupKeys::from_root(&[0x22; 32]);
        let a_name = Node::Root(Box::new(branch_a.clone()))
            .seal(&keys)
            .expect("seals a")
            .name;
        let b_name = Node::Root(Box::new(branch_b.clone()))
            .seal(&keys)
            .expect("seals b")
            .name;
        assert_ne!(a_name, b_name);
        assert_eq!(branch_a.writes, branch_b.writes);
        assert_eq!(
            compare_lineage(&a_name, &branch_a, &b_name, &branch_b),
            LineageOrder::Divergent
        );
        // Both branches still recognize their shared ancestor s1.
        assert_eq!(
            compare_lineage(&a_name, &branch_a, &s1_name, &s1),
            LineageOrder::FirstNewer
        );
        assert_eq!(
            compare_lineage(&b_name, &branch_b, &s1_name, &s1),
            LineageOrder::FirstNewer
        );

        // Strict decode refuses ancestors without parent_root and duplicate ancestors.
        branch_a.parent_root = None;
        assert!(Node::decode(&Node::Root(Box::new(branch_a)).encode()).is_err());
        branch_b.ancestors.push(s1_name);
        assert!(Node::decode(&Node::Root(Box::new(branch_b)).encode()).is_err());
    }

    #[test]
    fn ancestors_from_parent_truncates_to_max_ancestors() {
        let mut prev_name = Name::from_bytes([1; 32]);
        let mut prev_root = make_root(1, None, Vec::new()).1;
        for step in 2..=80_u64 {
            let ancestors = ancestors_from_parent(&prev_name, &prev_root);
            assert!(ancestors.len() <= MAX_ANCESTORS);
            let (name, root) = make_root(step, Some(prev_name), ancestors);
            prev_name = name;
            prev_root = root;
        }
        assert_eq!(prev_root.ancestors.len(), MAX_ANCESTORS);
        let decoded = Node::decode(&Node::Root(Box::new(prev_root.clone())).encode())
            .expect("decodes bounded ancestors");
        assert_eq!(decoded, Node::Root(Box::new(prev_root)));
    }
}
