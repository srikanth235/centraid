use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use centraid_media::sealed::{self, BackupKeys, Name, PlaintextHash, RecordsRef};
use centraid_vault::backup::Result;
use centraid_vault::backup::tree::{
    self, BlobSetBody, BlobSetItem, BlobSetNode, BlobSetStats, Header, Node, NodeSource, RangeLeaf,
};
use proptest::prelude::*;

fn keys() -> BackupKeys {
    BackupKeys::from_root(&[3; 32], &[4; 32])
}
fn range_ref(seed: u64) -> RecordsRef {
    sealed::seal_records(&keys(), &seed.to_be_bytes().repeat(8192))
        .expect("seals")
        .records_reference()
        .expect("records")
}
fn entry(seed: u64) -> BlobSetItem {
    BlobSetItem {
        h: PlaintextHash::of(&seed.to_be_bytes()),
        size: seed * 17,
    }
}
fn sorted(mut entries: Vec<BlobSetItem>) -> Vec<BlobSetItem> {
    entries.sort_by_key(|e| e.h);
    entries
}
fn header(ranges: usize) -> Header {
    Header {
        writes: 7,
        user_version: 1,
        page_size: 4096,
        page_count: ranges as u64 * 16,
        schema_digest: [11; 32],
        taken_at_ms: 1000,
        db_accumulator: [0; 32],
        parent_root: None,
        ancestors: Vec::new(),
    }
}
fn build(ranges: &[RecordsRef], entries: &[BlobSetItem]) -> tree::Assembled {
    tree::assemble(&keys(), header(ranges.len()), ranges, entries).expect("assembles")
}
fn cache(nodes: &[tree::Made]) -> BTreeMap<Name, Vec<u8>> {
    nodes
        .iter()
        .map(|n| (n.sealed.name, n.plaintext.clone()))
        .collect()
}
struct CountingSource<'a> {
    inner: &'a BTreeMap<Name, Vec<u8>>,
    reads: Cell<usize>,
    leaves: Cell<usize>,
}
impl NodeSource for CountingSource<'_> {
    fn plaintext(&self, name: &Name) -> Result<Option<Vec<u8>>> {
        self.reads.set(self.reads.get() + 1);
        let result = self.inner.get(name).cloned();
        if result
            .as_ref()
            .is_some_and(|p| matches!(Node::decode(p), Ok(Node::Leaf(_))))
        {
            self.leaves.set(self.leaves.get() + 1);
        }
        Ok(result)
    }
}

#[test]
fn every_node_decodes_to_what_was_encoded_and_encoding_is_canonical() {
    let entries = sorted((0..600).map(entry).collect());
    let ranges = (0..2050).map(range_ref).collect::<Vec<_>>();
    let built = build(&ranges, &entries);
    let source = built.source();
    for made in &built.nodes {
        let decoded = Node::decode(&made.plaintext).expect("decodes");
        assert_eq!(decoded.encode(), made.plaintext);
        assert_eq!(
            sealed::open_records(
                &keys(),
                &made.sealed.records_reference().expect("records"),
                &made.sealed.object
            )
            .expect("opens"),
            made.plaintext
        );
    }
    let root = tree::root_of(&source, &built.root).expect("root");
    assert_eq!(tree::ranges_of(&source, &root).expect("ranges"), ranges);
    assert_eq!(
        tree::entries_of(&source, &root.blob_set_root).expect("entries"),
        entries
    );
    assert_eq!(
        tree::range_branch_of(&source, &root.range_root)
            .expect("branch")
            .leaves
            .len(),
        3
    );
}

#[test]
fn a_leaf_over_the_limit_splits_by_the_next_byte_of_the_hash() {
    let entries = sorted((0..257).map(entry).collect());
    let mut nodes = Vec::new();
    let root = tree::build_blobs(&keys(), &entries, &mut nodes).expect("builds");
    let source = cache(&nodes);
    let Node::BlobSet(node) = Node::decode(source.get(&root.name).expect("root")).expect("decodes")
    else {
        panic!("blob set")
    };
    assert!(matches!(node.body, BlobSetBody::Children(_)));
    assert_eq!(node.stats.blob_count, 257);
    assert_eq!(tree::entries_of(&source, &root).expect("walks"), entries);
}

