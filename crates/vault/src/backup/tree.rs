use std::collections::{BTreeMap, BTreeSet};

use centraid_media::sealed::{self, BackupKeys, Name, PlaintextHash, RecordsRef as Ref, Sealed};

use super::{PlaneError, Result, invariant};

pub const TREE_VERSION: u8 = 7;
pub const MIN_TREE_VERSION: u8 = TREE_VERSION;

#[must_use]
pub const fn is_supported_tree_version(version: u8) -> bool {
    version >= MIN_TREE_VERSION && version <= TREE_VERSION
}
pub const LEAF_RANGES: usize = 1024;
pub const LEAF_ENTRIES: usize = 256;
pub const RANGE_BYTES: usize = 64 * 1024;
pub const MAX_ANCESTORS: usize = 64;
pub const MAX_NODE_PLAINTEXT_BYTES: usize = 128 * 1024;
pub const RECORD_MEMORY_BYTES: usize = 768 * 1024;
pub const REF: usize = 69;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    pub writes: u64,
    pub user_version: u64,
    pub page_size: u64,
    pub page_count: u64,
    pub schema_digest: [u8; 32],
    pub taken_at_ms: u64,
    pub db_accumulator: [u8; 32],
    pub range_root: Ref,
    pub blob_set_root: Ref,
    pub parent_root: Option<Name>,
    pub ancestors: Vec<Name>,
}

impl Root {
    #[must_use]
    pub const fn range_count(&self) -> u64 {
        self.page_size
            .saturating_mul(self.page_count)
            .div_ceil(RANGE_BYTES as u64)
    }

