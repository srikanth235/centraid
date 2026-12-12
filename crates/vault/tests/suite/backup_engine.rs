use crate::backup_support;

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use backup_support::{Rig, T0};
use centraid_media::sealed::{self, Class, Name, PlaintextHash, RecordsRef};
use centraid_vault::backup::engine::{self, Env, GatewayPass, Link, Policy, Step, WaitReason};
use centraid_vault::backup::retention::{self, Collected};
use centraid_vault::backup::store::{
    Deleted, FrameAnswer, Head, HeldEntry, MemoryStore, NameCheck, ObjectEntry, Outgoing,
    SnapshotEntry, Store, StoreError,
};
use centraid_vault::backup::tree;

fn photos(rig: &Rig, count: u8) {
    for n in 0..count {
        let bytes = format!("original photo number {n} ")
            .repeat(200)
            .into_bytes();
        let original = PlaintextHash::from_hex(
            &rig.vault()
                .blobs()
                .expect("blobs")
                .put(&bytes)
                .expect("stores"),
        )
        .expect("hash");
        let id = rig.vault().ids().next();
        let at = format!("2026-01-{:02}T03:04:05.000Z", n + 1);
        let at_ms = centraid_vault::clock::parse_iso_ms(&at).expect("date");
        rig.vault().commit(|tx| {
            tx.insert_entity(&id,centraid_vault::model::Kind::Photo,"Photo",&at)?;
            tx.connection().execute("INSERT INTO blob(hash,size) VALUES(?1,?2)",centraid_vault::rusqlite::params![original.as_bytes().as_slice(),bytes.len() as i64])?;
            let id=centraid_vault::id::parse_id_bytes(&id)?;
            tx.connection().execute("INSERT INTO photo(id,blob,media_type,form,taken_at,effective_at) VALUES(?1,?2,'image/jpeg','photo',?3,?3)",centraid_vault::rusqlite::params![id.as_slice(),original.as_bytes().as_slice(),at_ms])?;
            Ok(())
        }).expect("photo");
        rig.add_thumbnail(&original, format!("thumbnail {n}").as_bytes(), &at);
    }
}

/// Run one pass per store to completion; the passes' stats are returned.
fn run(rig: &Rig, stores: &[&MemoryStore], policy: Policy, now_ms: u64) -> Vec<engine::PassStats> {
    assert_eq!(stores.len(), 1, "v0 has one gateway");
    let env = Env::new(rig.vault(), &rig.keys, &rig.state, policy, now_ms);
    let mut pass = GatewayPass::new(&env, stores[0]).expect("pass");
    finish(&mut pass);
    vec![pass.stats]
}

fn finish(pass: &mut GatewayPass<'_, '_>) {
    for _ in 0..10_000 {
        match pass.step().expect("step") {
            Step::Worked | Step::Restarted => {}
            Step::Done => return,
            Step::Stopped(stop) => panic!("stopped: {stop:?}"),
        }
    }
    panic!("pass did not finish its bounded work");
}

fn media_names(rig: &Rig, class: Class) -> BTreeSet<Name> {
    centraid_vault::backup::files::content_files(rig.vault())
        .expect("files")
        .into_iter()
        .filter(|file| file.is_original() == (class == Class::Originals))
        .map(|file| {
            assert!(file.len <= sealed::CHUNK_BYTES as u64);
            sealed::chunk_name(&rig.keys, &file.h)
        })
        .collect()
}

enum RecordKind {
    Root,
    Branch,
    Leaf,
    BlobSet,
}

fn stored_records(
    rig: &Rig,
    store: &MemoryStore,
    reference: &RecordsRef,
    names: &mut BTreeSet<Name>,
    kind: RecordKind,
) {
    if !names.insert(reference.name) {
        return;
    }
    let object = store
        .get_owned(&reference.name)
        .expect("stored records frame");
    let plaintext =
        sealed::open_records(&rig.keys, reference, &object).expect("records frame verifies");
    let node = tree::Node::decode(&plaintext).expect("records node decodes");
    drop(object);
    drop(plaintext);
    match (kind, node) {
        (RecordKind::Root, tree::Node::Root(root)) => {
            stored_records(rig, store, &root.range_root, names, RecordKind::Branch);
            stored_records(rig, store, &root.blob_set_root, names, RecordKind::BlobSet);
        }
        (RecordKind::Branch, tree::Node::Branch(branch)) => {
            for leaf in branch.leaves {
                stored_records(rig, store, &leaf, names, RecordKind::Leaf);
            }
        }
        (RecordKind::Leaf, tree::Node::Leaf(leaf)) => {
            names.extend(leaf.ranges.into_iter().map(|range| range.name));
        }
        (RecordKind::BlobSet, tree::Node::BlobSet(node)) => match node.body {
            tree::BlobSetBody::Children(children) => {
                for (_, child) in children {
                    stored_records(rig, store, &child, names, RecordKind::BlobSet);
                }
            }
            tree::BlobSetBody::Entries(entries) => {
                for blob in entries {
                    if blob.size <= sealed::CHUNK_BYTES as u64 {
                        names.insert(sealed::chunk_name(&rig.keys, &blob.h));
                    } else {
                        let name = sealed::manifest_name(&rig.keys, &blob.h);
                        let bytes = store.get_owned(&name).expect("manifest");
                        let manifest =
                            sealed::open_blob_manifest_owned(&rig.keys, &blob.h, blob.size, bytes)
                                .expect("manifest opens");
                        names.insert(name);
                        names.extend(
                            manifest
                                .chunk_hashes
                                .iter()
                                .map(|hash| sealed::chunk_name(&rig.keys, hash)),
                        );
                    }
                }
            }
        },
        _ => panic!("stored records have another node kind"),
    }
}

fn everything(rig: &Rig, root: &RecordsRef, store: &MemoryStore) -> BTreeSet<Name> {
    let mut names = BTreeSet::new();
    stored_records(rig, store, root, &mut names, RecordKind::Root);
    names
}

fn collect(env: &Env<'_>, store: &dyn Store) -> Collected {
    for _ in 0..10_000 {
        match retention::collect(env, store).expect("collects") {
            Collected::Pending { processed } => assert!(processed <= 1_000, "bounded page"),
            result => return result,
        }
    }
    panic!("collection did not finish its bounded pages");
}

fn gateway(rig: &Rig, store: &MemoryStore) -> centraid_vault::backup::state::Gateway {
    rig.state
        .gateway(store.gateway_id())
        .expect("reads")
        .expect("paired")
}

fn front(rig: &Rig) -> (MemoryStore, RecordsRef) {
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0 * 2);
    rig.pair(&store);
    let taken = rig.snapshot(T0);
    (store, taken.root)
}