#[test]
fn one_changed_range_decodes_one_leaf_and_reuses_other_leaves() {
    let ranges = (0..2050).map(range_ref).collect::<Vec<_>>();
    let built = build(&ranges, &[]);
    let source = built.source();
    let root = tree::root_of(&source, &built.root).expect("root");
    let counted = CountingSource {
        inner: &source,
        reads: Cell::new(0),
        leaves: Cell::new(0),
    };
    let replacement = range_ref(3000);
    let mut made = Vec::new();
    let branch = tree::range_tree_update(
        &keys(),
        &counted,
        Some(&root),
        ranges.len() as u64,
        &BTreeMap::from([(1030, replacement)]),
        &mut made,
    )
    .expect("updates");
    assert_eq!(counted.leaves.get(), 1);
    assert_eq!(made.len(), 2);
    let mut combined = source;
    combined.extend(cache(&made));
    let old = tree::range_branch_of(&combined, &root.range_root).expect("old");
    let new = tree::range_branch_of(&combined, &branch).expect("new");
    assert_eq!(old.leaves[0], new.leaves[0]);
    assert_ne!(old.leaves[1], new.leaves[1]);
    assert_eq!(old.leaves[2], new.leaves[2]);
}

#[test]
fn a_new_photo_changes_only_its_blob_set_path() {
    let entries = sorted((0..10_000).map(entry).collect());
    let mut nodes = Vec::new();
    let first = tree::build_blobs(&keys(), &entries, &mut nodes).expect("builds");
    let source = cache(&nodes);
    let counted = CountingSource {
        inner: &source,
        reads: Cell::new(0),
        leaves: Cell::new(0),
    };
    let mut changed = Vec::new();
    let added = entry(10_001);
    let second =
        tree::blob_set_update(&keys(), &counted, Some(&first), &[added], &[], &mut changed)
            .expect("adds");
    assert!(counted.reads.get() <= 6);
    assert!(changed.len() <= 3);
    let mut all = source;
    all.extend(cache(&changed));
    assert_eq!(
        tree::lookup_entry(&all, &second, &added.h).expect("looks up"),
        Some(added)
    );
}

#[test]
fn a_node_the_encoder_would_not_write_is_refused() {
    let n = Node::Leaf(RangeLeaf {
        first: 0,
        ranges: vec![range_ref(1)],
    });
    let mut bytes = n.encode();
    bytes.push(0);
    assert!(Node::decode(&bytes).is_err());
    let mut bytes = n.encode();
    bytes[9] = 6;
    assert!(Node::decode(&bytes).is_err());
    let wrong = Node::Leaf(RangeLeaf {
        first: 1,
        ranges: vec![range_ref(1)],
    });
    assert!(Node::decode(&wrong.encode()).is_err());
    assert!(
        Node::decode(
            &Node::Leaf(RangeLeaf {
                first: 0,
                ranges: Vec::new()
            })
            .encode()
        )
        .is_err()
    );
}

#[test]
fn a_missing_node_is_a_typed_refusal_not_a_guess() {
    let r = range_ref(1);
    assert!(
        matches!(tree::root_of(&BTreeMap::new(),&r),Err(centraid_vault::backup::PlaneError::NodeMissing(n))if n==r.name)
    );
}

#[test]
fn blob_entries_are_exactly_forty_bytes_regardless_of_file_size() {
    let items = sorted(vec![
        BlobSetItem {
            h: entry(1).h,
            size: 512 * 1024 * 1024 * 1024,
        },
        entry(2),
    ]);
    let node = Node::BlobSet(BlobSetNode {
        prefix: Vec::new(),
        stats: BlobSetStats {
            blob_count: 2,
            total_bytes: items.iter().map(|e| e.size).sum::<u64>(),
        },
        body: BlobSetBody::Entries(items.clone()),
    });
    let zero = Node::BlobSet(BlobSetNode {
        prefix: Vec::new(),
        stats: BlobSetStats::default(),
        body: BlobSetBody::Entries(Vec::new()),
    });
    assert_eq!(node.encode().len() - zero.encode().len(), 80);
    assert_eq!(Node::decode(&node.encode()).expect("decodes"), node);
}

#[test]
fn crafted_huge_counts_and_page_size_overflow_are_refused() {
    let built = build(&[range_ref(1)], &[]);
    let mut root = tree::root_of(&built.source(), &built.root).expect("root");
    root.page_count = u64::MAX;
    assert!(Node::decode(&Node::Root(Box::new(root)).encode()).is_err());
    let mut bytes = Node::Leaf(RangeLeaf {
        first: 0,
        ranges: vec![range_ref(1)],
    })
    .encode();
    bytes[22..26].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(Node::decode(&bytes).is_err());
}