    #[must_use]
    pub fn has_ancestor(&self, name: &Name) -> bool {
        self.parent_root.as_ref() == Some(name) || self.ancestors.contains(name)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineageOrder {
    Same,
    FirstNewer,
    SecondNewer,
    Divergent,
}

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

pub fn compare_lineage_with(
    a_name: &Name,
    a: &Root,
    b_name: &Name,
    b: &Root,
    mut load: impl FnMut(&Name) -> Result<Option<Root>>,
) -> Result<LineageOrder> {
    let direct = compare_lineage(a_name, a, b_name, b);
    if direct != LineageOrder::Divergent {
        return Ok(direct);
    }
    for (target, root, order) in [
        (b_name, a, LineageOrder::FirstNewer),
        (a_name, b, LineageOrder::SecondNewer),
    ] {
        let mut parent = root.parent_root;
        let mut seen = BTreeSet::new();
        for _ in 0..1024 {
            let Some(name) = parent else { break };
            if &name == target {
                return Ok(order);
            }
            if !seen.insert(name) {
                return Err(invariant("checkpoint ancestry contains a cycle"));
            }
            let Some(root) = load(&name)? else { break };
            if root.has_ancestor(target) {
                return Ok(order);
            }
            parent = root.parent_root;
        }
    }
    Ok(LineageOrder::Divergent)
}

#[must_use]
pub fn ancestors_from_parent(parent_name: &Name, parent: &Root) -> Vec<Name> {
    let mut seen = BTreeSet::from([*parent_name]);
    parent
        .parent_root
        .iter()
        .chain(&parent.ancestors)
        .filter(|name| seen.insert(**name))
        .take(MAX_ANCESTORS)
        .copied()
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangeBranch {
    pub leaves: Vec<Ref>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangeLeaf {
    pub first: u64,
    pub ranges: Vec<Ref>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct BlobSetItem {
    pub h: PlaintextHash,
    pub size: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BlobSetStats {
    pub blob_count: u64,
    pub total_bytes: u64,
}

impl BlobSetStats {
    fn add(self, other: Self) -> Result<Self> {
        Ok(Self {
            blob_count: self
                .blob_count
                .checked_add(other.blob_count)
                .ok_or_else(|| invariant("blob count overflow"))?,
            total_bytes: self
                .total_bytes
                .checked_add(other.total_bytes)
                .ok_or_else(|| invariant("blob bytes overflow"))?,
        })
    }
    fn sub(self, other: Self) -> Result<Self> {
        Ok(Self {
            blob_count: self
                .blob_count
                .checked_sub(other.blob_count)
                .ok_or_else(|| invariant("invalid blob count"))?,
            total_bytes: self
                .total_bytes
                .checked_sub(other.total_bytes)
                .ok_or_else(|| invariant("invalid blob bytes"))?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlobSetNode {
    pub prefix: Vec<u8>,
    pub stats: BlobSetStats,
    pub body: BlobSetBody,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlobSetBody {
    Children(Vec<(u8, Ref)>),
    Entries(Vec<BlobSetItem>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Root(Box<Root>),
    Branch(RangeBranch),
    Leaf(RangeLeaf),
    BlobSet(BlobSetNode),
}

#[derive(Default)]
struct Writer(Vec<u8>);
impl Writer {
    fn field(&mut self, bytes: &[u8]) {
        self.0
            .extend_from_slice(&(bytes.len() as u32).to_be_bytes());
        self.0.extend_from_slice(bytes);
    }
    fn int(&mut self, value: u64) {
        self.field(&value.to_be_bytes());
    }
    fn count(&mut self, count: usize) {
        self.0.extend_from_slice(&(count as u32).to_be_bytes());
    }
    fn reference(&mut self, reference: &Ref) {
        self.field(&reference.encode());
    }
    fn header(tag: u8) -> Self {
        let mut w = Self::default();
        w.field(&[tag]);
        w.field(&[TREE_VERSION]);
        w
    }
}
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8]> {
        if count > self.0.len() {
            return Err(invariant("a tree node is cut short"));
        }
        let (head, tail) = self.0.split_at(count);
        self.0 = tail;
        Ok(head)
    }
    fn fixed<const N: usize>(&mut self) -> Result<[u8; N]> {
        self.take(N)?
            .try_into()
            .map_err(|_| invariant("invalid fixed tree field"))
    }
    fn field(&mut self) -> Result<&'a [u8]> {
        let n = u32::from_be_bytes(self.fixed()?) as usize;
        self.take(n)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        self.field()?
            .try_into()
            .map_err(|_| invariant("invalid tree field length"))
    }
    fn int(&mut self) -> Result<u64> {
        Ok(u64::from_be_bytes(self.array()?))
    }
    fn byte(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }
    fn count(&mut self, max: usize, item: usize) -> Result<usize> {
        let n = u32::from_be_bytes(self.fixed()?) as usize;
        if n > max || n > self.0.len() / item.max(1) {
            return Err(invariant("invalid tree list length"));
        }
        Ok(n)
    }
    fn reference(&mut self) -> Result<Ref> {
        Ok(Ref::decode(&self.array::<REF>()?)?)
    }
    fn finish(self) -> Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(invariant("bytes follow a tree node"))
        }
    }
}

impl Node {
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut w = match self {
            Self::Root(_) => Writer::header(1),
            Self::Branch(_) => Writer::header(2),
            Self::Leaf(_) => Writer::header(3),
            Self::BlobSet(_) => Writer::header(4),
        };
        match self {
            Self::Root(root) => {
                for v in [
                    root.writes,
                    root.user_version,
                    root.page_size,
                    root.page_count,
                    root.taken_at_ms,
                ] {
                    w.int(v);
                }
                w.field(&root.schema_digest);
                w.field(&root.db_accumulator);
                w.reference(&root.range_root);
                w.reference(&root.blob_set_root);
                w.field(
                    root.parent_root
                        .as_ref()
                        .map_or(&[], |n| n.as_bytes().as_slice()),
                );
                w.count(root.ancestors.len());
                for n in &root.ancestors {
                    w.field(n.as_bytes());
                }
            }
            Self::Branch(branch) => {
                w.count(branch.leaves.len());
                for r in &branch.leaves {
                    w.reference(r);
                }
            }
            Self::Leaf(leaf) => {
                w.int(leaf.first);
                w.count(leaf.ranges.len());
                for r in &leaf.ranges {
                    w.reference(r);
                }
            }
            Self::BlobSet(node) => {
                w.field(&node.prefix);
                w.int(node.stats.blob_count);
                w.int(node.stats.total_bytes);
                match &node.body {
                    BlobSetBody::Children(children) => {
                        w.field(&[0]);
                        w.count(children.len());
                        for (byte, r) in children {
                            w.field(&[*byte]);
                            w.reference(r);
                        }
                    }
                    BlobSetBody::Entries(entries) => {
                        w.field(&[1]);
                        w.count(entries.len());
                        for e in entries {
                            w.0.extend_from_slice(e.h.as_bytes());
                            w.0.extend_from_slice(&e.size.to_be_bytes());
                        }
                    }
                }
            }
        }
        w.0
    }
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader(bytes);
        let tag = r.byte()?;
        let version = r.byte()?;
        let node = match version {
            TREE_VERSION => Self::decode_v7(&mut r, tag)?,
            _ => return Err(invariant("unsupported tree version")),
        };
        r.finish()?;
        Ok(node)
    }

    fn decode_v7(r: &mut Reader<'_>, tag: u8) -> Result<Self> {
        let node = match tag {
            1 => {
                let writes = r.int()?;
                let user_version = r.int()?;
                let page_size = r.int()?;
                let page_count = r.int()?;
                let taken_at_ms = r.int()?;
                let schema_digest = r.array()?;
                let db_accumulator = r.array()?;
                let range_root = r.reference()?;
                let blob_set_root = r.reference()?;
                let parent_root = match r.field()? {
                    [] => None,
                    n if n.len() == 32 => Some(Name::from_bytes(
                        n.try_into().map_err(|_| invariant("invalid parent"))?,
                    )),
                    _ => return Err(invariant("invalid parent")),
                };
                let count = r.count(MAX_ANCESTORS, 36)?;
                let mut ancestors = Vec::with_capacity(count);
                for _ in 0..count {
                    ancestors.push(Name::from_bytes(r.array()?));
                }
                let root = Root {
                    writes,
                    user_version,
                    page_size,
                    page_count,
                    schema_digest,
                    taken_at_ms,
                    db_accumulator,
                    range_root,
                    blob_set_root,
                    parent_root,
                    ancestors,
                };
                validate_root(&root)?;
                Self::Root(Box::new(root))
            }
            2 => {
                let n = r.count(LEAF_RANGES, 4 + REF)?;
                let mut leaves = Vec::with_capacity(n);
                for _ in 0..n {
                    leaves.push(r.reference()?);
                }
                Self::Branch(RangeBranch { leaves })
            }
            3 => {
                let first = r.int()?;
                let n = r.count(LEAF_RANGES, 4 + REF)?;
                if n == 0 || !first.is_multiple_of(LEAF_RANGES as u64) {
                    return Err(invariant("invalid range leaf"));
                }
                let mut ranges = Vec::with_capacity(n);
                for _ in 0..n {
                    ranges.push(r.reference()?);
                }
                Self::Leaf(RangeLeaf { first, ranges })
            }
            4 => {
                let prefix = r.field()?.to_vec();
                if prefix.len() > 32 {
                    return Err(invariant("invalid blob prefix"));
                }
                let stats = BlobSetStats {
                    blob_count: r.int()?,
                    total_bytes: r.int()?,
                };
                let body = match r.byte()? {
                    0 => {
                        if prefix.len() == 32 || stats.blob_count <= LEAF_ENTRIES as u64 {
                            return Err(invariant("blob branch exceeds hash length"));
                        }
                        let n = r.count(256, 5 + 4 + REF)?;
                        if n == 0 {
                            return Err(invariant("empty blob branch"));
                        }
                        let mut children = Vec::with_capacity(n);
                        for _ in 0..n {
                            children.push((r.byte()?, r.reference()?));
                        }
                        if children.windows(2).any(|p| p[0].0 >= p[1].0) {
                            return Err(invariant("unsorted blob children"));
                        }
                        BlobSetBody::Children(children)
                    }
                    1 => {
                        let n = r.count(LEAF_ENTRIES, 40)?;
                        let mut entries = Vec::with_capacity(n);
                        for _ in 0..n {
                            entries.push(BlobSetItem {
                                h: PlaintextHash::from_bytes(r.fixed()?),
                                size: u64::from_be_bytes(r.fixed()?),
                            });
                        }
                        if entries.windows(2).any(|p| p[0].h >= p[1].h)
                            || entries.iter().any(|e| !e.h.as_bytes().starts_with(&prefix))
                            || stats != stats_for(&entries)?
                        {
                            return Err(invariant("invalid blob leaf"));
                        }
                        BlobSetBody::Entries(entries)
                    }
                    _ => return Err(invariant("invalid blob body")),
                };
                Self::BlobSet(BlobSetNode {
                    prefix,
                    stats,
                    body,
                })
            }
            _ => return Err(invariant("unknown tree node kind")),
        };
        Ok(node)
    }
    pub fn seal(&self, keys: &BackupKeys) -> Result<Sealed> {
        seal_node_plaintext(keys, &self.encode())
    }
}

pub fn seal_node_plaintext(keys: &BackupKeys, plaintext: &[u8]) -> Result<Sealed> {
    if plaintext.len() > MAX_NODE_PLAINTEXT_BYTES {
        return Err(invariant("tree node exceeds the records memory bound"));
    }
    Ok(sealed::seal_records(keys, plaintext)?)
}

fn validate_root(root: &Root) -> Result<()> {
    if root.page_size < 512
        || root.page_size > 65536
        || !root.page_size.is_power_of_two()
        || root.page_count == 0
        || root.page_count.checked_mul(root.page_size).is_none()
        || root.range_count() > (LEAF_RANGES * LEAF_RANGES) as u64
    {
        return Err(invariant("invalid database dimensions"));
    }
    if root.ancestors.len() > MAX_ANCESTORS
        || (root.parent_root.is_none() && !root.ancestors.is_empty())
    {
        return Err(invariant("invalid root ancestry"));
    }
    let mut seen = BTreeSet::new();
    if let Some(parent) = root.parent_root {
        seen.insert(parent);
    }
    if root.ancestors.iter().any(|n| !seen.insert(*n)) {
        return Err(invariant("duplicate root ancestor"));
    }
    Ok(())
}

pub trait NodeSource {
    fn plaintext(&self, name: &Name) -> Result<Option<Vec<u8>>>;
}

pub struct VerifiedSource<'a> {
    pub keys: &'a BackupKeys,
    pub source: &'a dyn NodeSource,
}

impl NodeSource for VerifiedSource<'_> {
    fn plaintext(&self, name: &Name) -> Result<Option<Vec<u8>>> {
        let plaintext = self.source.plaintext(name)?;
        if let Some(bytes) = &plaintext
            && (bytes.len() > MAX_NODE_PLAINTEXT_BYTES
                || ![
                    sealed::EncodingProfile::Zstd157L3,
                    sealed::EncodingProfile::Raw,
                ]
                .into_iter()
                .any(|profile| {
                    sealed::name_of_with_profile(self.keys, sealed::Class::Records, profile, bytes)
                        == *name
                }))
        {
            return Err(centraid_media::sealed::SealedError::Damaged(
                "cached records do not match their keyed name or node bound",
            )
            .into());
        }
        Ok(plaintext)
    }
}
impl NodeSource for BTreeMap<Name, Vec<u8>> {
    fn plaintext(&self, name: &Name) -> Result<Option<Vec<u8>>> {
        Ok(self.get(name).cloned())
    }
}
fn node_of(source: &dyn NodeSource, reference: &Ref) -> Result<Node> {
    Node::decode(
        &source
            .plaintext(&reference.name)?
            .ok_or(PlaneError::NodeMissing(reference.name))?,
    )
}
pub fn root_of(source: &dyn NodeSource, reference: &Ref) -> Result<Root> {
    match node_of(source, reference)? {
        Node::Root(root) => Ok(*root),
        _ => Err(invariant("root reference names another node kind")),
    }
}
pub fn range_branch_of(source: &dyn NodeSource, reference: &Ref) -> Result<RangeBranch> {
    match node_of(source, reference)? {
        Node::Branch(n) => Ok(n),
        _ => Err(invariant("range branch reference names another node kind")),
    }
}
pub fn range_leaf_of(source: &dyn NodeSource, reference: &Ref) -> Result<RangeLeaf> {
    match node_of(source, reference)? {
        Node::Leaf(n) => Ok(n),
        _ => Err(invariant("range leaf reference names another node kind")),
    }
}
fn blob_node_of(source: &dyn NodeSource, reference: &Ref) -> Result<BlobSetNode> {
    match node_of(source, reference)? {
        Node::BlobSet(n) => Ok(n),
        _ => Err(invariant("blob reference names another node kind")),
    }
}
pub fn stats_of(source: &dyn NodeSource, reference: &Ref) -> Result<BlobSetStats> {
    Ok(blob_node_of(source, reference)?.stats)
}

#[derive(Debug, Clone)]
pub struct Made {
    pub sealed: Sealed,
    pub plaintext: Vec<u8>,
}
fn make(keys: &BackupKeys, node: Node, out: &mut Vec<Made>) -> Result<Ref> {
    let plaintext = node.encode();
    let sealed = seal_node_plaintext(keys, &plaintext)?;
    let reference = sealed.records_reference()?;
    out.push(Made { sealed, plaintext });
    Ok(reference)
}
fn stats_for(entries: &[BlobSetItem]) -> Result<BlobSetStats> {
    entries.iter().try_fold(BlobSetStats::default(), |s, e| {
        s.add(BlobSetStats {
            blob_count: 1,
            total_bytes: e.size,
        })
    })
}
fn build_blob_node(
    keys: &BackupKeys,
    prefix: Vec<u8>,
    entries: &[BlobSetItem],
    out: &mut Vec<Made>,
) -> Result<Ref> {
    let stats = stats_for(entries)?;
    let body = if entries.len() <= LEAF_ENTRIES {
        BlobSetBody::Entries(entries.to_vec())
    } else {
        let depth = prefix.len();
        if depth >= 32 {
            return Err(invariant("duplicate blob hashes"));
        }
        let mut children = Vec::new();
        let mut at = 0;
        while at < entries.len() {
            let byte = entries[at].h.as_bytes()[depth];
            let end = at + entries[at..].partition_point(|e| e.h.as_bytes()[depth] == byte);
            let mut child_prefix = prefix.clone();
            child_prefix.push(byte);
            children.push((
                byte,
                build_blob_node(keys, child_prefix, &entries[at..end], out)?,
            ));
            at = end;
        }
        BlobSetBody::Children(children)
    };
    make(
        keys,
        Node::BlobSet(BlobSetNode {
            prefix,
            stats,
            body,
        }),
        out,
    )
}
pub fn build_blobs(keys: &BackupKeys, entries: &[BlobSetItem], out: &mut Vec<Made>) -> Result<Ref> {
    if entries.windows(2).any(|p| p[0].h >= p[1].h) {
        return Err(invariant("blob set must be sorted and distinct"));
    }
    build_blob_node(keys, Vec::new(), entries, out)
}
fn collect_entries(
    source: &dyn NodeSource,
    reference: &Ref,
    expected_prefix: &[u8],
    out: &mut Vec<BlobSetItem>,
) -> Result<BlobSetStats> {
    let node = blob_node_of(source, reference)?;
    if node.prefix != expected_prefix {
        return Err(invariant("blob child has another prefix"));
    }
    match node.body {
        BlobSetBody::Entries(entries) => {
            out.extend(entries);
            Ok(node.stats)
        }
        BlobSetBody::Children(children) => {
            let mut sum = BlobSetStats::default();
            for (byte, child) in children {
                let mut prefix = expected_prefix.to_vec();
                prefix.push(byte);
                sum = sum.add(collect_entries(source, &child, &prefix, out)?)?;
            }
            if sum != node.stats {
                return Err(invariant("blob branch stats do not match children"));
            }
            Ok(sum)
        }
    }
}
pub fn entries_of(source: &dyn NodeSource, reference: &Ref) -> Result<Vec<BlobSetItem>> {
    let mut out = Vec::new();
    collect_entries(source, reference, &[], &mut out)?;
    Ok(out)
}
pub fn lookup_entry(
    source: &dyn NodeSource,
    reference: &Ref,
    h: &PlaintextHash,
) -> Result<Option<BlobSetItem>> {
    let mut current = *reference;
    let mut prefix = Vec::new();
    loop {
        let node = blob_node_of(source, &current)?;
        if node.prefix != prefix {
            return Err(invariant("blob lookup prefix mismatch"));
        }
        match node.body {
            BlobSetBody::Entries(entries) => {
                return Ok(entries
                    .binary_search_by_key(h, |e| e.h)
                    .ok()
                    .map(|i| entries[i]));
            }
            BlobSetBody::Children(children) => {
                let byte = h.as_bytes()[prefix.len()];
                let Ok(i) = children.binary_search_by_key(&byte, |x| x.0) else {
                    return Ok(None);
                };
                prefix.push(byte);
                current = children[i].1;
            }
        }
    }
}

struct Overlay<'a> {
    source: &'a dyn NodeSource,
    nodes: &'a [Made],
}
impl NodeSource for Overlay<'_> {
    fn plaintext(&self, name: &Name) -> Result<Option<Vec<u8>>> {
        match self.nodes.iter().rev().find(|n| n.sealed.name == *name) {
            Some(n) => Ok(Some(n.plaintext.clone())),
            None => self.source.plaintext(name),
        }
    }
}
fn update_blob_node(
    keys: &BackupKeys,
    source: &dyn NodeSource,
    prior: Option<Ref>,
    prefix: Vec<u8>,
    changes: &BTreeMap<PlaintextHash, Option<u64>>,
    out: &mut Vec<Made>,
) -> Result<(Ref, BlobSetStats)> {
    let Some(reference) = prior else {
        let entries = changes
            .iter()
            .filter_map(|(h, size)| size.map(|size| BlobSetItem { h: *h, size }))
            .collect::<Vec<_>>();
        let r = build_blob_node(keys, prefix, &entries, out)?;
        return Ok((r, stats_for(&entries)?));
    };
    let node = blob_node_of(source, &reference)?;
    if node.prefix != prefix {
        return Err(invariant("blob update prefix mismatch"));
    }
    if changes.is_empty() {
        return Ok((reference, node.stats));
    }
    match node.body {
        BlobSetBody::Entries(entries) => {
            let mut items = entries
                .into_iter()
                .map(|e| (e.h, e.size))
                .collect::<BTreeMap<_, _>>();
            for (h, size) in changes {
                match size {
                    Some(size) => {
                        items.insert(*h, *size);
                    }
                    None => {
                        items.remove(h);
                    }
                }
            }
            let entries = items
                .into_iter()
                .map(|(h, size)| BlobSetItem { h, size })
                .collect::<Vec<_>>();
            let stats = stats_for(&entries)?;
            let r = build_blob_node(keys, prefix, &entries, out)?;
            Ok((r, stats))
        }
        BlobSetBody::Children(children) => {
            let mut stats = node.stats;
            let depth = prefix.len();
            let mut children = children.into_iter().collect::<BTreeMap<_, _>>();
            let mut by_byte: BTreeMap<u8, BTreeMap<PlaintextHash, Option<u64>>> = BTreeMap::new();
            for (h, size) in changes {
                by_byte
                    .entry(h.as_bytes()[depth])
                    .or_default()
                    .insert(*h, *size);
            }
            for (byte, delta) in by_byte {
                let prior = children.get(&byte).copied();
                if let Some(r) = prior {
                    stats = stats.sub(stats_of(source, &r)?)?;
                }
                let mut p = prefix.clone();
                p.push(byte);
                let (r, s) = update_blob_node(keys, source, prior, p, &delta, out)?;
                stats = stats.add(s)?;
                if s.blob_count == 0 {
                    children.remove(&byte);
                } else {
                    children.insert(byte, r);
                }
            }
            if stats.blob_count <= LEAF_ENTRIES as u64 {
                let overlay = Overlay { source, nodes: out };
                let mut entries = Vec::new();
                for (byte, r) in &children {
                    let mut p = prefix.clone();
                    p.push(*byte);
                    collect_entries(&overlay, r, &p, &mut entries)?;
                }
                let r = build_blob_node(keys, prefix, &entries, out)?;
                return Ok((r, stats));
            }
            let r = make(
                keys,
                Node::BlobSet(BlobSetNode {
                    prefix,
                    stats,
                    body: BlobSetBody::Children(children.into_iter().collect()),
                }),
                out,
            )?;
            Ok((r, stats))
        }
    }
}
pub fn blob_set_update(
    keys: &BackupKeys,
    source: &dyn NodeSource,
    prior: Option<&Ref>,
    added: &[BlobSetItem],
    removed: &[PlaintextHash],
    out: &mut Vec<Made>,
) -> Result<Ref> {
    if added.is_empty()
        && removed.is_empty()
        && let Some(r) = prior
    {
        return Ok(*r);
    }
    let mut changes = removed
        .iter()
        .map(|h| (*h, None))
        .collect::<BTreeMap<_, _>>();
    for e in added {
        changes.insert(e.h, Some(e.size));
    }
    Ok(update_blob_node(keys, source, prior.copied(), Vec::new(), &changes, out)?.0)
}

pub fn range_tree_update(
    keys: &BackupKeys,
    source: &dyn NodeSource,
    prior: Option<&Root>,
    range_count: u64,
    updates: &BTreeMap<u64, Ref>,
    out: &mut Vec<Made>,
) -> Result<Ref> {
    if range_count > (LEAF_RANGES * LEAF_RANGES) as u64 || updates.keys().any(|i| *i >= range_count)
    {
        return Err(invariant("range tree capacity exceeded"));
    }
    let old = prior
        .map(|r| range_branch_of(source, &r.range_root))
        .transpose()?
        .map_or(Vec::new(), |b| b.leaves);
    let count = usize::try_from(range_count).map_err(|_| invariant("range count overflow"))?;
    let mut leaves = Vec::with_capacity(count.div_ceil(LEAF_RANGES));
    for leaf_index in 0..count.div_ceil(LEAF_RANGES) {
        let first = (leaf_index * LEAF_RANGES) as u64;
        let len = (count - leaf_index * LEAF_RANGES).min(LEAF_RANGES);
        let touched = updates.range(first..first + len as u64).next().is_some();
        if !touched && let Some(r) = old.get(leaf_index) {
            let prior_count = prior.map_or(0, Root::range_count);
            if (prior_count - first).min(LEAF_RANGES as u64) == len as u64 {
                leaves.push(*r);
                continue;
            }
        }
        let previous = old
            .get(leaf_index)
            .map(|r| range_leaf_of(source, r))
            .transpose()?;
        let mut ranges = Vec::with_capacity(len);
        for offset in 0..len {
            let index = first + offset as u64;
            let r = updates
                .get(&index)
                .copied()
                .or_else(|| {
                    previous
                        .as_ref()
                        .and_then(|n| n.ranges.get(offset).copied())
                })
                .ok_or_else(|| invariant("new range has no reference"))?;
            ranges.push(r);
        }
        leaves.push(make(keys, Node::Leaf(RangeLeaf { first, ranges }), out)?);
    }
    make(keys, Node::Branch(RangeBranch { leaves }), out)
}
pub fn ranges_of(source: &dyn NodeSource, root: &Root) -> Result<Vec<Ref>> {
    let branch = range_branch_of(source, &root.range_root)?;
    if branch.leaves.len() as u64 != root.range_count().div_ceil(LEAF_RANGES as u64) {
        return Err(invariant("range branch does not cover the database"));
    }
    let mut ranges = Vec::new();
    for (i, r) in branch.leaves.iter().enumerate() {
        let leaf = range_leaf_of(source, r)?;
        let first = (i * LEAF_RANGES) as u64;
        let want = (root.range_count() - first).min(LEAF_RANGES as u64);
        if leaf.first != first || leaf.ranges.len() as u64 != want {
            return Err(invariant("range leaf does not cover the database"));
        }
        ranges.extend(leaf.ranges);
    }
    Ok(ranges)
}
pub fn records_of(source: &dyn NodeSource, root_ref: &Ref) -> Result<BTreeMap<Name, Ref>> {
    let root = root_of(source, root_ref)?;
    let mut out = BTreeMap::from([
        (root_ref.name, *root_ref),
        (root.range_root.name, root.range_root),
    ]);
    for leaf in range_branch_of(source, &root.range_root)?.leaves {
        out.insert(leaf.name, leaf);
        for range in range_leaf_of(source, &leaf)?.ranges {
            out.insert(range.name, range);
        }
    }
    let mut stack = vec![root.blob_set_root];
    while let Some(r) = stack.pop() {
        if out.insert(r.name, r).is_some() {
            continue;
        }
        if let BlobSetBody::Children(children) = blob_node_of(source, &r)?.body {
            stack.extend(children.into_iter().map(|(_, r)| r));
        }
    }
    Ok(out)
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum WalkMode {
    Records,
    Nodes,
}
pub fn visit_records(
    source: &dyn NodeSource,
    root_ref: &Ref,
    mode: WalkMode,
    visit: &mut dyn FnMut(&Ref) -> Result<bool>,
) -> Result<()> {
    if !visit(root_ref)? {
        return Ok(());
    }
    let root = root_of(source, root_ref)?;
    if visit(&root.range_root)? {
        let branch = range_branch_of(source, &root.range_root)?;
        if branch.leaves.len() as u64 != root.range_count().div_ceil(LEAF_RANGES as u64) {
            return Err(invariant("range branch does not cover the database"));
        }
        for (index, reference) in branch.leaves.iter().enumerate() {
            if visit(reference)? && mode == WalkMode::Records {
                let leaf = range_leaf_of(source, reference)?;
                let first = (index * LEAF_RANGES) as u64;
                if leaf.first != first
                    || leaf.ranges.len() as u64
                        != (root.range_count() - first).min(LEAF_RANGES as u64)
                {
                    return Err(invariant("range leaf does not cover the database"));
                }
                for range in leaf.ranges {
                    visit(&range)?;
                }
            }
        }
    }
    fn blobs(
        source: &dyn NodeSource,
        reference: &Ref,
        prefix: &mut Vec<u8>,
        visit: &mut dyn FnMut(&Ref) -> Result<bool>,
    ) -> Result<Option<BlobSetStats>> {
        if prefix.len() >= 32 {
            return Err(invariant("blob tree exceeds its canonical depth"));
        }
        if !visit(reference)? {
            return Ok(None);
        }
        let node = blob_node_of(source, reference)?;
        if node.prefix != *prefix {
            return Err(invariant("blob child has another prefix"));
        }
        if let BlobSetBody::Children(children) = node.body {
            let mut total = Some(BlobSetStats::default());
            for (byte, child) in children {
                prefix.push(byte);
                let stats = blobs(source, &child, prefix, visit)?;
                prefix.pop();
                total = match (total, stats) {
                    (Some(a), Some(b)) => Some(a.add(b)?),
                    _ => None,
                };
            }
            if total.is_some_and(|total| total != node.stats) {
                return Err(invariant("blob branch stats do not match children"));
            }
        }
        Ok(Some(node.stats))
    }
    blobs(source, &root.blob_set_root, &mut Vec::new(), visit)?;
    Ok(())
}
pub fn collect_nodes_into(
    source: &dyn NodeSource,
    root_ref: &Ref,
    visited: &mut BTreeSet<Name>,
) -> Result<()> {
    let root = root_of(source, root_ref)?;
    if !visited.insert(root_ref.name) {
        return Ok(());
    }
    visited.insert(root.range_root.name);
    for r in range_branch_of(source, &root.range_root)?.leaves {
        visited.insert(r.name);
    }
    let mut stack = vec![root.blob_set_root];
    while let Some(r) = stack.pop() {
        if !visited.insert(r.name) {
            continue;
        }
        if let BlobSetBody::Children(children) = blob_node_of(source, &r)?.body {
            stack.extend(children.into_iter().map(|(_, r)| r));
        }
    }
    Ok(())
}
pub fn nodes_of(source: &dyn NodeSource, root_ref: &Ref) -> Result<BTreeSet<Name>> {
    let mut out = BTreeSet::new();
    collect_nodes_into(source, root_ref, &mut out)?;
    Ok(out)
}
pub fn collect_everything_into(
    source: &dyn NodeSource,
    root_ref: &Ref,
    visited: &mut BTreeSet<Name>,
) -> Result<()> {
    if !visited.insert(root_ref.name) {
        return Ok(());
    }
    let root = root_of(source, root_ref)?;
    if visited.insert(root.range_root.name) {
        for reference in range_branch_of(source, &root.range_root)?.leaves {
            if visited.insert(reference.name) {
                visited.extend(
                    range_leaf_of(source, &reference)?
                        .ranges
                        .into_iter()
                        .map(|r| r.name),
                );
            }
        }
    }
    let mut stack = vec![root.blob_set_root];
    while let Some(reference) = stack.pop() {
        if !visited.insert(reference.name) {
            continue;
        }
        if let BlobSetBody::Children(children) = blob_node_of(source, &reference)?.body {
            stack.extend(children.into_iter().map(|(_, r)| r));
        }
    }
    Ok(())
}
pub fn everything_of(source: &dyn NodeSource, root_ref: &Ref) -> Result<BTreeSet<Name>> {
    let mut out = BTreeSet::new();
    collect_everything_into(source, root_ref, &mut out)?;
    Ok(out)
}
pub fn diff_entries(
    source: &dyn NodeSource,
    old: Option<&Ref>,
    new: &Ref,
) -> Result<Vec<BlobSetItem>> {
    if old.is_some_and(|r| r.name == new.name) {
        return Ok(Vec::new());
    }
    let prior = old
        .map(|r| entries_of(source, r))
        .transpose()?
        .unwrap_or_default()
        .into_iter()
        .map(|e| (e.h, e.size))
        .collect::<BTreeMap<_, _>>();
    Ok(entries_of(source, new)?
        .into_iter()
        .filter(|e| prior.get(&e.h) != Some(&e.size))
        .collect())
}

#[derive(Debug, Clone)]
pub struct Header {
    pub writes: u64,
    pub user_version: u64,
    pub page_size: u64,
    pub page_count: u64,
    pub schema_digest: [u8; 32],
    pub taken_at_ms: u64,
    pub db_accumulator: [u8; 32],
    pub parent_root: Option<Name>,
    pub ancestors: Vec<Name>,
}
#[derive(Debug, Clone)]
pub struct Assembled {
    pub root: Ref,
    pub nodes: Vec<Made>,
}
impl Assembled {
    #[must_use]
    pub fn source(&self) -> BTreeMap<Name, Vec<u8>> {
        self.nodes
            .iter()
            .map(|n| (n.sealed.name, n.plaintext.clone()))
            .collect()
    }
}
pub fn assemble(
    keys: &BackupKeys,
    header: Header,
    ranges: &[Ref],
    entries: &[BlobSetItem],
) -> Result<Assembled> {
    let mut nodes = Vec::new();
    let updates = ranges
        .iter()
        .enumerate()
        .map(|(i, r)| (i as u64, *r))
        .collect();
    let range_root = range_tree_update(
        keys,
        &BTreeMap::new(),
        None,
        ranges.len() as u64,
        &updates,
        &mut nodes,
    )?;
    let blob_set_root = build_blobs(keys, entries, &mut nodes)?;
    let root = make_root(keys, header, range_root, blob_set_root, &mut nodes)?;
    Ok(Assembled { root, nodes })
}
pub fn make_root(
    keys: &BackupKeys,
    header: Header,
    range_root: Ref,
    blob_set_root: Ref,
    out: &mut Vec<Made>,
) -> Result<Ref> {
    let root = Root {
        writes: header.writes,
        user_version: header.user_version,
        page_size: header.page_size,
        page_count: header.page_count,
        schema_digest: header.schema_digest,
        taken_at_ms: header.taken_at_ms,
        db_accumulator: header.db_accumulator,
        range_root,
        blob_set_root,
        parent_root: header.parent_root,
        ancestors: header.ancestors,
    };
    validate_root(&root)?;
    make(keys, Node::Root(Box::new(root)), out)
}

#[must_use]
pub fn range_tag(index: u64, bytes: &[u8]) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    h.update(b"centraid-db-range-v1");
    h.update(&index.to_be_bytes());
    h.update(bytes);
    *h.finalize().as_bytes()
}
pub fn accumulator_add(accumulator: &mut [u8; 32], tag: &[u8; 32]) {
    accumulator_op(accumulator, tag, u64::wrapping_add);
}
pub fn accumulator_sub(accumulator: &mut [u8; 32], tag: &[u8; 32]) {
    accumulator_op(accumulator, tag, u64::wrapping_sub);
}
fn accumulator_op(accumulator: &mut [u8; 32], tag: &[u8; 32], op: fn(u64, u64) -> u64) {
    for (a, b) in accumulator.chunks_exact_mut(8).zip(tag.chunks_exact(8)) {
        let x = u64::from_le_bytes(a.try_into().expect("eight-byte lane"));
        let y = u64::from_le_bytes(b.try_into().expect("eight-byte lane"));
        a.copy_from_slice(&op(x, y).to_le_bytes());
    }
}

pub trait BlobSetSource {
    fn stats(&self, prefix: &[u8], prior: Option<BlobSetStats>) -> Result<BlobSetStats>;
    fn changed(&self, prefix: &[u8]) -> Result<bool>;
    fn entries(&self, prefix: &[u8]) -> Result<Vec<BlobSetItem>>;
}

pub fn blob_set_streaming(
    keys: &BackupKeys,
    nodes: &dyn NodeSource,
    source: &dyn BlobSetSource,
    prior: Option<&Ref>,
    sink: &mut dyn FnMut(Made) -> Result<()>,
) -> Result<Ref> {
    fn visit(
        keys: &BackupKeys,
        nodes: &dyn NodeSource,
        source: &dyn BlobSetSource,
        prior: Option<Ref>,
        prefix: Vec<u8>,
        sink: &mut dyn FnMut(Made) -> Result<()>,
    ) -> Result<Ref> {
        if let Some(reference) = prior
            && !source.changed(&prefix)?
        {
            return Ok(reference);
        }
        let previous = prior.map(|r| blob_node_of(nodes, &r)).transpose()?;
        if previous.as_ref().is_some_and(|n| n.prefix != prefix) {
            return Err(invariant("blob source prefix mismatch"));
        }
        let stats = source.stats(&prefix, previous.as_ref().map(|n| n.stats))?;
        let body = if stats.blob_count <= LEAF_ENTRIES as u64 {
            let entries = source.entries(&prefix)?;
            if stats_for(&entries)? != stats
                || entries.windows(2).any(|p| p[0].h >= p[1].h)
                || entries.iter().any(|e| !e.h.as_bytes().starts_with(&prefix))
            {
                return Err(invariant("blob source returned inconsistent entries"));
            }
            BlobSetBody::Entries(entries)
        } else {
            if prefix.len() >= 32 {
                return Err(invariant("blob source contains duplicate hashes"));
            }
            let old = match previous.map(|n| n.body) {
                Some(BlobSetBody::Children(children)) => {
                    children.into_iter().collect::<BTreeMap<_, _>>()
                }
                _ => BTreeMap::new(),
            };
            let mut children = Vec::new();
            for byte in 0..=255_u8 {
                let mut child = prefix.clone();
                child.push(byte);
                let reference = old.get(&byte).copied();
                if let Some(r) = reference
                    && !source.changed(&child)?
                {
                    children.push((byte, r));
                    continue;
                }
                let old_stats = reference.map(|r| stats_of(nodes, &r)).transpose()?;
                if source.stats(&child, old_stats)?.blob_count == 0 {
                    continue;
                }
                children.push((byte, visit(keys, nodes, source, reference, child, sink)?));
            }
            BlobSetBody::Children(children)
        };
        let plaintext = Node::BlobSet(BlobSetNode {
            prefix,
            stats,
            body,
        })
        .encode();
        let sealed = seal_node_plaintext(keys, &plaintext)?;
        let reference = sealed.records_reference()?;
        sink(Made { sealed, plaintext })?;
        Ok(reference)
    }
    visit(keys, nodes, source, prior.copied(), Vec::new(), sink)
}

pub fn records_diff(
    source: &dyn NodeSource,
    new: &Ref,
    prior: Option<&Ref>,
) -> Result<BTreeMap<Name, Ref>> {
    let root = root_of(source, new)?;
    let previous = prior.map(|r| root_of(source, r)).transpose()?;
    let mut refs = BTreeMap::new();
    if prior.is_some_and(|r| r.name == new.name) {
        return Ok(refs);
    }
    refs.insert(new.name, *new);
    if previous
        .as_ref()
        .is_none_or(|old| old.range_root.name != root.range_root.name)
    {
        refs.insert(root.range_root.name, root.range_root);
        let old = previous
            .as_ref()
            .map(|r| range_branch_of(source, &r.range_root))
            .transpose()?
            .map_or(Vec::new(), |b| b.leaves);
        for (i, r) in range_branch_of(source, &root.range_root)?
            .leaves
            .into_iter()
            .enumerate()
        {
            if old.get(i).is_some_and(|p| p.name == r.name) {
                continue;
            }
            refs.insert(r.name, r);
            let prior_ranges = old
                .get(i)
                .map(|p| range_leaf_of(source, p))
                .transpose()?
                .map_or(Vec::new(), |n| n.ranges);
            for (offset, range) in range_leaf_of(source, &r)?.ranges.into_iter().enumerate() {
                if prior_ranges
                    .get(offset)
                    .is_none_or(|p| p.name != range.name)
                {
                    refs.insert(range.name, range);
                }
            }
        }
    }
    fn blobs(
        source: &dyn NodeSource,
        new: Ref,
        old: Option<Ref>,
        refs: &mut BTreeMap<Name, Ref>,
    ) -> Result<()> {
        if old.is_some_and(|r| r.name == new.name) {
            return Ok(());
        }
        refs.insert(new.name, new);
        let prior = old.map(|r| blob_node_of(source, &r)).transpose()?;
        let old_children = match prior.map(|n| n.body) {
            Some(BlobSetBody::Children(c)) => c.into_iter().collect::<BTreeMap<_, _>>(),
            _ => BTreeMap::new(),
        };
        if let BlobSetBody::Children(children) = blob_node_of(source, &new)?.body {
            for (byte, child) in children {
                blobs(source, child, old_children.get(&byte).copied(), refs)?;
            }
        }
        Ok(())
    }
    blobs(
        source,
        root.blob_set_root,
        previous.map(|r| r.blob_set_root),
        &mut refs,
    )?;
    Ok(refs)
}

pub fn expand_records_diff(
    source: &dyn NodeSource,
    new: &Ref,
    old: Option<&Ref>,
    emit: &mut dyn FnMut(&Ref) -> Result<()>,
    enqueue: &mut dyn FnMut(&Ref, Option<&Ref>) -> Result<()>,
) -> Result<()> {
    if old.is_some_and(|old| old.name == new.name) {
        return Ok(());
    }
    let node = node_of(source, new)?;
    let prior = old.map(|old| node_of(source, old)).transpose()?;
    emit(new)?;
    match node {
        Node::Root(root) => {
            let prior = match prior {
                Some(Node::Root(root)) => Some(root),
                None => None,
                _ => return Err(invariant("the prior root has another node kind")),
            };
            let old = prior.as_ref().map(|root| &root.range_root);
            if old.is_none_or(|old| old.name != root.range_root.name) {
                enqueue(&root.range_root, old)?;
            }
            let old = prior.as_ref().map(|root| &root.blob_set_root);
            if old.is_none_or(|old| old.name != root.blob_set_root.name) {
                enqueue(&root.blob_set_root, old)?;
            }
        }
        Node::Branch(branch) => {
            let prior = match prior {
                Some(Node::Branch(branch)) => branch.leaves,
                None => Vec::new(),
                _ => return Err(invariant("the prior range branch has another node kind")),
            };
            for (index, reference) in branch.leaves.iter().enumerate() {
                let old = prior.get(index);
                if old.is_none_or(|old| old.name != reference.name) {
                    enqueue(reference, old)?;
                }
            }
        }
        Node::Leaf(leaf) => {
            let prior = match prior {
                Some(Node::Leaf(prior)) if prior.first == leaf.first => prior.ranges,
                None => Vec::new(),
                _ => return Err(invariant("the prior range leaf covers another range")),
            };
            for (index, reference) in leaf.ranges.iter().enumerate() {
                if prior
                    .get(index)
                    .is_none_or(|prior| prior.name != reference.name)
                {
                    emit(reference)?;
                }
            }
        }
        Node::BlobSet(node) => {
            let prior = match prior {
                Some(Node::BlobSet(prior)) if prior.prefix == node.prefix => match prior.body {
                    BlobSetBody::Children(children) => children,
                    BlobSetBody::Entries(_) => Vec::new(),
                },
                None => Vec::new(),
                _ => return Err(invariant("the prior blob node covers another prefix")),
            };
            if let BlobSetBody::Children(children) = node.body {
                for (byte, reference) in children {
                    let old = prior
                        .binary_search_by_key(&byte, |(byte, _)| *byte)
                        .ok()
                        .map(|index| &prior[index].1);
                    if old.is_none_or(|old| old.name != reference.name) {
                        enqueue(&reference, old)?;
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_decode_dispatches_supported_version_and_refuses_others() {
        assert!(is_supported_tree_version(TREE_VERSION));
        assert!(!is_supported_tree_version(TREE_VERSION - 1));
        assert!(!is_supported_tree_version(TREE_VERSION + 1));

        let branch = Node::Branch(RangeBranch { leaves: Vec::new() });
        let encoded = branch.encode();
        assert_eq!(Node::decode(&encoded).expect("decodes current"), branch);

        for bad_version in [TREE_VERSION - 1, TREE_VERSION + 1] {
            let mut bad = encoded.clone();
            bad[1] = bad_version;
            assert!(Node::decode(&bad).is_err());
        }
    }
}