#[test]
fn a_first_backup_confirms_records_then_thumbnails_then_originals() {
    let rig = Rig::new("first");
    rig.grow(30, "first");
    photos(&rig, 3);
    let (store, root) = front(&rig);
    assert!(store.head().expect("head").is_none());
    let stats = run(&rig, &[&store], Policy::WIFI, T0);
    assert_eq!(store.head().expect("head").expect("set").name, root.name);
    let gateway = gateway(&rig, &store);
    assert_eq!(gateway.conf.map(|(name, _)| name), Some(root.name));
    assert_eq!(
        gateway.acked_writes,
        tree::root_of(&rig.state, &root).expect("root").writes
    );
    let standing = engine::standing(&rig.state, store.gateway_id()).expect("standing");
    assert!(standing.records.is_some() && standing.thumbnails && standing.originals);
    assert_eq!(stats[0].heads_set, 1);
    let held: BTreeSet<Name> = store.contents().into_iter().map(|(name, _)| name).collect();
    assert_eq!(everything(&rig, &root, &store), held);
    let debt = engine::debt(&rig.env(T0), store.gateway_id()).expect("debt");
    assert_eq!((debt.records, debt.thumbnails, debt.originals), (0, 0, 0));
}

#[test]
fn a_one_page_edit_stores_only_its_range_leaf_branch_and_root() {
    let rig = Rig::new("onepage");
    rig.grow(30, "onepage");
    photos(&rig, 2);
    let (store, _) = front(&rig);
    run(&rig, &[&store], Policy::WIFI, T0);
    let before = store.counts();
    rig.raw()
        .execute("UPDATE vault SET writes=writes+1", [])
        .expect("one page");
    let taken = rig.snapshot(T0 + 1_000);
    assert_eq!(taken.ranges_new, 1);
    let stats = run(&rig, &[&store], Policy::WIFI, T0 + 1_000);
    assert_eq!(
        store.counts().stored - before.stored,
        4,
        "range, leaf, branch, root"
    );
    assert_eq!(stats[0].heads_set, 1);
    assert_eq!(stats[0].stored, 0, "records streamed during the snapshot");
    assert_eq!(
        store.head().expect("head").expect("set").name,
        taken.root.name
    );
}

#[test]
fn a_recovery_pass_uses_exists() {
    let rig = Rig::new("recovery");
    rig.grow(30, "recovery");
    photos(&rig, 2);
    let (store, _) = front(&rig);
    let backup = store.checkpoint();
    run(&rig, &[&store], Policy::WIFI, T0);
    rig.raw()
        .execute("UPDATE vault SET writes = writes + 1", [])
        .expect("an edit");
    rig.snapshot(T0 + 1_000);
    run(&rig, &[&store], Policy::WIFI, T0 + 1_000);

    // The gateway's data directory comes back from before the first backup: its head is gone.
    store.roll_back(&backup);
    let taken = rig.snapshot_with(centraid_vault::backup::snapshot::Options {
        force_full: true,
        ..centraid_vault::backup::snapshot::Options::at(T0 + 2_000)
    });
    let before = store.counts();
    let stats = run(&rig, &[&store], Policy::WIFI, T0 + 2_000);
    assert!(
        stats[0].exists_calls > 0,
        "recovery learns what is held by asking"
    );
    assert!(store.counts().exists > before.exists);
    assert_eq!(
        store.head().expect("head").expect("set").name,
        taken.root.name
    );
    let everything = everything(&rig, &taken.root, &store);
    let held: BTreeSet<Name> = store.contents().into_iter().map(|(name, _)| name).collect();
    assert!(everything.is_subset(&held), "everything is back");
}

#[test]
fn a_pass_killed_after_any_step_resumes_and_ends_the_same() {
    // The crash happens after step `k`, for every k up to the pass's own length; a new pass then
    // runs to the end and finds everything whole, the head set once, nothing stored twice.
    let mut length = None;
    for kill_after in 0..40 {
        let rig = Rig::new(&format!("resume{kill_after}"));
        rig.grow(20, "resume");
        photos(&rig, 3);
        let (store, root) = front(&rig);
        let env = rig.env(T0);
        let mut pass = GatewayPass::new(&env, &store).expect("a pass");
        let mut done = false;
        for _ in 0..kill_after {
            match pass.step().expect("steps") {
                Step::Done => {
                    done = true;
                    break;
                }
                Step::Stopped(stop) => panic!("stopped: {stop:?}"),
                Step::Worked | Step::Restarted => {}
            }
        }
        drop(pass);
        let mut resumed = GatewayPass::new(&env, &store).expect("a pass");
        while matches!(
            resumed.step().expect("steps"),
            Step::Worked | Step::Restarted
        ) {}
        assert_eq!(
            store.head().expect("head").expect("set").name,
            root.name,
            "k = {kill_after}"
        );
        assert!(
            engine::standing(&rig.state, store.gateway_id())
                .expect("standing")
                .originals
        );
        let everything = everything(&rig, &root, &store);
        let held: BTreeSet<Name> = store.contents().into_iter().map(|(name, _)| name).collect();
        assert_eq!(everything, held, "exactly the tree, k = {kill_after}");
        assert_eq!(
            store.counts().heads,
            1,
            "the head was set once, k = {kill_after}"
        );
        if done {
            length = Some(kill_after);
            break;
        }
    }
    assert!(
        length.is_some_and(|steps| steps > 3),
        "the pass is several steps long"
    );
}