#[test]
fn blob_stats_roll_up_and_tampering_is_refused() {
    let entries = sorted((0..700).map(entry).collect());
    let mut nodes = Vec::new();
    let root = tree::build_blobs(&keys(), &entries, &mut nodes).expect("builds");
    let mut source = cache(&nodes);
    let stats = tree::stats_of(&source, &root).expect("stats");
    assert_eq!(stats.blob_count, entries.len() as u64);
    assert_eq!(
        stats.total_bytes,
        entries.iter().map(|e| e.size).sum::<u64>()
    );
    let Node::BlobSet(mut branch) =
        Node::decode(source.get(&root.name).expect("node")).expect("decode")
    else {
        panic!("blob set")
    };
    branch.stats.total_bytes += 1;
    source.insert(root.name, Node::BlobSet(branch).encode());
    assert!(tree::entries_of(&source, &root).is_err());
    let leaf = Node::BlobSet(BlobSetNode {
        prefix: Vec::new(),
        stats: BlobSetStats {
            blob_count: 1,
            total_bytes: 0,
        },
        body: BlobSetBody::Entries(vec![entry(2)]),
    });
    assert!(Node::decode(&leaf.encode()).is_err());
}

#[test]
fn lookup_entry_reads_at_most_hash_depth_plus_one_nodes() {
    let entries = sorted((0..5000).map(entry).collect());
    let mut nodes = Vec::new();
    let root = tree::build_blobs(&keys(), &entries, &mut nodes).expect("builds");
    let source = cache(&nodes);
    let counted = CountingSource {
        inner: &source,
        reads: Cell::new(0),
        leaves: Cell::new(0),
    };
    assert_eq!(
        tree::lookup_entry(&counted, &root, &entries[99].h).expect("lookup"),
        Some(entries[99])
    );
    assert!(counted.reads.get() <= 3);
}

#[test]
fn records_diff_skips_all_unchanged_subtrees() {
    let ranges = (0..2050).map(range_ref).collect::<Vec<_>>();
    let old = build(&ranges, &sorted((0..5000).map(entry).collect()));
    let mut source = old.source();
    let mut new_ranges = ranges;
    new_ranges[1030] = range_ref(4000);
    let mut root = tree::root_of(&source, &old.root).expect("old");
    let mut nodes = Vec::new();
    root.range_root = tree::range_tree_update(
        &keys(),
        &source,
        Some(&root),
        2050,
        &BTreeMap::from([(1030, new_ranges[1030])]),
        &mut nodes,
    )
    .expect("range update");
    root.parent_root = Some(old.root.name);
    root.writes += 1;
    let plaintext = Node::Root(Box::new(root)).encode();
    let sealed = sealed::seal_records(&keys(), &plaintext).expect("seals");
    let new = sealed.records_reference().expect("ref");
    source.extend(cache(&nodes));
    source.insert(new.name, plaintext);
    let counted = CountingSource {
        inner: &source,
        reads: Cell::new(0),
        leaves: Cell::new(0),
    };
    let diff = tree::records_diff(&counted, &new, Some(&old.root)).expect("diff");
    assert_eq!(diff.len(), 4);
    assert_eq!(counted.leaves.get(), 2);
    assert!(counted.reads.get() <= 7);
    assert!(diff.contains_key(&new_ranges[1030].name));
}

#[test]
fn collect_everything_visits_shared_subtrees_once() {
    let built = build(&[range_ref(1)], &sorted((0..600).map(entry).collect()));
    let source = built.source();
    let mut all = BTreeSet::new();
    tree::collect_everything_into(&source, &built.root, &mut all).expect("collects");
    let first = all.clone();
    tree::collect_everything_into(&source, &built.root, &mut all).expect("collects again");
    assert_eq!(all, first);
    assert_eq!(
        all,
        tree::records_of(&source, &built.root)
            .expect("records")
            .into_keys()
            .collect()
    );
}

#[test]
fn canonical_delete_merges_regardless_of_history() {
    let entries = sorted((0..257).map(entry).collect());
    let mut nodes = Vec::new();
    let prior = tree::build_blobs(&keys(), &entries, &mut nodes).expect("builds");
    let source = cache(&nodes);
    let mut changed = Vec::new();
    let next = tree::blob_set_update(
        &keys(),
        &source,
        Some(&prior),
        &[],
        &[entries[0].h],
        &mut changed,
    )
    .expect("removes");
    let mut rebuilt = Vec::new();
    let expected = tree::build_blobs(&keys(), &entries[1..], &mut rebuilt).expect("rebuilds");
    assert_eq!(next, expected);
    let last = changed.last().expect("leaf");
    assert!(matches!(
        Node::decode(&last.plaintext).expect("decodes"),
        Node::BlobSet(BlobSetNode {
            body: BlobSetBody::Entries(_),
            ..
        })
    ));
}