type Event = (String, &'static str, Option<Name>);

#[derive(Clone)]
struct Observed {
    inner: MemoryStore,
    events: Rc<RefCell<Vec<Event>>>,
}

impl Store for Observed {
    fn gateway_id(&self) -> &str {
        self.inner.gateway_id()
    }
    fn incarnation(&self) -> Result<[u8; 16], StoreError> {
        self.inner.incarnation()
    }
    fn exists(&self, names: &[Name]) -> Result<Vec<Name>, StoreError> {
        self.inner.exists(names)
    }
    fn bundle(&self, parts: &[Outgoing]) -> Result<Vec<(Name, FrameAnswer)>, StoreError> {
        for part in parts {
            self.events.borrow_mut().push((
                self.inner.gateway_id().to_owned(),
                "bundle",
                Some(part.name),
            ));
        }
        self.inner.bundle(parts)
    }
    fn get(&self, name: &Name, sink: &mut dyn std::io::Write) -> Result<u64, StoreError> {
        self.inner.get(name, sink)
    }
    fn check_name(&self, name: &Name) -> Result<NameCheck, StoreError> {
        self.inner.check_name(name)
    }
    fn head(&self) -> Result<Option<Head>, StoreError> {
        self.inner.head()
    }
    fn generation(&self) -> u64 {
        self.inner.generation()
    }
    fn set_head(
        &self,
        name: &Name,
        prev: Option<&Name>,
        at: u64,
        writes: u64,
    ) -> Result<Head, StoreError> {
        self.events
            .borrow_mut()
            .push((self.inner.gateway_id().to_owned(), "head", Some(*name)));
        self.inner.set_head(name, prev, at, writes)
    }
    fn snapshots(&self) -> Result<Vec<SnapshotEntry>, StoreError> {
        self.inner.snapshots()
    }
    fn list(&self, after: Option<&Name>, limit: usize) -> Result<Vec<ObjectEntry>, StoreError> {
        self.inner.list(after, limit)
    }
    fn delete(&self, names: &[Name], head_root: Option<&Name>) -> Result<Deleted, StoreError> {
        self.inner.delete(names, head_root)
    }
    fn held(&self, after: Option<&Name>, limit: usize) -> Result<Vec<HeldEntry>, StoreError> {
        self.inner.held(after, limit)
    }
    fn undo(&self, names: Option<&[Name]>) -> Result<u64, StoreError> {
        self.inner.undo(names)
    }
}

#[test]
fn records_retake_priority_at_the_next_blob_boundary() {
    let rig = Rig::new("priority");
    photos(&rig, 8);
    let (store, first) = front(&rig);
    let env = rig.env(T0);
    let mut pass = GatewayPass::new(&env, &store).expect("pass");
    while !pass.past_records() {
        assert!(matches!(pass.step().expect("step"), Step::Worked));
    }
    assert_eq!(store.head().expect("head").expect("set").name, first.name);
    assert!(matches!(
        pass.step().expect("one blob boundary"),
        Step::Worked
    ));
    rig.grow(1, "a note during media upload");
    let next = rig.snapshot(T0 + 1_000);
    let bundles = pass.stats.bundles;
    assert_eq!(pass.step().expect("observe records"), Step::Restarted);
    for _ in 0..5 {
        if store.head().expect("head").expect("set").name == next.root.name {
            break;
        }
        assert!(matches!(pass.step().expect("records"), Step::Worked));
    }
    assert_eq!(
        store.head().expect("head").expect("set").name,
        next.root.name
    );
    assert_eq!(
        pass.stats.bundles, bundles,
        "no blob bundle overtook pending records"
    );
    assert_eq!(gateway(&rig, &store).acked_writes, next.writes);
    finish(&mut pass);
}

#[test]
fn a_chunk_is_read_once_and_held_chunks_require_no_source_read() {
    let rig = Rig::new("once");
    photos(&rig, 3);
    let (store, _) = front(&rig);
    let env = rig.env(T0);
    let mut pass = GatewayPass::new(&env, &store).expect("pass");
    finish(&mut pass);
    assert_eq!(env.source_reads(), 6, "three originals and three previews");
    let before = store.stored_puts();
    for file in centraid_vault::backup::files::content_files(rig.vault()).expect("files") {
        rig.state
            .mark_blob_confirmed(&file.h, false)
            .expect("forget receipt");
    }
    let env = rig.env(T0 + 1);
    let mut pass = GatewayPass::new(&env, &store).expect("pass");
    finish(&mut pass);
    assert_eq!(
        env.source_reads(),
        0,
        "Exists resumes without reading held chunks"
    );
    assert_eq!(store.stored_puts(), before);
}

#[test]
fn thumbnails_go_newest_first_and_before_originals() {
    let rig = Rig::new("newest");
    photos(&rig, 5);
    let (store, _) = front(&rig);
    let events = Rc::new(RefCell::new(Vec::new()));
    let observed = Observed {
        inner: store.clone(),
        events: Rc::clone(&events),
    };
    let env = rig.env(T0);
    let mut pass = GatewayPass::new(&env, &observed).expect("pass");
    finish(&mut pass);
    let files = centraid_vault::backup::files::content_files(rig.vault()).expect("files");
    let mut previews: Vec<_> = files.iter().filter(|file| !file.is_original()).collect();
    previews.sort_by_key(|file| std::cmp::Reverse(file.created_at.clone()));
    let expected = sealed::chunk_name(&rig.keys, &previews[0].h);
    let names: Vec<Name> = events
        .borrow()
        .iter()
        .filter_map(|(_, kind, name)| (*kind == "bundle").then_some(*name).flatten())
        .collect();
    assert_eq!(names.first(), Some(&expected));
    let preview_names = media_names(&rig, Class::Thumbnails);
    assert!(
        names
            .iter()
            .take(previews.len())
            .all(|name| preview_names.contains(name))
    );
}

#[test]
fn a_completed_pass_stores_every_original() {
    let rig = Rig::new("os");
    photos(&rig, 2);
    let (store, _) = front(&rig);
    let env = rig.env(T0);
    let mut pass = GatewayPass::new(&env, &store).expect("a pass");
    let originals: Vec<Name> = media_names(&rig, Class::Originals).into_iter().collect();
    while matches!(pass.step().expect("steps"), Step::Worked | Step::Restarted) {}
    for name in &originals {
        assert!(
            store.has_bytes(name),
            "a confirmed original must be present"
        );
    }
    assert!(
        engine::standing(&rig.state, store.gateway_id())
            .expect("standing")
            .originals
    );
}

#[test]
fn a_gateway_that_loses_the_head_while_media_goes_up_restarts_the_pass() {
    let rig = Rig::new("headmoves");
    photos(&rig, 3);
    let (store, root) = front(&rig);
    let early = store.checkpoint();
    let env = rig.env(T0);
    let mut pass = GatewayPass::new(&env, &store).expect("a pass");
    while !pass.past_records() {
        pass.step().expect("steps");
    }
    assert_eq!(store.head().expect("head").expect("set").name, root.name);
    store.roll_back(&early);
    assert!(matches!(
        pass.recheck_head().expect("rechecks"),
        Step::Restarted
    ));
    while matches!(pass.step().expect("steps"), Step::Worked | Step::Restarted) {}
    assert_eq!(store.head().expect("head").expect("set").name, root.name);
    assert!(pass.stats.exists_calls > 0, "the restart was a recovery");
}

#[test]
fn read_back_finds_a_rotten_chunk_withdraws_the_claims_and_the_next_pass_mends_it() {
    let rig = Rig::new("rot");
    rig.grow(20, "rot");
    photos(&rig, 2);
    let (store, _) = front(&rig);
    run(&rig, &[&store], Policy::WIFI, T0);
    let victim = *media_names(&rig, Class::Originals)
        .iter()
        .next()
        .expect("an original");
    assert!(store.flip_bit(&victim));

    let env = rig.env(T0 + 10);
    let report = engine::read_back(&env, &store).expect("reads back");
    assert!(
        report.damaged.contains(&victim),
        "the walk reads every name in a few passes"
    );
    let withdrawn = gateway(&rig, &store);
    assert!(
        withdrawn.conf.is_some(),
        "one damaged blob does not withdraw the records checkpoint"
    );
    assert!(
        !engine::standing(&rig.state, store.gateway_id())
            .expect("standing")
            .originals
    );

    // The gateway marked it damaged: `exists` lists it, a delete frees it, a resend mends it.
    let stats = run(&rig, &[&store], Policy::WIFI, T0 + 20);
    assert!(stats[0].freed >= 1 || store.exists(&[victim]).expect("exists").is_empty());
    assert!(
        store.exists(&[victim]).expect("exists").is_empty(),
        "held whole again"
    );
    assert!(
        engine::standing(&rig.state, store.gateway_id())
            .expect("standing")
            .originals
    );
}

#[test]
fn the_members_rule_decides_which_class_crosses_which_link() {
    let metered = |photos_on_cellular, asked| Policy {
        manual: false,
        link: Link::Metered,
        photos_on_cellular,
        asked,
    };
    assert!(Policy::WIFI.allows(Class::Originals, true));
    assert!(
        !metered(false, false).allows(Class::Records, false),
        "Wi-Fi only by default"
    );
    assert!(
        metered(false, true).allows(Class::Records, false),
        "Back up now sends records"
    );
    assert!(
        !metered(false, true).allows(Class::Originals, false),
        "never a heavy original"
    );
    assert!(!metered(false, true).allows(Class::Thumbnails, false));
    assert!(metered(true, false).allows(Class::Thumbnails, false));
    assert!(
        metered(true, false).allows(Class::Originals, false),
        "photos, when the member says"
    );
    assert!(
        !metered(true, false).allows(Class::Originals, true),
        "a video original never"
    );
}

#[test]
fn on_a_metered_link_with_the_default_rule_nothing_moves() {
    let rig = Rig::new("metered");
    photos(&rig, 2);
    let (store, _) = front(&rig);
    let before = store.counts();
    let policy = Policy {
        manual: false,
        link: Link::Metered,
        photos_on_cellular: false,
        asked: false,
    };
    run(&rig, &[&store], policy, T0);
    assert_eq!(store.counts().frames, before.frames);
    assert_eq!(store.counts().heads, before.heads);
    run(
        &rig,
        &[&store],
        Policy {
            asked: true,
            ..policy
        },
        T0 + 1,
    );
    let standing = engine::standing(&rig.state, store.gateway_id()).expect("standing");
    assert!(standing.records.is_some());
    assert!(!standing.thumbnails && !standing.originals);
}

#[test]
fn a_photo_is_held_whole_from_its_individual_confirmation() {
    let rig = Rig::new("whole");
    let big = rig.add_original(&[7_u8; 100]);
    let (store, _) = front(&rig);
    let env = rig.env(T0);
    assert!(
        !engine::held_whole(&env, store.gateway_id(), &big).expect("asks"),
        "nothing yet"
    );
    run(&rig, &[&store], Policy::WIFI, T0);
    assert!(engine::held_whole(&env, store.gateway_id(), &big).expect("asks"));
    assert_eq!(
        engine::holders(&env, &big).expect("holders"),
        vec![store.gateway_id().to_owned()]
    );
}

#[test]
fn an_unanswered_record_is_retried_before_a_head_can_be_published() {
    struct Forgetful {
        inner: MemoryStore,
        root: Name,
        advertise_missing: std::cell::Cell<bool>,
    }
    impl Store for Forgetful {
        fn gateway_id(&self) -> &str {
            self.inner.gateway_id()
        }
        fn incarnation(&self) -> Result<[u8; 16], StoreError> {
            self.inner.incarnation()
        }
        fn exists(&self, names: &[Name]) -> Result<Vec<Name>, StoreError> {
            let mut missing = self.inner.exists(names)?;
            if self.advertise_missing.get()
                && names.contains(&self.root)
                && !missing.contains(&self.root)
            {
                missing.push(self.root);
            }
            Ok(missing)
        }
        fn bundle(&self, parts: &[Outgoing]) -> Result<Vec<(Name, FrameAnswer)>, StoreError> {
            let mut answers = self.inner.bundle(parts)?;
            self.advertise_missing.set(false);
            answers.pop();
            Ok(answers)
        }
        fn get(&self, name: &Name, sink: &mut dyn std::io::Write) -> Result<u64, StoreError> {
            self.inner.get(name, sink)
        }
        fn head(&self) -> Result<Option<Head>, StoreError> {
            self.inner.head()
        }
        fn set_head(
            &self,
            name: &Name,
            prev: Option<&Name>,
            at: u64,
            writes: u64,
        ) -> Result<Head, StoreError> {
            self.inner.set_head(name, prev, at, writes)
        }
        fn snapshots(&self) -> Result<Vec<SnapshotEntry>, StoreError> {
            self.inner.snapshots()
        }
        fn list(&self, after: Option<&Name>, limit: usize) -> Result<Vec<ObjectEntry>, StoreError> {
            self.inner.list(after, limit)
        }
        fn delete(&self, names: &[Name], head_root: Option<&Name>) -> Result<Deleted, StoreError> {
            self.inner.delete(names, head_root)
        }
        fn held(&self, after: Option<&Name>, limit: usize) -> Result<Vec<HeldEntry>, StoreError> {
            self.inner.held(after, limit)
        }
        fn undo(&self, names: Option<&[Name]>) -> Result<u64, StoreError> {
            self.inner.undo(names)
        }
    }
    let rig = Rig::new("rule");
    rig.grow(10, "rule");
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0 * 2);
    rig.pair(&store);
    rig.snapshot(T0);
    let newest = rig
        .state
        .device()
        .expect("device")
        .newest
        .expect("newest")
        .0;
    let forgetful = Forgetful {
        inner: store.clone(),
        root: newest,
        advertise_missing: std::cell::Cell::new(true),
    };
    let env = rig.env(T0);
    let mut pass = GatewayPass::new(&env, &forgetful).expect("pass");
    for _ in 0..100 {
        if !matches!(pass.step().expect("step"), Step::Worked | Step::Restarted) {
            break;
        }
    }
    assert!(
        store.head().expect("head").is_none(),
        "an omitted acknowledgement cannot publish a checkpoint"
    );
    let mut retry = GatewayPass::new(&env, &forgetful).expect("retry");
    while matches!(retry.step().expect("step"), Step::Worked | Step::Restarted) {}
    assert!(
        store.head().expect("head").is_some(),
        "a new pass discovers the stored objects"
    );
}