#[test]
fn ancestry_proves_linear_pruned_and_divergent_equal_write_branches() {
    let a = build(&[range_ref(1)], &[]);
    let mut root = tree::root_of(&a.source(), &a.root).expect("root");
    root.parent_root = Some(a.root.name);
    root.writes += 1;
    let b = root.clone();
    let b_name = Node::Root(Box::new(b.clone()))
        .seal(&keys())
        .expect("seals")
        .name;
    let a_root = tree::root_of(&a.source(), &a.root).expect("root");
    assert_eq!(
        tree::compare_lineage(&b_name, &b, &a.root.name, &a_root),
        tree::LineageOrder::FirstNewer
    );
    root.taken_at_ms += 1;
    let other_name = Node::Root(Box::new(root.clone()))
        .seal(&keys())
        .expect("seals")
        .name;
    assert_eq!(
        tree::compare_lineage(&b_name, &b, &other_name, &root),
        tree::LineageOrder::Divergent
    );
    root.ancestors.push(a.root.name);
    assert!(Node::decode(&Node::Root(Box::new(root)).encode()).is_err());
}

#[test]
fn rolling_accumulator_add_subtract_and_range_order_are_verified() {
    let a = tree::range_tag(0, b"first");
    let b = tree::range_tag(1, b"second");
    let c = tree::range_tag(0, b"changed");
    let mut sum = [0; 32];
    tree::accumulator_add(&mut sum, &a);
    tree::accumulator_add(&mut sum, &b);
    let before = sum;
    tree::accumulator_sub(&mut sum, &a);
    tree::accumulator_add(&mut sum, &c);
    let mut rebuilt = [0; 32];
    tree::accumulator_add(&mut rebuilt, &c);
    tree::accumulator_add(&mut rebuilt, &b);
    assert_eq!(sum, rebuilt);
    assert_ne!(sum, before);
    assert_ne!(tree::range_tag(0, b"same"), tree::range_tag(1, b"same"));
    tree::accumulator_sub(&mut sum, &c);
    tree::accumulator_sub(&mut sum, &b);
    assert_eq!(sum, [0; 32]);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(16))]
        #[test]
    fn incremental_blob_set_matches_full_rebuild_after_every_insert_delete(ops in prop::collection::vec((0_u16..600,prop::option::of(any::<u16>())),10..100)){
        let mut values=(0..300).map(|i|(entry(i).h,entry(i).size)).collect::<BTreeMap<_,_>>();let initial=values.iter().map(|(h,size)|BlobSetItem{h:*h,size:*size}).collect::<Vec<_>>();let mut nodes=Vec::new();let mut prior=tree::build_blobs(&keys(),&initial,&mut nodes).expect("initial");let mut source=cache(&nodes);
        for (seed,size) in ops{let h=entry(u64::from(seed)).h;let (added,removed)=match size{Some(size)=>{values.insert(h,u64::from(size));(vec![BlobSetItem{h,size:u64::from(size)}],Vec::new())},None=>{values.remove(&h);(Vec::new(),vec![h])}};let mut changed=Vec::new();let next=tree::blob_set_update(&keys(),&source,Some(&prior),&added,&removed,&mut changed).expect("incremental");let expected=values.iter().map(|(h,size)|BlobSetItem{h:*h,size:*size}).collect::<Vec<_>>();let mut fresh=Vec::new();let rebuilt=tree::build_blobs(&keys(),&expected,&mut fresh).expect("full");prop_assert_eq!(next,rebuilt);source.extend(cache(&changed));prop_assert_eq!(tree::entries_of(&source,&next).expect("walks"),expected);prior=next;}
    }
}

#[test]
fn keyed_cache_source_rejects_modified_plaintext_even_when_it_decodes() {
    let built = build(&[range_ref(1)], &[]);
    let mut source = built.source();
    let mut root = tree::root_of(&source, &built.root).expect("root");
    root.writes += 1;
    source.insert(built.root.name, Node::Root(Box::new(root)).encode());
    let keys = keys();
    let checked = tree::VerifiedSource {
        keys: &keys,
        source: &source,
    };
    assert!(tree::root_of(&checked, &built.root).is_err());
}