#[test]
fn collection_deletes_what_no_kept_root_reaches_and_never_a_reachable_name() {
    let rig = Rig::new("collect");
    rig.grow(20, "collect");
    photos(&rig, 2);
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0);
    rig.pair(&store);
    let day = 24 * 60 * 60 * 1000;
    // Sixteen weeks of daily-ish snapshots, each with a changed vault: more than retention keeps.
    let mut roots = Vec::new();
    for n in 0..24_u64 {
        store.set_clock_ms(T0 + n * 5 * day);
        rig.raw()
            .execute("UPDATE vault SET writes = writes + 1", [])
            .expect("an edit");
        let taken = rig.snapshot(T0 + n * 5 * day);
        run(&rig, &[&store], Policy::WIFI, T0 + n * 5 * day);
        roots.push(taken.root);
    }
    let snapshots = store.snapshots().expect("snapshots");
    assert_eq!(snapshots.len(), 24);
    let kept = retention::keep(&snapshots);
    assert!(
        kept.len() < 24 && kept.contains(&roots[23].name),
        "the newest is kept"
    );

    let collect_at = T0 + 24 * 5 * day;
    store.set_clock_ms(collect_at);
    let env = rig.env(collect_at);
    let listing_before: BTreeSet<Name> =
        store.contents().into_iter().map(|(name, _)| name).collect();
    let outcome = collect(&env, &store);
    let Collected::Done { deleted, .. } = outcome else {
        panic!("collection stopped: {outcome:?}");
    };
    assert!(deleted > 0, "old snapshots' objects are garbage");
    let held: BTreeSet<Name> = store
        .held(None, 1000)
        .expect("held")
        .into_iter()
        .map(|entry| entry.name)
        .collect();
    assert_eq!(held.len(), deleted);
    // Nothing a kept root, the head or a claimed root reaches was deleted.
    for root in roots.iter().filter(|root| kept.contains(&root.name)) {
        for name in everything(&rig, root, &store) {
            assert!(!held.contains(&name), "a kept snapshot's name was deleted");
        }
    }
    let head = store.head().expect("head").expect("set").name;
    assert!(!held.contains(&head));
    let after: BTreeSet<Name> = store
        .exists(&listing_before.iter().copied().collect::<Vec<_>>())
        .expect("exists")
        .into_iter()
        .collect();
    assert_eq!(
        after.len(),
        deleted,
        "exactly the held ones are missing now"
    );
}

#[test]
fn collection_stops_in_doubt_when_a_kept_root_will_not_open() {
    let rig = Rig::new("doubt");
    rig.grow(10, "doubt");
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0 * 4);
    rig.pair(&store);
    let first = rig.snapshot(T0);
    run(&rig, &[&store], Policy::WIFI, T0);
    rig.raw()
        .execute("UPDATE vault SET writes = writes + 1", [])
        .expect("an edit");
    let day = 24 * 60 * 60 * 1000;
    rig.snapshot(T0 + 2 * day);
    run(&rig, &[&store], Policy::WIFI, T0 + 2 * day);
    // The first root is kept (the newest of its day), and its copy rots on the gateway while the
    // phone's node cache no longer holds it.
    assert!(store.flip_bit(&first.root.name));
    let cached = rig.state.get_node(&first.root.name).expect("reads");
    assert!(cached.is_some());
    rig.state
        .forget_nodes_except(&[].into_iter().collect())
        .expect("forgets all");
    let env = rig.env(T0 + 3 * day);
    let before = store.counts().deletes;
    let outcome = collect(&env, &store);
    assert!(matches!(outcome, Collected::Doubt(_)), "{outcome:?}");
    assert_eq!(store.counts().deletes, before, "doubt never deletes");
}

#[test]
fn a_member_who_undid_a_delete_keeps_those_names_for_a_week() {
    let rig = Rig::new("undo");
    rig.grow(10, "undo");
    photos(&rig, 1);
    let (store, _) = front(&rig);
    run(&rig, &[&store], Policy::WIFI, T0);
    // A stray name nothing reaches is garbage; the member's Undo of it keeps it.
    let stray = {
        let sealed =
            centraid_media::sealed::seal(&rig.keys, Class::Records, b"stray").expect("seals");
        store
            .bundle(&[Outgoing::of(sealed.name, sealed.object)])
            .expect("sent");
        sealed.name
    };
    let now = T0 * 2 + 86_400_000;
    store.set_clock_ms(now);
    let env = rig.env(now);
    store
        .delete(
            &[stray],
            store.head().expect("head").map(|head| head.name).as_ref(),
        )
        .expect("deleted");
    retention::undo(&env, &store, &[stray]).expect("undone");
    let outcome = collect(&env, &store);
    assert!(
        matches!(outcome, Collected::Done { deleted: 0, .. }),
        "{outcome:?}"
    );
    assert!(store.exists(&[stray]).expect("exists").is_empty());
    store.set_clock_ms(now + 8 * 86_400_000);
    let later = rig.env(now + 8 * 86_400_000);
    let outcome = collect(&later, &store);
    assert!(
        matches!(outcome, Collected::Done { deleted: 1, .. }),
        "a week on it is garbage again"
    );
}

#[test]
fn public_relayed_path_confirms_records_and_thumbnails_while_holding_originals() {
    let rig = Rig::new("relayed");
    photos(&rig, 3);
    let store = MemoryStore::new("relayed-gw");
    store.set_clock_ms(T0 * 2);
    store.set_relayed(true);
    rig.pair_with_relay(&store, Some("https://relay.iroh.network".to_owned()), false);
    rig.snapshot(T0);
    let env = rig.env(T0);
    let mut pass = GatewayPass::new(&env, &store).expect("pass");
    finish(&mut pass);
    let standing = engine::standing(&rig.state, store.gateway_id()).expect("standing");
    assert!(standing.records.is_some() && standing.thumbnails && !standing.originals);
    assert_eq!(pass.wait_reason(), Some(WaitReason::Relayed));
    let originals = media_names(&rig, Class::Originals);
    assert_eq!(originals.len(), 3);
    assert!(originals.iter().all(|name| !store.has_bytes(name)));
    store.set_relayed(false);
    let env = rig.env(T0 + 1_000);
    let mut retry = GatewayPass::new(&env, &store).expect("retry");
    finish(&mut retry);
    assert!(
        engine::standing(&rig.state, store.gateway_id())
            .expect("standing")
            .originals
    );
    assert!(originals.iter().all(|name| store.has_bytes(name)));
}

#[test]
fn direct_and_custom_relay_paths_upload_originals_and_public_relays_wait() {
    for (label, relayed, custom, complete) in [
        ("direct", false, false, true),
        ("custom", true, true, true),
        ("public", true, false, false),
    ] {
        let rig = Rig::new(label);
        photos(&rig, 2);
        let store = MemoryStore::new(label);
        store.set_clock_ms(T0 * 2);
        store.set_relayed(relayed);
        rig.pair_with_relay(&store, Some("https://relay.example".to_owned()), custom);
        rig.snapshot(T0);
        let env = rig.env(T0);
        let mut pass = GatewayPass::new(&env, &store).expect("pass");
        finish(&mut pass);
        let standing = engine::standing(&rig.state, store.gateway_id()).expect("standing");
        assert!(standing.records.is_some() && standing.thumbnails);
        assert_eq!(standing.originals, complete, "{label}");
        assert_eq!(
            pass.wait_reason(),
            if complete {
                None
            } else {
                Some(WaitReason::Relayed)
            }
        );
    }
}

#[test]
fn retention_keeps_seven_daily_four_weekly_six_monthly_and_always_the_newest() {
    const DAY: u64 = 24 * 60 * 60 * 1000;
    let snapshot = |day: u64, held: bool| SnapshotEntry {
        name: Name::from_bytes([u8::try_from(day).expect("a byte"); 32]),
        taken_at_ms: T0 + day * DAY,
        registered_at_ms: T0 + day * DAY,
        epoch: 1,
        generation: day,
        held_at_ms: held.then_some(T0),
        purge_after_ms: held.then_some(T0 + 7 * DAY),
    };
    // Names are one byte of the day, so keep the history under 256 days of distinct names.
    let entries: Vec<SnapshotEntry> = (0..250).map(|day| snapshot(day, false)).collect();
    let kept = retention::keep(&entries);
    let day_of = |name: &Name| u64::from(name.as_bytes()[0]);
    let kept_days: BTreeSet<u64> = kept.iter().map(day_of).collect();
    assert!(kept_days.contains(&249), "the newest is always kept");
    for day in 243..250 {
        assert!(
            kept_days.contains(&day),
            "the last seven days are kept: {day}"
        );
    }
    assert!(
        (7..=17).contains(&kept.len()),
        "7 daily + 4 weekly + 6 monthly, overlapping: {}",
        kept.len()
    );
    assert!(
        kept_days.iter().all(|day| *day >= 60),
        "nothing older than the sixth month back: {kept_days:?}"
    );
    assert!(
        kept_days.iter().any(|day| (60..243).contains(day)),
        "weekly and monthly reach back"
    );

    // A snapshot already held for deletion is never kept, even as the newest.
    let mut with_held = entries;
    with_held.push(snapshot(250, true));
    let kept = retention::keep(&with_held);
    assert!(!kept.contains(&Name::from_bytes([250; 32])));
    assert!(
        kept.contains(&Name::from_bytes([249; 32])),
        "the newest that is not held stands"
    );
}

struct RefusingStore {
    inner: MemoryStore,
    head_err: Option<centraid_vault::backup::store::Refusal>,
    bundle_err: Option<centraid_vault::backup::store::Refusal>,
}

impl Store for RefusingStore {
    fn gateway_id(&self) -> &str {
        self.inner.gateway_id()
    }
    fn incarnation(&self) -> Result<[u8; 16], StoreError> {
        self.inner.incarnation()
    }
    fn exists(&self, names: &[Name]) -> Result<Vec<Name>, StoreError> {
        self.inner.exists(names)
    }
    fn bundle(&self, parts: &[Outgoing]) -> Result<Vec<(Name, FrameAnswer)>, StoreError> {
        if let Some(refusal) = &self.bundle_err {
            return Err(StoreError::Refused(refusal.clone()));
        }
        self.inner.bundle(parts)
    }
    fn get(&self, name: &Name, sink: &mut dyn std::io::Write) -> Result<u64, StoreError> {
        self.inner.get(name, sink)
    }
    fn check_name(&self, name: &Name) -> Result<NameCheck, StoreError> {
        self.inner.check_name(name)
    }
    fn head(&self) -> Result<Option<Head>, StoreError> {
        if let Some(refusal) = &self.head_err {
            return Err(StoreError::Refused(refusal.clone()));
        }
        self.inner.head()
    }
    fn generation(&self) -> u64 {
        self.inner.generation()
    }
    fn set_head(
        &self,
        name: &Name,
        prev: Option<&Name>,
        at: u64,
        writes: u64,
    ) -> Result<Head, StoreError> {
        self.inner.set_head(name, prev, at, writes)
    }
    fn snapshots(&self) -> Result<Vec<SnapshotEntry>, StoreError> {
        self.inner.snapshots()
    }
    fn list(&self, after: Option<&Name>, limit: usize) -> Result<Vec<ObjectEntry>, StoreError> {
        self.inner.list(after, limit)
    }
    fn delete(&self, names: &[Name], head_root: Option<&Name>) -> Result<Deleted, StoreError> {
        self.inner.delete(names, head_root)
    }
    fn held(&self, after: Option<&Name>, limit: usize) -> Result<Vec<HeldEntry>, StoreError> {
        self.inner.held(after, limit)
    }
    fn undo(&self, names: Option<&[Name]>) -> Result<u64, StoreError> {
        self.inner.undo(names)
    }
}

#[test]
fn unauthorized_stops_with_pair_again_and_persists_reach_pair_again() {
    use centraid_vault::backup::engine::Stop;
    use centraid_vault::backup::state::Reach;
    use centraid_vault::backup::store::Refusal;

    let rig = Rig::new("unauth");
    rig.grow(5, "unauth");
    let (inner, _) = front(&rig);
    let store = RefusingStore {
        inner,
        head_err: Some(Refusal::Unauthorized),
        bundle_err: None,
    };
    let env = rig.env(T0);
    let mut pass = GatewayPass::new(&env, &store).expect("a pass");
    let step = pass.step().expect("steps");
    assert_eq!(step, Step::Stopped(Stop::PairAgain));
    assert_eq!(pass.stop_reason(), Some(&Stop::PairAgain));
    let row = rig
        .state
        .gateway(store.gateway_id())
        .expect("reads")
        .expect("paired");
    assert_eq!(
        row.reach,
        Reach::PairAgain,
        "401 Unauthorized must persist Reach::PairAgain on the gateway row"
    );
}

#[test]
fn disk_full_does_not_persist_reach_unreachable() {
    use centraid_vault::backup::engine::Stop;
    use centraid_vault::backup::state::Reach;
    use centraid_vault::backup::store::Refusal;

    // 1. Stop::Full must leave Reach::Ok intact (the gateway answered, its disk is full).
    let rig_full = Rig::new("full_reach");
    rig_full.grow(5, "full_reach");
    photos(&rig_full, 1);
    let (inner, _) = front(&rig_full);
    let store = RefusingStore {
        inner,
        head_err: None,
        bundle_err: Some(Refusal::DiskFull),
    };
    let env = rig_full.env(T0);
    let mut pass = GatewayPass::new(&env, &store).expect("a pass");
    loop {
        match pass.step().expect("steps") {
            Step::Worked | Step::Restarted => {}
            Step::Stopped(stop) => {
                assert_eq!(stop, Stop::Full);
                break;
            }
            Step::Done => panic!("expected Stop::Full"),
        }
    }
    let row = rig_full
        .state
        .gateway(store.gateway_id())
        .expect("reads")
        .expect("paired");
    assert_eq!(
        row.reach,
        Reach::Ok,
        "Stop::Full must not overwrite Reach::Ok with Reach::Unreachable"
    );
}

struct TruncatingStore {
    inner: MemoryStore,
    truncate_left: std::cell::Cell<usize>,
}

impl Store for TruncatingStore {
    fn gateway_id(&self) -> &str {
        self.inner.gateway_id()
    }
    fn incarnation(&self) -> Result<[u8; 16], StoreError> {
        self.inner.incarnation()
    }
    fn exists(&self, names: &[Name]) -> Result<Vec<Name>, StoreError> {
        self.inner.exists(names)
    }
    fn bundle(&self, parts: &[Outgoing]) -> Result<Vec<(Name, FrameAnswer)>, StoreError> {
        let left = self.truncate_left.get();
        if left > 0 && parts.len() > 1 && self.inner.head()?.is_some() {
            self.truncate_left.set(left - 1);
            return self.inner.bundle(&parts[..1]);
        }
        self.inner.bundle(parts)
    }
    fn get(&self, name: &Name, sink: &mut dyn std::io::Write) -> Result<u64, StoreError> {
        self.inner.get(name, sink)
    }
    fn check_name(&self, name: &Name) -> Result<NameCheck, StoreError> {
        self.inner.check_name(name)
    }
    fn head(&self) -> Result<Option<Head>, StoreError> {
        self.inner.head()
    }
    fn generation(&self) -> u64 {
        self.inner.generation()
    }
    fn set_head(
        &self,
        name: &Name,
        prev: Option<&Name>,
        at: u64,
        writes: u64,
    ) -> Result<Head, StoreError> {
        self.inner.set_head(name, prev, at, writes)
    }
    fn snapshots(&self) -> Result<Vec<SnapshotEntry>, StoreError> {
        self.inner.snapshots()
    }
    fn list(&self, after: Option<&Name>, limit: usize) -> Result<Vec<ObjectEntry>, StoreError> {
        self.inner.list(after, limit)
    }
    fn delete(&self, names: &[Name], head_root: Option<&Name>) -> Result<Deleted, StoreError> {
        self.inner.delete(names, head_root)
    }
    fn held(&self, after: Option<&Name>, limit: usize) -> Result<Vec<HeldEntry>, StoreError> {
        self.inner.held(after, limit)
    }
    fn undo(&self, names: Option<&[Name]>) -> Result<u64, StoreError> {
        self.inner.undo(names)
    }
}

#[test]
fn partial_bundle_response_retries_unanswered_frames() {
    let rig = Rig::new("partial_bundle");
    photos(&rig, 4);
    let (inner, taken) = front(&rig);
    let store = TruncatingStore {
        inner,
        truncate_left: std::cell::Cell::new(3),
    };
    let env = rig.env(T0);
    let mut pass = GatewayPass::new(&env, &store).expect("a pass");
    loop {
        match pass.step().expect("steps") {
            Step::Worked | Step::Restarted => {}
            Step::Done => break,
            Step::Stopped(stop) => panic!("unexpected stop: {stop:?}"),
        }
    }
    assert_eq!(
        store.truncate_left.get(),
        0,
        "all three truncated bundle responses should have been exercised"
    );
    let standing = engine::standing(&rig.state, store.gateway_id()).expect("standing");
    assert!(standing.records.is_some());
    assert!(standing.thumbnails);
    assert!(standing.originals);

    // Every single record, thumbnail, and original chunk in the tree must actually be present
    // in the store — none silently dropped by the truncated bundle responses.
    let expected: Vec<Name> = everything(&rig, &taken, &store.inner).into_iter().collect();
    let missing = store.inner.exists(&expected).expect("exists");
    assert!(
        missing.is_empty(),
        "unanswered frames must be retried, not silently dropped; missing: {}",
        missing.len()
    );
}

#[test]
fn one_missing_os_original_does_not_hide_confirmed_previews_or_change_root() {
    let rig = Rig::new("unstreamed_os");
    let bytes = b"OS original arrives after its records".repeat(40);
    let hash = PlaintextHash::of(&bytes);
    rig.vault()
        .commit(|tx| {
            tx.connection().execute(
                "INSERT INTO blob(hash,size) VALUES(?1,?2)",
                centraid_vault::rusqlite::params![hash.as_bytes().as_slice(), bytes.len() as i64],
            )?;
            Ok(())
        })
        .expect("claim");
    let thumb = rig.add_thumbnail(&hash, b"preview already local", "2026-04-01T00:00:00.000Z");
    let (store, root) = front(&rig);
    run(&rig, &[&store], Policy::WIFI, T0);
    assert!(gateway(&rig, &store).conf.is_some());
    assert!(!rig.state.blob_confirmed(&hash).expect("original"));
    assert!(rig.state.blob_confirmed(&thumb).expect("preview"));
    let before = store.counts().heads;
    let sealed = sealed::seal_blob_chunk(&rig.keys, &bytes).expect("seal");
    let answer = store
        .bundle(&[Outgoing::of(sealed.name, sealed.object)])
        .expect("stream");
    assert_eq!(answer.len(), 1);
    rig.state.mark_blob_confirmed(&hash, true).expect("receipt");
    run(&rig, &[&store], Policy::WIFI, T0 + 1_000);
    assert_eq!(
        store.counts().heads,
        before,
        "media upload never calls SetHead"
    );
    assert_eq!(
        rig.state
            .device()
            .expect("device")
            .newest
            .map(|(name, _)| name),
        Some(root.name)
    );
    assert!(
        engine::standing(&rig.state, store.gateway_id())
            .expect("standing")
            .originals
    );
}

#[test]
fn a_second_gateway_is_refused_without_changing_the_first_pairing() {
    let rig = Rig::new("singleton");
    let (store, _) = front(&rig);
    let other = centraid_vault::backup::state::Gateway::paired(
        "other".to_owned(),
        Vec::new(),
        None,
        false,
        "Other".to_owned(),
        1,
        T0,
    );
    assert!(rig.state.add_gateway(&other).is_err());
    let gateway = rig
        .state
        .paired_gateway()
        .expect("ledger")
        .expect("paired gateway");
    assert_eq!(gateway.gateway_id, store.gateway_id());
}

#[test]
fn retention_collect_visits_shared_blobs_subtrees_once_across_kept_snapshots() {
    let rig = Rig::new("memo_collect");
    rig.grow(10, "memo_collect");
    photos(&rig, 4);
    let store = MemoryStore::new("desk");
    store.set_clock_ms(T0 * 4);
    rig.pair(&store);
    let day = 24 * 60 * 60 * 1000;

    let mut roots = Vec::new();
    for n in 0..5_u64 {
        rig.raw()
            .execute("UPDATE vault SET writes = writes + 1", [])
            .expect("one page edit");
        let taken = rig.snapshot(T0 + n * day);
        run(&rig, &[&store], Policy::WIFI, T0 + n * day);
        roots.push(taken.root);
    }

    // Counting Store wrapper on `get`: clear cached subtrees (except roots? or clear all nodes so
    // Fetching reads from the store and caches into `state`). Because `Fetching` populates `state`
    // on first miss, count `NodeSource::plaintext` calls via `CountingSource` on `retention::reachable`,
    // AND verify `retention::collect` succeeds with memoized shared blobs subtree!
    struct CountingSource<'a> {
        inner: &'a dyn tree::NodeSource,
        reads: std::cell::RefCell<std::collections::BTreeMap<Name, usize>>,
    }
    impl tree::NodeSource for CountingSource<'_> {
        fn plaintext(&self, name: &Name) -> centraid_vault::backup::Result<Option<Vec<u8>>> {
            *self.reads.borrow_mut().entry(*name).or_insert(0) += 1;
            self.inner.plaintext(name)
        }
    }

    let source = CountingSource {
        inner: &rig.state,
        reads: std::cell::RefCell::new(std::collections::BTreeMap::new()),
    };
    let reached = retention::reachable(&source, &roots).expect("reachable");
    let shared_blobs = tree::root_of(&rig.state, &roots[0])
        .expect("root0")
        .blob_set_root;
    assert_eq!(
        source.reads.borrow().get(&shared_blobs.name).copied(),
        Some(1),
        "shared blobs root across all 5 kept snapshots must be decoded once"
    );
    assert!(reached.contains_key(&shared_blobs.name));

    let env = rig.env(T0 + 6 * day);
    let outcome = collect(&env, &store);
    assert!(matches!(outcome, Collected::Done { .. }));
}

#[test]
fn a_large_records_capture_streams_in_bounded_memory_without_a_disk_spool() {
    let _serial = crate::common::backup_memory_exclusive();
    let rig = Rig::new("streaming-records");
    for i in 0..300u64 {
        let mut buf = [0; 1024];
        blake3::Hasher::new()
            .update(&i.to_le_bytes())
            .finalize_xof()
            .fill(&mut buf);
        backup_support::common::insert_note(rig.vault(), &hex::encode(buf)).expect("note");
    }
    let (store, root) = front(&rig);
    assert!(
        tree::root_of(&rig.state, &root)
            .expect("root")
            .range_count()
            > 5
    );
    run(&rig, &[&store], Policy::WIFI, T0);
    assert_eq!(centraid_vault::pagesource::live_pins(), 0);
    assert!(
        centraid_vault::backup::content::MemoryBudget::peak_bytes().expect("peak")
            <= centraid_vault::backup::content::MEMORY_LIMIT_BYTES
    );
    assert!(!rig.scratch.join("vault.staging").exists());
    let target = rig.scratch.join("restored.db");
    let restore = centraid_vault::backup::restore::Restore::open(
        &rig.keys,
        &[&store as &dyn Store],
        &root.name,
    )
    .expect("restore");
    restore.records(&target).expect("records");
    let copy = centraid_vault::Vault::open(&target).expect("vault");
    assert_eq!(
        centraid_vault::backup::drill::dump(rig.vault()).expect("original rows"),
        centraid_vault::backup::drill::dump(&copy).expect("restored rows")
    );
}

#[test]
fn a_read_back_says_how_many_it_drew_at_random_apart_from_the_walk() {
    let rig = Rig::new("drawn");
    rig.grow(40, "drawn");
    photos(&rig, 4);
    let (store, _) = front(&rig);
    run(&rig, &[&store], Policy::WIFI, T0);
    for turn in 0..6 {
        let report = engine::read_back(&rig.env(T0 + 10 + turn), &store).expect("reads back");
        let drawn = engine::SAMPLE_CHUNKS.min(usize::try_from(report.population).expect("fits"));
        assert_eq!(report.drawn, drawn as u64, "turn {turn}");
    }
}

#[test]
fn deferred_readback_preserves_the_sample_counter_cursor_and_health_work() {
    let _serial = crate::common::backup_memory_exclusive();
    use centraid_vault::backup::content::{MemoryBudget, RUST_PIPELINE_BYTES};
    let rig = Rig::new("deferred-readback");
    rig.grow(40, "records");
    let (store, _) = front(&rig);
    run(&rig, &[&store], Policy::WIFI, T0);
    let before = gateway(&rig, &store);
    let fetches = store.fetches();
    let pressure = MemoryBudget::acquire(
        RUST_PIPELINE_BYTES - (2 * sealed::MAX_OBJECT_BYTES + 768 * 1024) + 1,
    )
    .expect("native metadata pressure");
    let report = engine::read_back(&rig.env(T0 + 1), &store).expect("deferred");
    assert!(report.deferred);
    assert_eq!(report.read, 0);
    assert_eq!(report.drawn, 0);
    assert_eq!(store.fetches(), fetches);
    let after = gateway(&rig, &store);
    assert_eq!(after.sample_counter, before.sample_counter);
    assert_eq!(after.scrub_cursor, before.scrub_cursor);
    assert_eq!(after.readback_ms, before.readback_ms);
    drop(pressure);
    let resumed = engine::read_back(&rig.env(T0 + 2), &store).expect("resumed");
    assert!(!resumed.deferred);
    assert!(resumed.drawn > 0);
    assert_eq!(
        gateway(&rig, &store).sample_counter,
        before.sample_counter + 1
    );
}
