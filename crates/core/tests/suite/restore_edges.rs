//! A RESTORE AT ITS EDGES, THROUGH THE CORE'S DOORS, AGAINST A REAL GATEWAY
//! (#1080, the adversarial sweep).
//!
//! What a restore owes a member whatever goes wrong: words that are not
//! theirs are refused before anything is asked; damage on the gateway is
//! refused before any claim, so the old phone goes on backing up; a restore
//! cut short leaves nothing that stops the next one; and whoever claims last
//! is the one writer, with every phone it superseded frozen and saying so.

use crate::common;

use std::panic::AssertUnwindSafe;
use std::path::PathBuf;

use centraid_api_proto::core_v1 as wire;
use serde_json::json;

use common::*;

fn note(handle: &centraid_core::Handle, title: &str, body: &str) {
    command(
        handle,
        "note.add",
        &json!({ "title": title, "body": body, "format": "plain" }),
        &format!("note:{title}"),
    );
}

/// **A RESTORE KILLED BETWEEN ITS CHECK AND ITS CLAIM IS FINISHED BY THE
/// NEXT ONE** (#1080, R3). The first attempt fetched and checked the vault
/// and died before it claimed anything: no writer epoch moved, and the old
/// phone is still the writer. What it laid down must not read to the next
/// attempt as a vault this phone already holds, or that vault is never
/// claimed — the old phone goes on as the writer, and the new phone keeps a
/// copy nothing backs up.
#[test]
fn a_restore_killed_before_its_claim_is_finished_by_the_next_one() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old_path = old_dir.path().join("vault.db");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    note(&old, "Before", "written before the phone was lost");
    drain(&old, at_home());

    let new_dir = tempfile::tempdir().expect("a directory");
    let runtime = runtime();
    let request = prepared_request(new_dir.path(), &gateway, &runtime);
    let killed = std::panic::catch_unwind(AssertUnwindSafe(|| {
        centraid_core::phone::restore::run_hooked(
            &new_dir.path().join("custody.db"),
            &request,
            runtime.handle(),
            &mut |_| panic!("the phone dies between the check and the claim"),
            &mut |_| {},
        )
    }));
    assert!(killed.is_err(), "the first attempt died");
    assert_eq!(gateway.writer(&vault_id()).0, 1, "nothing was claimed");

    // THE MEMBER OPENS THE APP AGAIN AND RESTORES AGAIN.
    let restored = restore(new_dir.path(), &gateway);
    assert_eq!(
        restored.vaults.len(),
        1,
        "the vault comes back: {restored:?}"
    );
    assert_eq!(gateway.writer(&vault_id()).0, 2, "one claim, one epoch");
    let path = PathBuf::from(&restored.vaults[0].path);
    assert_eq!(rows(&path), rows(&old_path), "row for row");
    let refused = try_drain(&old, at_home()).expect_err("the old phone is superseded");
    assert_eq!(refused.code(), wire::ErrorCode::VaultMoved, "{refused}");
    let phone = reopen(&path);
    assert_eq!(
        status(&phone).destinations.len(),
        1,
        "the restored vault is paired"
    );
    let next = drain(&phone, at_home());
    assert!(
        next.acked_at_ms.is_some(),
        "the restored phone backs up: {next:?}"
    );
}

/// **ONE DAMAGED THUMBNAIL ON THE GATEWAY DOES NOT COST A RESTORE THE REST
/// OF THE GRID** (#1080, R2). The claim landed and every derivative comes
/// back in `fetch` bundles; a thumbnail whose object does not open is the one
/// the grid draws without — as for any derivative the gateway does not hold
/// — never the reason every derivative after it is not fetched.
#[test]
fn a_damaged_thumbnail_costs_a_restore_that_thumbnail_alone() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    let mut thumbs = Vec::new();
    for index in 0..3 {
        let photo = bytes_of(&format!("photograph {index}"), 60_000);
        let staged = stage(&old, owned("image/heic", &photo), &photo);
        let thumb = bytes_of(&format!("thumbnail {index}"), 4_000);
        add_asset(&old, &staged, "photo");
        let thumb_handle = stage(&old, thumb_of(&staged, &thumb), &thumb);
        thumbs.push((thumb_handle.content_hash, thumb));
    }
    drain(&old, at_home());
    // THE NEWEST THUMBNAIL'S OBJECT IS DAMAGED: it is fetched first.
    let (damaged, _) = thumbs.last().expect("three").clone();
    gateway
        .spawned
        .corrupt(
            &vault_id(),
            &chunk_of(
                &thumbs.last().expect("three").1,
                0,
                centraid_media::sealed::Class::Thumbnails,
            ),
        )
        .expect("a bit flips");

    let new_dir = tempfile::tempdir().expect("a directory");
    let restored = restore(new_dir.path(), &gateway);
    assert_eq!(restored.vaults.len(), 1, "{restored:?}");
    let path = PathBuf::from(&restored.vaults[0].path);
    // R3 (12c): the vault opens as soon as records are in; thumbnails follow in background passes.
    assert_eq!(restored.vaults[0].derivatives_total, 3, "{restored:?}");
    assert_eq!(restored.vaults[0].derivatives_landed, 0, "{restored:?}");
    let phone = reopen(&path);
    drain(&phone, at_home());
    assert!(
        status(&phone).restoring.is_none(),
        "confirmed-damaged thumbnail does not keep restoring forever"
    );
    let bytes = centraid_blobs::ByteStore::open(path.with_extension("bytes")).expect("opens");
    for (hash, thumb) in &thumbs {
        let held = bytes
            .read(centraid_blobs::ContentHash::parse_hex(hash).expect("hex"))
            .ok();
        if *hash == damaged {
            assert!(held.is_none(), "nothing damaged lands");
        } else {
            assert_eq!(
                held.as_ref(),
                Some(thumb),
                "an undamaged thumbnail came back"
            );
        }
    }
}

/// **AN OLD PHONE LEARNS IT WAS SUPERSEDED AT ITS FIRST CONTACT, NOT ITS
/// FIRST WRITE** (#1080, R6; the root's simulator repro). Another phone
/// restored the vault and claimed the next writer epoch. The old phone's next
/// pass has nothing to write — no snapshot due, no new file — so no `PUT` is
/// ever refused `MOVED`; it reached the gateway and read as alive, taking
/// edits that could only ever be stranded. The gateway's head answers the
/// writer epoch on every read, and a pass now asks it at contact.
#[test]
fn an_old_phone_learns_it_moved_at_its_first_contact() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old_path = old_dir.path().join("vault.db");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    note(&old, "Before", "written before the move");
    drain(&old, at_home());
    let new_dir = tempfile::tempdir().expect("a directory");
    let restored = restore(new_dir.path(), &gateway);
    assert_eq!(restored.vaults.len(), 1);
    assert_eq!(gateway.writer(&vault_id()).0, 2);

    // THE OLD PHONE'S NEXT PASS: nothing to write.
    let refused = try_drain(&old, quietly()).expect_err("superseded, learned at contact");
    assert_eq!(refused.code(), wire::ErrorCode::VaultMoved, "{refused}");
    assert!(status(&old).frozen, "the old phone says it is frozen");
    drop(old);

    // AND A RELAUNCH OF IT KNOWS AT ONCE.
    let old = reopen(&old_path);
    assert!(status(&old).frozen);
    let again = try_drain(&old, quietly()).expect_err("still superseded");
    assert_eq!(again.code(), wire::ErrorCode::VaultMoved, "{again}");
}

fn block_swap_journal(shelf: &std::path::Path) -> PathBuf {
    let path = shelf.join(keys().home_name()).join("vault.db.swap.tmp");
    std::fs::create_dir_all(&path).expect("a directory where the swap must write a file");
    path
}

/// **A CLAIM THAT LANDED AND AN INSTALL THAT FAILED IS SAID AS BOTH, AND THE NEXT RESTORE FINISHES
/// IT** (`RestoreUnfinished`, `.agents/skills/backup/harness.md`).
#[test]
fn a_claim_that_landed_with_the_install_refused_is_unfinished_and_a_second_restore_finishes_it() {
    let _guard = backup_memory_lock();
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    note(&old, "Before", "written before the move");
    drain(&old, at_home());
    let new_dir = tempfile::tempdir().expect("a directory");
    let blocked = block_swap_journal(new_dir.path());

    let unfinished = restore(new_dir.path(), &gateway);
    assert!(unfinished.vaults.is_empty(), "{unfinished:?}");
    assert_eq!(unfinished.unclaimed.len(), 1, "{unfinished:?}");
    assert!(unfinished.unclaimed[0].claimed, "{unfinished:?}");
    assert!(
        unfinished.unclaimed[0].reason.contains("vault.db.swap.tmp"),
        "{unfinished:?}"
    );
    assert_eq!(gateway.writer(&vault_id()).0, 2, "the claim landed");
    assert!(published_vaults(new_dir.path()).is_empty());

    std::fs::remove_dir(blocked).expect("unblock the journal");
    let finished = restore(new_dir.path(), &gateway);
    assert_eq!(finished.vaults.len(), 1, "{finished:?}");
    assert!(finished.unclaimed.is_empty(), "{finished:?}");
}

#[cfg(debug_assertions)]
#[test]
fn the_development_marker_refuses_the_install_only_after_the_claim() {
    let _guard = backup_memory_lock();
    let gateway = gateway();
    let source = tempfile::tempdir().expect("a directory");
    let old = phone(source.path());
    pair(&old, &gateway);
    drain(&old, at_home());
    let shelf = tempfile::tempdir().expect("a directory");
    let marker = shelf.path().join("centraid-dev-restore-adopt-fail");
    std::fs::write(&marker, b"").expect("the marker is written");
    let refused = restore(shelf.path(), &gateway);
    assert!(refused.vaults.is_empty(), "{refused:?}");
    assert_eq!(refused.unclaimed.len(), 1, "{refused:?}");
    assert!(refused.unclaimed[0].claimed, "{refused:?}");
    assert!(
        refused.unclaimed[0]
            .reason
            .contains("installing the restored vault"),
        "{refused:?}"
    );
    std::fs::remove_file(marker).expect("the marker goes");
    assert_eq!(restore(shelf.path(), &gateway).vaults.len(), 1);
}

fn published_vaults(dir: &std::path::Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).expect("lists") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            found.extend(published_vaults(&path));
        } else if path.file_name().is_some_and(|name| name == "vault.db") {
            found.push(path.display().to_string());
        }
    }
    found
}

fn prepared_request(
    dir: &std::path::Path,
    gateway: &Gateway,
    runtime: &tokio::runtime::Runtime,
) -> wire::RestoreRequest {
    let mut request = wire::RestoreRequest {
        phrase: WORDS.to_owned(),
        payload: gateway.payload(),
        confirm_unproven: true,
        ..Default::default()
    };
    let reply = centraid_core::phone::restore::run_hooked(
        &dir.join("custody.db"),
        &request,
        runtime.handle(),
        &mut |_| {},
        &mut |_| {},
    )
    .expect("prepare writer credentials");
    request.credentials = Some(wire::WriterCredentials {
        saved: reply.credentials_to_store,
    });
    request
}

/// **WORDS THAT ARE NOT THE MEMBER'S ARE REFUSED BEFORE ANYTHING IS ASKED,
/// OR FIND NOTHING** (#1080, R1). A phrase with a bad checksum or the wrong
/// number of words is refused before any gateway is dialled; a valid phrase
/// of another seed derives vaults the gateway does not hold, and finds none.
/// Either way nothing is written on the phone, the gateway's writer epoch and
/// head do not move, and the old phone goes on backing up.
#[test]
fn words_that_are_not_the_members_change_nothing() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    drain(&old, at_home());
    let before = gateway.writer(&vault_id());
    let tokens_before = tokens(&gateway);

    let new_dir = tempfile::tempdir().expect("a directory");
    let ask_with = |phrase: &str| {
        try_ask(
            &shelf(new_dir.path()),
            wire::request::Kind::Restore(wire::RestoreRequest {
                phrase: phrase.to_owned(),
                payload: gateway.payload(),
                confirm_unproven: true,
                ..wire::RestoreRequest::default()
            }),
        )
    };
    let mut words: Vec<&str> = WORDS.split_whitespace().collect();
    words[23] = "abandon";
    let checksum = ask_with(&words.join(" ")).expect_err("a bad checksum");
    assert_eq!(
        checksum.code(),
        wire::ErrorCode::InvalidRequest,
        "{checksum}"
    );
    let short = ask_with(
        &WORDS
            .split_whitespace()
            .take(23)
            .collect::<Vec<_>>()
            .join(" "),
    )
    .expect_err("twenty-three words");
    assert_eq!(short.code(), wire::ErrorCode::InvalidRequest, "{short}");
    let another = centraid_identity::RecoveryPhrase::generate()
        .expect("words")
        .words()
        .collect::<Vec<_>>()
        .join(" ");
    let Ok(wire::response::Kind::Restore(nothing)) = ask_with(&another) else {
        panic!("another member's words are an answer");
    };
    assert!(nothing.vaults.is_empty(), "{nothing:?}");
    assert!(
        published_vaults(new_dir.path()).is_empty(),
        "{:?}",
        published_vaults(new_dir.path())
    );
    assert_eq!(gateway.writer(&vault_id()), before);
    assert_eq!(tokens(&gateway), tokens_before, "no grant was minted");
    let next = drain(&old, at_home());
    assert!(
        next.acked_at_ms.is_some(),
        "the old phone backs up: {next:?}"
    );
}

/// How the gateway's copy of one object is damaged.
#[derive(Debug, Clone, Copy)]
enum Damage {
    /// One bit flipped.
    Flip,
    /// Cut to half its length.
    Truncate,
    /// The file gone from `objects/`.
    Remove,
}

impl Damage {
    fn apply(self, file: &std::path::Path, offset: u64, size: u64) {
        match self {
            Self::Flip => {
                let mut bytes = std::fs::read(file).expect("reads");
                let middle = usize::try_from(offset + size / 2).expect("fits");
                bytes[middle] ^= 1;
                std::fs::write(file, bytes).expect("writes");
            }
            Self::Truncate => {
                let bytes = std::fs::read(file).expect("reads");
                let cut = usize::try_from(offset + size / 2).expect("fits");
                std::fs::write(file, &bytes[..cut]).expect("writes");
            }
            Self::Remove => std::fs::remove_file(file).expect("removes"),
        }
    }
}

/// **DAMAGE ON THE GATEWAY IS REFUSED BEFORE ANY CLAIM** (#1080, R2). A
/// flipped bit, a truncation or a missing file in a range or in the head's
/// manifest: the restore refuses, writes nothing that reads as a vault, and
/// moves no writer epoch — so the old phone is not frozen over a vault no
/// phone could restore, and goes on backing up.
#[test]
fn damage_on_the_gateway_is_refused_before_any_claim() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old_path = old_dir.path().join("vault.db");
    let old = phone(old_dir.path());
    let id = pair(&old, &gateway)
        .destination
        .expect("a destination")
        .gateway_id;
    note(&old, "Before", "a note the damage must not cost");
    drain(&old, at_home());
    let head = head_of(&old_path, &id);
    let ranges = ranges_at(&old_path, &head);
    let range = ranges[ranges.len() / 2];
    let slice_of = |name: centraid_media::sealed::Name| {
        gateway
            .spawned
            .object_slice(
                &vault_id(),
                &centraid_gateway::rules::ids::Name::from_bytes(*name.as_bytes()),
            )
            .expect("object in pack")
    };
    for (what, name) in [("a range", range), ("the manifest", head)] {
        for damage in [Damage::Flip, Damage::Truncate, Damage::Remove] {
            let (file, offset, size) = slice_of(name);
            let sound = std::fs::read(&file).expect("reads");
            damage.apply(&file, offset, size);
            let new_dir = tempfile::tempdir().expect("a directory");
            let refused = try_restore(new_dir.path(), &gateway.payload());
            assert!(refused.is_err(), "{damage:?} {what}: {refused:?}");
            assert!(
                published_vaults(new_dir.path()).is_empty(),
                "{damage:?} {what} left {:?}",
                published_vaults(new_dir.path())
            );
            assert_eq!(
                gateway.writer(&vault_id()),
                (1, Some(head)),
                "{damage:?} {what}: no claim"
            );
            std::fs::write(&file, sound).expect("mends");
        }
    }
    // SOUND AGAIN, it restores; and the old phone was never frozen.
    let next = drain(&old, quietly());
    assert_eq!(next.stopped, wire::DrainStop::Empty as i32, "{next:?}");
    let new_dir = tempfile::tempdir().expect("a directory");
    assert_eq!(restore(new_dir.path(), &gateway).vaults.len(), 1);
}

/// **A GATEWAY THAT DIES MID-FETCH LEAVES NOTHING THAT BLOCKS THE NEXT
/// RESTORE** (#1080, R3). The restore stops as unreachable with nothing laid
/// down and no epoch moved; once the gateway is back the next restore
/// finishes, claiming once.
#[test]
fn a_gateway_that_dies_mid_fetch_is_restored_from_next_time() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    for index in 0..40 {
        note(
            &old,
            &format!("note {index}"),
            &"a line of the vault ".repeat(200),
        );
    }
    drain(&old, at_home());

    let new_dir = tempfile::tempdir().expect("a directory");
    // The scan shares one connection now (#1188), so far fewer answered bytes are spent before the
    // fetch begins: the budget is what lets the handshake and the head through, and cuts the fetch.
    gateway.cable().cut_after_answers(16 * 1024);
    let cut =
        try_restore(new_dir.path(), &gateway.payload()).expect_err("the gateway went mid-fetch");
    assert_eq!(cut.code(), wire::ErrorCode::PeerUnreachable, "{cut}");
    assert!(
        published_vaults(new_dir.path()).is_empty(),
        "{:?}",
        published_vaults(new_dir.path())
    );
    assert_eq!(gateway.writer(&vault_id()).0, 1, "no epoch was spent");

    gateway.cable().mend();
    let restored = try_restore(new_dir.path(), &gateway.payload())
        .unwrap_or_else(|error| panic!("the next restore finishes: {error}"));
    assert_eq!(restored.vaults.len(), 1, "{restored:?}");
    assert_eq!(gateway.writer(&vault_id()).0, 2, "one claim");
}

/// **A RESTORE KILLED AFTER ITS CLAIM, BEFORE IT KEPT THE VAULT, IS FINISHED
/// BY THE NEXT ONE** (#1080, R3). The claim landed and the ledger holds the
/// token it answered, but the phone died before the vault was named
/// `vault.db`. The next restore lays the vault down again over what was left
/// and claims once more, since nothing tells it the first claim's ledger was
/// finished; the half-kept ledger does not survive into the vault it keeps.
#[test]
fn a_restore_killed_after_its_claim_is_finished_by_the_next_one() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old_path = old_dir.path().join("vault.db");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    note(&old, "Before", "written before the phone was lost");
    drain(&old, at_home());

    let new_dir = tempfile::tempdir().expect("a directory");
    let first = restore(new_dir.path(), &gateway);
    assert_eq!(first.vaults.len(), 1, "{first:?}");
    assert_eq!(gateway.writer(&vault_id()).0, 2);
    // KILLED BEFORE ITS LAST STEP: what adopt() leaves before the rename.
    let kept = PathBuf::from(&first.vaults[0].path);
    std::fs::rename(&kept, kept.with_file_name("vault.db.restoring")).expect("renames");

    let again = restore(new_dir.path(), &gateway);
    assert_eq!(again.vaults.len(), 1, "the vault comes back: {again:?}");
    assert_eq!(PathBuf::from(&again.vaults[0].path), kept);
    assert_eq!(gateway.writer(&vault_id()).0, 3, "claimed once more");
    assert_eq!(rows(&kept), rows(&old_path), "row for row");
    let refused = try_drain(&old, quietly()).expect_err("the old phone is fenced");
    assert_eq!(refused.code(), wire::ErrorCode::VaultMoved, "{refused}");
    let phone = reopen(&kept);
    note(&phone, "After", "written on the restored phone");
    let next = drain(&phone, at_home());
    assert!(next.acked_at_ms.is_some(), "it backs up: {next:?}");
}

/// **A GATEWAY THAT DIES AFTER THE CLAIM LEAVES THE RESTORED VAULT** (#1080,
/// R3). The claim landed, so the old phone is fenced; the vault was checked
/// before it, so it is kept, and the grid the gateway took with it is fetched
/// on demand. Neither phone is left without the vault, and once the gateway
/// is back the restored phone backs up at the epoch it claimed — no second
/// claim is spent.
#[test]
fn a_gateway_that_dies_after_the_claim_leaves_the_restored_vault() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old_path = old_dir.path().join("vault.db");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    let mut thumbs = Vec::new();
    for index in 0..12 {
        let photo = bytes_of(&format!("photograph {index}"), 20_000);
        let staged = stage(&old, owned("image/heic", &photo), &photo);
        let thumb = bytes_of(&format!("thumbnail {index}"), 30_000);
        add_asset(&old, &staged, "photo");
        thumbs.push(stage(&old, thumb_of(&staged, &thumb), &thumb).content_hash);
    }
    drain(&old, at_home());

    let new_dir = tempfile::tempdir().expect("a directory");
    let runtime = runtime();
    let request = prepared_request(new_dir.path(), &gateway, &runtime);
    let restored = centraid_core::phone::restore::run_hooked(
        &new_dir.path().join("custody.db"),
        &request,
        runtime.handle(),
        // THE GATEWAY GOES once the claim's answer is through, before the
        // grid's 360 KB.
        &mut |_| gateway.cable().cut_after_answers(8 * 1024),
        &mut |_| {},
    )
    .unwrap_or_else(|error| panic!("the claim landed and the vault is kept: {error}"));
    keep_restored(&restored);
    assert_eq!(restored.vaults.len(), 1, "{restored:?}");
    assert_eq!(gateway.writer(&vault_id()).0, 2, "one claim");
    let path = PathBuf::from(&restored.vaults[0].path);
    assert_eq!(rows(&path), rows(&old_path), "row for row");
    let bytes = centraid_blobs::ByteStore::open(path.with_extension("bytes")).expect("opens");
    let landed = thumbs
        .iter()
        .filter(|hash| {
            bytes
                .read(centraid_blobs::ContentHash::parse_hex(hash).expect("hex"))
                .is_ok()
        })
        .count();
    assert!(landed < thumbs.len(), "the gateway went mid-grid");

    gateway.cable().mend();
    let refused = try_drain(&old, quietly()).expect_err("the old phone is fenced");
    assert_eq!(refused.code(), wire::ErrorCode::VaultMoved, "{refused}");
    let phone = reopen(&path);
    note(&phone, "After", "written on the restored phone");
    let next = drain(&phone, at_home());
    assert!(next.acked_at_ms.is_some(), "it backs up: {next:?}");
    assert_eq!(gateway.writer(&vault_id()).0, 2, "at the epoch it claimed");
}

/// **TWO PHONES RESTORING ONE VAULT AT ONCE END WITH ONE WRITER** (#1080,
/// R4). Each checks the head and claims it; whichever claims last is the
/// writer, and the other's first pass is refused `MOVED` and freezes, saying
/// so. Neither is left believing it is the writer.
#[test]
fn two_phones_restoring_at_once_end_with_one_writer() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    note(&old, "Shared", "the vault two phones restore at once");
    drain(&old, at_home());

    let dirs = [
        tempfile::tempdir().expect("a directory"),
        tempfile::tempdir().expect("a directory"),
    ];
    let restores: Vec<_> = dirs
        .iter()
        .map(|dir| {
            let path = dir.path().to_path_buf();
            let payload = gateway.payload();
            std::thread::spawn(move || try_restore(&path, &payload))
        })
        .collect();
    let answers: Vec<_> = restores
        .into_iter()
        .map(|thread| thread.join().expect("a restore thread"))
        .collect();
    let restored: Vec<PathBuf> = answers
        .iter()
        .filter_map(|answer| answer.as_ref().ok())
        .filter_map(|answer| answer.vaults.first())
        .map(|vault| PathBuf::from(&vault.path))
        .collect();
    assert!(!restored.is_empty(), "{answers:?}");
    let (epoch, _) = gateway.writer(&vault_id());
    assert_eq!(epoch, 1 + restored.len() as u64, "one claim each");

    let mut writers = 0;
    for path in &restored {
        let phone = reopen(path);
        match try_drain(&phone, at_home()) {
            Ok(drained) => {
                assert!(drained.acked_at_ms.is_some(), "{drained:?}");
                writers += 1;
            }
            Err(error) => {
                assert_eq!(error.code(), wire::ErrorCode::VaultMoved, "{error}");
                assert!(status(&phone).frozen, "the loser says it is frozen");
            }
        }
    }
    assert_eq!(writers, 1, "exactly one writer");
    let refused = try_drain(&old, at_home()).expect_err("the old phone is superseded");
    assert_eq!(refused.code(), wire::ErrorCode::VaultMoved);
}

/// **A CHAIN OF RESTORES: A TO B TO C** (#1080, R5). B is frozen when C
/// claims, A stays frozen, and C backs up.
#[test]
fn a_chain_of_restores_freezes_every_phone_but_the_last() {
    let gateway = gateway();
    let a_dir = tempfile::tempdir().expect("a directory");
    let a = phone(a_dir.path());
    pair(&a, &gateway);
    note(&a, "Written on A", "the first phone");
    drain(&a, at_home());

    let b_dir = tempfile::tempdir().expect("a directory");
    let b = reopen(&PathBuf::from(
        &restore(b_dir.path(), &gateway).vaults[0].path,
    ));
    note(&b, "Written on B", "the second phone");
    assert!(drain(&b, at_home()).acked_at_ms.is_some());

    let c_dir = tempfile::tempdir().expect("a directory");
    let c_path = PathBuf::from(&restore(c_dir.path(), &gateway).vaults[0].path);
    let c = reopen(&c_path);
    assert_eq!(gateway.writer(&vault_id()).0, 3);
    for (who, phone) in [("A", &a), ("B", &b)] {
        let refused = try_drain(phone, at_home()).expect_err("superseded");
        assert_eq!(
            refused.code(),
            wire::ErrorCode::VaultMoved,
            "{who}: {refused}"
        );
        assert!(status(phone).frozen, "{who} says it is frozen");
    }
    note(&c, "Written on C", "the third phone");
    let drained = drain(&c, at_home());
    assert!(drained.acked_at_ms.is_some(), "C backs up: {drained:?}");
    assert!(
        rows(&c_path)
            .get("note")
            .is_some_and(|notes| notes.len() == 3),
        "C holds what A and B wrote"
    );
}

/// **THE OLD PHONE AFTER A MOVE CHANGES NOTHING AT THE GATEWAY** (#1080, R6).
/// A pass and Back up now are refused `MOVED`, the OS's bundles too, and the status
/// says frozen; the gateway's head, epoch and objects are what the new phone
/// left.
#[test]
fn the_old_phone_after_a_move_changes_nothing_at_the_gateway() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    drain(&old, at_home());
    let new_dir = tempfile::tempdir().expect("a directory");
    let new = reopen(&PathBuf::from(
        &restore(new_dir.path(), &gateway).vaults[0].path,
    ));
    drain(&new, at_home());
    let writer = gateway.writer(&vault_id());
    let held = gateway.held(&vault_id());

    let photo = bytes_of("a photograph taken on the old phone after the move", 50_000);
    let staged = stage(&old, owned("image/heic", &photo), &photo);
    add_asset(&old, &staged, "photo");
    for request in [
        at_home(),
        wire::DrainRequest {
            asked: true,
            ..at_home()
        },
    ] {
        let refused = try_drain(&old, request).expect_err("a moved phone's pass");
        assert_eq!(refused.code(), wire::ErrorCode::VaultMoved, "{refused}");
    }
    assert!(status(&old).frozen);
    assert_eq!(gateway.writer(&vault_id()), writer);
    assert_eq!(gateway.held(&vault_id()), held, "no object moved");
}

/// **A PHONE THAT HEARD THE VAULT MOVED WRITES NOTHING, BY ANY DOOR** (#1301): a member's command,
/// a followed store's pass and a camera roll's ingest are refused or stop quietly, while the phone
/// that has not heard yet still writes. Restore and the ledger keep working.
#[test]
fn a_phone_that_heard_the_vault_moved_refuses_every_write_and_a_follow_stops_quietly() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    drain(&old, at_home());
    let new_dir = tempfile::tempdir().expect("a directory");
    let new = reopen(&PathBuf::from(
        &restore(new_dir.path(), &gateway).vaults[0].path,
    ));
    drain(&new, at_home());

    note(&old, "Before", "this phone has not heard yet");
    let refused = try_drain(&old, at_home()).expect_err("a moved phone's pass");
    assert_eq!(refused.code(), wire::ErrorCode::VaultMoved);
    assert!(status(&old).frozen);

    let written = old.command(
        "note.add",
        &json!({ "title": "After", "body": "x", "format": "plain" }),
        "note:after",
    );
    assert_eq!(
        written.expect_err("a frozen phone writes nothing").code(),
        wire::ErrorCode::VaultMoved
    );
    let followed = try_ask(
        &old,
        wire::request::Kind::Follow(wire::FollowRequest {
            verb: wire::FollowVerb::Trigger as i32,
            ..Default::default()
        }),
    )
    .expect("a follow on a frozen phone stops quietly");
    let wire::response::Kind::Follow(followed) = followed else {
        panic!("a follow answer");
    };
    assert!(
        !followed.declined && followed.sentence.is_empty(),
        "{followed:?}"
    );
    assert!(status(&old).frozen);
}

/// The vault restored from `gateway` onto a new phone in `dir`, which then
/// took a photograph and wrote a note and backed both up: everything the old
/// phone's copy does not hold. Answers the new phone and the photograph's
/// object at the gateway.
fn moved_on(
    gateway: &Gateway,
    dir: &std::path::Path,
) -> (centraid_core::Handle, centraid_media::sealed::Name) {
    let new = reopen(&PathBuf::from(&restore(dir, gateway).vaults[0].path));
    let photo = bytes_of("a photograph only the new phone took", 50_000);
    let staged = stage(&new, owned("image/heic", &photo), &photo);
    add_asset(&new, &staged, "photo");
    note(&new, "Newer", "written on the new phone after the restore");
    let backed = drain(&new, at_home());
    assert!(backed.acked_at_ms.is_some(), "{backed:?}");
    let object = centraid_media::sealed::Name::from_bytes(
        *chunk_of(&photo, 0, centraid_media::sealed::Class::Originals).as_bytes(),
    );
    assert!(gateway.held(&vault_id()).contains(&object));
    (new, object)
}

/// The new phone is still the writer: it backs up what it writes next, at the
/// writer epoch it holds, and the gateway still holds its photograph.
fn goes_on_writing(
    new: &centraid_core::Handle,
    gateway: &Gateway,
    object: &centraid_vault::backup::naming::Name,
) {
    let epoch = gateway.writer(&vault_id()).0;
    note(new, "Newest", "written after the old phone tried to pair");
    let next = drain(new, at_home());
    assert!(
        next.acked_at_ms.is_some(),
        "the new phone backs up: {next:?}"
    );
    assert_eq!(gateway.writer(&vault_id()).0, epoch, "still its epoch");
    assert!(gateway.held(&vault_id()).contains(object));
}

/// A pairing asked for through the core, as the Backup screen's "Add a
/// laptop" does.
fn try_pair(
    handle: &centraid_core::Handle,
    gateway: &Gateway,
) -> centraid_core::Result<wire::response::Kind> {
    try_ask(
        handle,
        wire::request::Kind::PairPhone(wire::PairRequest {
            credentials: None,
            payload: gateway.payload(),
            short_code: String::new(),
            ..Default::default()
        }),
    )
}

/// **A SUPERSEDED PHONE CANNOT TAKE THE VAULT BACK BY PAIRING** (#1080, R6;
/// the root's simulator repro). The new phone wrote after the restore; the
/// old one, frozen, paired the same gateway with a fresh code. A takeover
/// would have made its older copy the writer: its next pass set the head over
/// the new phone's, and retention then collected every file only the new
/// phone held. The pairing is refused `MOVED`, before anything is claimed or
/// cleared, with the way back in its sentence; the gateway's writer and head
/// stay the new phone's, the old phone stays frozen, and the new phone goes
/// on backing up.
#[test]
fn a_superseded_phone_that_pairs_again_is_refused() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    note(&old, "Before", "written before the move");
    drain(&old, at_home());
    let new_dir = tempfile::tempdir().expect("a directory");
    let (new, object) = moved_on(&gateway, new_dir.path());
    let learned = try_drain(&old, quietly()).expect_err("superseded");
    assert_eq!(learned.code(), wire::ErrorCode::VaultMoved, "{learned}");
    assert!(status(&old).frozen);
    let writer = gateway.writer(&vault_id());

    let refused = try_pair(&old, &gateway).expect_err("a frozen phone takes nothing back");
    assert_eq!(refused.code(), wire::ErrorCode::VaultMoved, "{refused}");
    assert!(
        refused.sentence().contains("use this phone instead"),
        "the way back is Backup's restore: {}",
        refused.sentence()
    );
    assert_eq!(gateway.writer(&vault_id()), writer, "nothing was claimed");
    assert!(status(&old).frozen, "it stays frozen");
    let again = try_drain(&old, at_home()).expect_err("still superseded");
    assert_eq!(again.code(), wire::ErrorCode::VaultMoved, "{again}");
    assert_eq!(gateway.writer(&vault_id()), writer);
    goes_on_writing(&new, &gateway, &object);
}

/// **A SUPERSEDED PHONE CANNOT FORGET ITS WAY BACK EITHER** (#1080, R6).
/// Forgetting the gateway would take the row that carries the phone's `MOVED`
/// mark with it: the phone would read as no longer frozen, and its next
/// pairing would find no record of the gateway — the lost-ledger takeover —
/// and claim the vault with its older copy after all. The forget is refused
/// `MOVED`, the phone stays frozen, and pairing again is still refused.
#[test]
fn a_superseded_phone_cannot_forget_its_way_back() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old = phone(old_dir.path());
    let id = pair(&old, &gateway)
        .destination
        .expect("a destination")
        .gateway_id;
    note(&old, "Before", "written before the move");
    drain(&old, at_home());
    let new_dir = tempfile::tempdir().expect("a directory");
    let (new, object) = moved_on(&gateway, new_dir.path());
    let learned = try_drain(&old, quietly()).expect_err("superseded");
    assert_eq!(learned.code(), wire::ErrorCode::VaultMoved, "{learned}");
    let writer = gateway.writer(&vault_id());

    let forgot = try_ask(
        &old,
        wire::request::Kind::ForgetDestination(wire::ForgetDestinationRequest { gateway_id: id }),
    )
    .expect_err("a frozen phone keeps the record that freezes it");
    assert_eq!(forgot.code(), wire::ErrorCode::VaultMoved, "{forgot}");
    assert!(status(&old).frozen, "it stays frozen");
    drop(old);
    let old = reopen(&old_dir.path().join("vault.db"));
    assert!(status(&old).frozen, "and a relaunch knows it");
    let refused = try_pair(&old, &gateway).expect_err("still nothing taken back");
    assert_eq!(refused.code(), wire::ErrorCode::VaultMoved, "{refused}");
    assert_eq!(gateway.writer(&vault_id()), writer, "nothing was claimed");
    goes_on_writing(&new, &gateway, &object);
}

/// **AN OLD PHONE WHOSE PAIRING IS ITS FIRST CONTACT SINCE THE MOVE IS
/// REFUSED TOO** (#1080, R6). Nothing told it yet that it moved: no pass of
/// it has reached the gateway since the restore. Its ledger holds the gateway
/// at the epoch its token was minted at, and the gateway answers a higher
/// writer epoch — so its copy is older than the gateway's, and the pairing is
/// refused `MOVED` and freezes it, rather than claiming over the new phone.
#[test]
fn an_old_phone_whose_first_contact_is_a_pairing_is_refused() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    note(&old, "Before", "written before the move");
    drain(&old, at_home());
    let new_dir = tempfile::tempdir().expect("a directory");
    let (new, object) = moved_on(&gateway, new_dir.path());
    assert!(!status(&old).frozen, "it has not heard yet");
    let writer = gateway.writer(&vault_id());

    let refused = try_pair(&old, &gateway).expect_err("its copy is older than the gateway's");
    assert_eq!(refused.code(), wire::ErrorCode::VaultMoved, "{refused}");
    assert_eq!(gateway.writer(&vault_id()), writer, "nothing was claimed");
    assert!(status(&old).frozen, "the pairing told it");
    let again = try_drain(&old, at_home()).expect_err("superseded");
    assert_eq!(again.code(), wire::ErrorCode::VaultMoved, "{again}");
    goes_on_writing(&new, &gateway, &object);
}

/// **A PHONE THAT LOST ITS LEDGER STILL TAKES ITS VAULT OVER** (#1080,
/// R-1080-C17). The vault's own phone lost its backup ledger — its record of
/// the gateway, its token, every acknowledgement — and pairs again with a
/// fresh code. Nothing on it says another phone superseded it, so it claims
/// the vault as ruled, and backs up from there.
#[test]
fn a_phone_that_lost_its_ledger_takes_its_vault_over() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("vault.db");
    let phone = phone(dir.path());
    pair(&phone, &gateway);
    note(&phone, "Before", "written before the ledger was lost");
    drain(&phone, at_home());
    drop(phone);
    let lost = centraid_vault::backup::state::DeviceState::path_for(&path);
    for suffix in ["", "-wal", "-shm"] {
        let mut file = lost.clone().into_os_string();
        file.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(file));
    }

    let phone = reopen(&path);
    pair(&phone, &gateway);
    assert_eq!(gateway.writer(&vault_id()).0, 2, "it claimed the vault");
    note(&phone, "After", "written once it took the vault over");
    let next = drain(&phone, at_home());
    assert!(next.acked_at_ms.is_some(), "it backs up: {next:?}");
    let restored_dir = tempfile::tempdir().expect("a directory");
    let restored = restore(restored_dir.path(), &gateway);
    assert_eq!(
        rows(&PathBuf::from(&restored.vaults[0].path)),
        rows(&path),
        "the head is its vault, row for row"
    );
}

/// **AFTER A RESTORE, NEW ITEMS GO AND NOTHING THE GATEWAY HOLDS GOES
/// AGAIN; AN ORIGINAL COMES BACK AS IT WAS, AND ONE THAT IS GONE SAYS SO**
/// (#1080, R7).
#[test]
fn after_a_restore_only_what_is_new_is_sent() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    let photo = bytes_of("an original from the lost phone", 300_000);
    let photo_handle = stage(&old, owned("image/heic", &photo), &photo);
    add_asset(&old, &photo_handle, "photo");
    let gone = bytes_of("an original the gateway will lose", 100_000);
    let gone_handle = stage(&old, owned("image/heic", &gone), &gone);
    add_asset(&old, &gone_handle, "photo");
    drain(&old, at_home());

    let new_dir = tempfile::tempdir().expect("a directory");
    let path = PathBuf::from(&restore(new_dir.path(), &gateway).vaults[0].path);
    let phone = reopen(&path);
    // R3: the vault is open, and the status says what the restore still owes: the two originals,
    // none of them back yet. When nothing is owed it says nothing.
    let owed = status(&phone)
        .restoring
        .expect("a restore owes its originals");
    assert_eq!(
        (owed.originals_total, owed.originals_back),
        (2, 0),
        "{owed:?}"
    );
    assert!(owed.previews_back <= owed.previews_total, "{owed:?}");
    // PHOTOS ASKS WHICH OF ITS PHOTOS STILL SHOW A PREVIEW ALONE: both, each once, in the order
    // asked; a hash the vault does not hold is not owed. Loading one original takes it off.
    let unknown = vec![9_u8; 32];
    let photo_hash = hex::decode(&photo_handle.content_hash).expect("hex");
    let gone_hash = hex::decode(&gone_handle.content_hash).expect("hex");
    let restore_state = |hashes: Vec<Vec<u8>>| {
        let wire::response::Kind::RestoreState(state) = ask(
            &phone,
            wire::request::Kind::RestoreState(wire::RestoreStateRequest {
                content_hashes: hashes,
            }),
        ) else {
            panic!("a restore state answers");
        };
        state
    };
    let owed_now = restore_state(vec![
        gone_hash.clone(),
        photo_hash.clone(),
        gone_hash.clone(),
        unknown.clone(),
    ]);
    assert_eq!(
        owed_now.progress,
        Some(owed),
        "the same counts as the status"
    );
    assert_eq!(
        owed_now.not_back,
        vec![gone_hash.clone(), photo_hash.clone()]
    );
    let wire::response::Kind::FetchOriginal(loaded) = ask(
        &phone,
        wire::request::Kind::FetchOriginal(wire::FetchOriginalRequest {
            paint_marks: false,
            content_hash: photo_hash.clone(),
        }),
    ) else {
        panic!("a fetch answers");
    };
    assert_eq!(loaded.outcome, wire::FetchOutcome::Landed as i32);
    let after_load = restore_state(vec![gone_hash.clone(), photo_hash.clone()]);
    assert_eq!(after_load.not_back, vec![gone_hash.clone()]);
    assert_eq!(
        after_load
            .progress
            .map(|p| (p.originals_total, p.originals_back)),
        Some((2, 1))
    );
    drain(&phone, at_home());
    assert!(
        status(&phone).restoring.is_none(),
        "every original is back, so nothing is owed"
    );
    assert_eq!(
        restore_state(vec![gone_hash, photo_hash, unknown]),
        wire::RestoreStateResponse::default(),
        "no restore is owed, so nothing is said"
    );
    let backed = status(&phone);
    assert_eq!(
        backed.content_confirmed, backed.content_total,
        "nothing to send"
    );
    let before = gateway.held(&vault_id());

    let fresh = bytes_of("taken on the restored phone", 80_000);
    let fresh_handle = stage(&phone, owned("image/heic", &fresh), &fresh);
    add_asset(&phone, &fresh_handle, "photo");
    let commits_before = gateway.spawned.commit_order().len();
    let next = drain(&phone, at_home());
    assert_eq!(next.stopped, wire::DrainStop::Empty as i32, "{next:?}");
    // THE NEW PHOTOGRAPH AND THE RECORDS THAT CHANGED, AND NOTHING THE GATEWAY HOLDS GOES AGAIN
    // (§8, bounded work): one chunk, and the records the command dirtied (a root, a leaf, the
    // ranges `photo.add` touched, a blobs node): a dozen at most, never the vault again.
    let added: Vec<_> = gateway
        .held(&vault_id())
        .difference(&before)
        .copied()
        .collect();
    let fresh_name = centraid_media::sealed::Name::from_bytes(
        *chunk_of(&fresh, 0, centraid_media::sealed::Class::Originals).as_bytes(),
    );
    assert!(added.contains(&fresh_name), "the new photograph went");
    assert!(
        added.len() <= 12,
        "{} objects for one photograph",
        added.len()
    );
    assert_eq!(
        gateway.spawned.commit_order().len() - commits_before,
        added.len(),
        "every object committed once, none again"
    );

    let fetch = |hash: &str| {
        let wire::response::Kind::FetchOriginal(fetched) = ask(
            &phone,
            wire::request::Kind::FetchOriginal(wire::FetchOriginalRequest {
                paint_marks: false,
                content_hash: hex::decode(hash).expect("hex"),
            }),
        ) else {
            panic!("a fetch answers");
        };
        fetched
    };
    // R3, PHASE 3: the restore left the originals owed, and the pass above brought them back,
    // newest first, so the photograph is held and a fetch of it answers where it is.
    let landed = fetch(&photo_handle.content_hash);
    assert_eq!(landed.outcome, wire::FetchOutcome::AlreadyHeld as i32);
    assert!(
        status(&phone).restoring.is_none(),
        "nothing is owed once every original is back"
    );
    // AN ORIGINAL THE PHONE DOES NOT HOLD COMES BACK BY ITS REF, as it was.
    let store = centraid_blobs::ByteStore::open(path.with_extension("bytes")).expect("opens");
    assert!(
        store
            .remove(
                centraid_blobs::ContentHash::parse_hex(&photo_handle.content_hash).expect("hash")
            )
            .expect("removes")
    );
    let landed = fetch(&photo_handle.content_hash);
    assert_eq!(landed.outcome, wire::FetchOutcome::Landed as i32);
    assert_eq!(
        blake3::hash(&std::fs::read(&landed.path).expect("reads"))
            .to_hex()
            .to_string(),
        photo_handle.content_hash,
        "the source's BLAKE3"
    );
    gateway
        .spawned
        .lose(
            &vault_id(),
            &chunk_of(&gone, 0, centraid_media::sealed::Class::Originals),
        )
        .expect("the gateway loses it");
    assert!(
        store
            .remove(
                centraid_blobs::ContentHash::parse_hex(&gone_handle.content_hash).expect("hash")
            )
            .expect("removes")
    );
    assert_eq!(
        fetch(&gone_handle.content_hash).outcome,
        wire::FetchOutcome::NotInBackup as i32
    );
}

fn restore_state(phone: &centraid_core::Handle, hash: &str) -> wire::RestoreStateResponse {
    let wire::response::Kind::RestoreState(state) = ask(
        phone,
        wire::request::Kind::RestoreState(wire::RestoreStateRequest {
            content_hashes: vec![hex::decode(hash).expect("hex")],
        }),
    ) else {
        panic!("a restore state answers");
    };
    state
}

#[test]
fn a_missing_store_file_still_opens_from_the_library() {
    use centraid_media::sealed::PlaintextHash;
    use centraid_vault::backup::state::{LocalBytes, LocalSource};
    use centraid_vault::bytes::{BlobStore, Located};

    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    let data = bytes_of("one photograph, two sources", 4096);
    let staged = stage(&phone, owned("image/jpeg", &data), &data);
    add_asset(&phone, &staged, "photo");
    let store = phone.bytes().expect("store");
    let hash = PlaintextHash::of(&data);
    let id = &staged.content_hash;
    let ledger = state(phone.path());
    let fetch = || {
        let wire::response::Kind::FetchOriginal(answer) = ask(
            &phone,
            wire::request::Kind::FetchOriginal(wire::FetchOriginalRequest {
                paint_marks: false,
                content_hash: hash.as_bytes().to_vec(),
            }),
        ) else {
            panic!("an original answers");
        };
        answer
    };
    for reference in ["first", "second"] {
        ledger
            .put_local(&LocalBytes {
                hash,
                source: LocalSource::Os,
                os_ref: Some(reference.to_owned()),
                edited: false,
            })
            .expect("library reference");
    }
    let path = store.path_of(id).expect("lookup").expect("file");
    assert_eq!(
        store.locate(id).expect("location"),
        Located::Store(path.clone())
    );
    assert_eq!(PathBuf::from(fetch().path), path);
    std::fs::remove_file(path).expect("the store copy goes");
    for reference in ["second", "first"] {
        assert_eq!(
            store.locate(id).expect("location"),
            Located::OsLibrary(reference.to_owned())
        );
        let held = fetch();
        assert_eq!(held.outcome, wire::FetchOutcome::AlreadyHeld as i32);
        assert!(held.path.is_empty());
        assert!(
            ledger
                .forget_local_ref(&hash, LocalSource::Os, Some(reference))
                .expect("release")
        );
    }
    assert_eq!(store.locate(id).expect("location"), Located::Nowhere);
    assert_eq!(fetch().outcome, wire::FetchOutcome::NotInBackup as i32);
    let imported = stage(&phone, library("image/jpeg", "new", &data, false), &data);
    assert!(!imported.already_held);
}

#[test]
fn a_ledger_read_error_is_not_a_missing_original() {
    use centraid_media::sealed::PlaintextHash;
    use centraid_vault::bytes::{BlobError, BlobStore, Located};

    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    let store = phone.bytes().expect("store");
    let fetch = |content_hash| {
        try_ask(
            &phone,
            wire::request::Kind::FetchOriginal(wire::FetchOriginalRequest {
                paint_marks: false,
                content_hash,
            }),
        )
    };
    assert!(matches!(store.locate("bad"), Err(BlobError::InvalidId(_))));
    assert_eq!(
        fetch(vec![0; 31]).expect_err("invalid hash").code(),
        wire::ErrorCode::InvalidRequest
    );

    let data = bytes_of("no longer in the store", 2048);
    let photo = stage(&phone, owned("image/jpeg", &data), &data);
    add_asset(&phone, &photo, "photo");
    let hash = PlaintextHash::of(&data);
    let id = hash.to_hex();
    assert!(store.remove(&id).expect("evict the store copy"));
    assert_eq!(store.locate(&id).expect("lookup"), Located::Nowhere);
    let ledger = state(phone.path());
    let db = rusqlite::Connection::open(ledger.path()).expect("ledger");
    db.execute_batch("ALTER TABLE blob_state RENAME TO blocked_blob_state")
        .expect("interrupt the lookup");
    assert!(matches!(store.locate(&id), Err(BlobError::Io { .. })));
    let error = fetch(hash.as_bytes().to_vec()).expect_err("the ledger could not be read");
    assert_eq!(error.code(), wire::ErrorCode::Internal, "{error}");
    db.execute_batch("ALTER TABLE blocked_blob_state RENAME TO blob_state")
        .expect("repair the ledger");
    assert_eq!(store.locate(&id).expect("lookup"), Located::Nowhere);
    let wire::response::Kind::FetchOriginal(answer) =
        fetch(hash.as_bytes().to_vec()).expect("fetch")
    else {
        panic!("an original answers");
    };
    assert_eq!(answer.outcome, wire::FetchOutcome::NotInBackup as i32);
}

#[test]
fn a_new_photo_during_a_restore_is_not_an_original_still_owed() {
    let home = gateway();
    let first = tempfile::tempdir().expect("first phone");
    let old = phone(first.path());
    pair(&old, &home);
    let old_data = bytes_of("original", 8_000);
    let pending = stage(&old, owned("image/jpeg", &old_data), &old_data);
    add_asset(&old, &pending, "photo");
    drain(&old, at_home());
    old.close();

    let fresh = tempfile::tempdir().expect("replacement phone");
    let path = PathBuf::from(&restore(fresh.path(), &home).vaults[0].path);
    let phone = reopen(&path);
    let data = bytes_of("local", 4_000);
    let local = stage(&phone, owned("image/jpeg", &data), &data);
    add_asset(&phone, &local, "photo");
    phone.close();

    let phone = reopen(&path);
    let reply = restore_state(&phone, &local.content_hash);
    let progress = reply.progress.expect("one original still owed");
    assert!(reply.not_back.is_empty(), "{progress:?}");
    assert_eq!((progress.originals_total, progress.originals_back), (2, 1));
    assert_eq!(
        restore_state(&phone, &pending.content_hash).not_back,
        [hex::decode(&pending.content_hash).expect("hex")]
    );
}

#[cfg(unix)]
#[test]
fn restore_stops_at_the_first_original_that_does_not_fit() {
    use std::sync::Arc;

    use centraid_vault::bytes::BlobStore;
    use centraid_vault::clock::{FixedClock, SeededIds};

    let home = gateway();
    let source = tempfile::tempdir().expect("source phone");
    let clock = Arc::new(FixedClock::at(1_760_000_000_000));
    let old = phone_with(source.path(), |config| {
        config.with_clock(clock.clone(), Arc::new(SeededIds::new("restore-space")))
    });
    pair(&old, &home);
    let older = bytes_of("older", 80_000);
    let large = stage(&old, owned("image/jpeg", &older), &older);
    add_asset(&old, &large, "photo");
    clock.advance_days(1);
    let newer = bytes_of("newer", 40_000);
    let small = stage(&old, owned("image/jpeg", &newer), &newer);
    add_asset(&old, &small, "photo");
    let preview = bytes_of("thumbnail", 4_000);
    let thumb = stage(&old, thumb_of(&small, &preview), &preview);
    drain(&old, at_home());
    old.close();

    let fresh = tempfile::tempdir().expect("replacement phone");
    let path = PathBuf::from(&restore(fresh.path(), &home).vaults[0].path);
    for (free, originals) in [(4_000, 0), (40_000, 1)] {
        let restored = reopen(&path);
        restored.pretend_free_bytes(Some(free));
        let pass = drain(&restored, at_home());
        let restoring = status(&restored).restoring;
        assert!(
            pass.restore_waiting && !pass.restore_more,
            "free: {free}, progress: {restoring:?}"
        );
        let progress = restoring.expect("originals pending");
        assert!(progress.needs_space);
        assert_eq!(progress.previews_back, 1);
        assert_eq!(progress.originals_back, originals);
        assert!(
            !restored
                .bytes()
                .expect("store")
                .has(&large.content_hash)
                .expect("lookup")
        );
        restored.close();
    }
    let restored = reopen(&path);
    drain(&restored, at_home());
    assert!(status(&restored).restoring.is_none());
    for (item, expected) in [(thumb, preview), (small, newer), (large, older)] {
        let landed = restored
            .bytes()
            .expect("store")
            .path_of(&item.content_hash)
            .expect("lookup")
            .expect("restored");
        assert_eq!(std::fs::read(landed).expect("bytes"), expected);
    }
}

#[cfg(unix)]
#[test]
fn restore_space_counts_only_the_missing_bytes_and_retries_after_space_returns() {
    use centraid_media::sealed::CHUNK_BYTES;
    use centraid_vault::bytes::BlobStore;

    let home = gateway();
    let old_dir = tempfile::tempdir().expect("old phone");
    let old = phone(old_dir.path());
    pair(&old, &home);
    let video = bytes_of("large restored file", CHUNK_BYTES + 64_000);
    let staged = stage(&old, owned("video/mp4", &video), &video);
    add_asset(&old, &staged, "video");
    drain(&old, at_home());

    let fresh = tempfile::tempdir().expect("replacement phone");
    let path = PathBuf::from(&restore(fresh.path(), &home).vaults[0].path);
    let restored = reopen(&path);
    let hash = &staged.content_hash;
    let partial = path.with_extension("bytes").join("recovery").join(hash);
    let space = || {
        let progress = status(&restored).restoring.expect("restore is pending");
        assert_eq!(progress.originals_back, 0);
        assert_eq!(restore_state(&restored, hash).progress, Some(progress));
        progress.needs_space
    };
    restored.pretend_free_bytes(Some(64_000));
    assert!(space());
    let pass = drain(&restored, at_home());
    assert!(pass.restore_waiting && !pass.restore_more);
    assert!(!partial.exists());
    std::fs::create_dir_all(partial.parent().expect("recovery directory")).expect("directory");
    std::fs::write(&partial, &video[..CHUNK_BYTES]).expect("interrupted first chunk");
    assert!(!space());
    restored.pretend_free_bytes(Some(63_999));
    assert!(space());
    assert!(drain(&restored, at_home()).restore_waiting);
    assert_eq!(
        std::fs::read(&partial).expect("resume retained"),
        &video[..CHUNK_BYTES]
    );

    restored.pretend_free_bytes(None);
    assert!(!space());
    drain(&restored, at_home());
    assert!(status(&restored).restoring.is_none());
    let landed = restored
        .bytes()
        .expect("content")
        .path_of(hash)
        .expect("lookup")
        .expect("restored");
    assert_eq!(std::fs::read(landed).expect("restored original"), video);
}

#[test]
fn an_original_that_no_copy_exists_of_does_not_keep_a_backup_unfinished_until_it_turns_up() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    let kept = bytes_of("a photograph that was backed up", 90_000);
    let kept_handle = stage(&old, owned("image/heic", &kept), &kept);
    add_asset(&old, &kept_handle, "photo");
    let clip = bytes_of("a video that never was", 120_000);
    let clip_handle = stage(&old, owned("video/quicktime", &clip), &clip);
    add_asset(&old, &clip_handle, "video");
    let store = centraid_blobs::ByteStore::open(old.path().with_extension("bytes")).expect("opens");
    assert!(
        store
            .remove(
                centraid_blobs::ContentHash::parse_hex(&clip_handle.content_hash).expect("hash")
            )
            .expect("removes")
    );
    drain(&old, at_home());

    let new_dir = tempfile::tempdir().expect("a directory");
    let path = PathBuf::from(&restore(new_dir.path(), &gateway).vaults[0].path);
    let phone = reopen(&path);
    let before = status(&phone);
    assert_eq!(before.absent_videos, 0, "the gateway was not asked yet");
    assert!(before.content_confirmed < before.content_total);
    assert_eq!(
        restore_state(&phone, &clip_handle.content_hash).absent,
        Vec::<Vec<u8>>::new()
    );

    drain(&phone, at_home());
    let after = drain(&phone, at_home());
    assert_eq!(after.stopped, wire::DrainStop::Empty as i32, "{after:?}");
    let backed = status(&phone);
    assert_eq!(
        (
            backed.absent_photos,
            backed.absent_videos,
            backed.absent_files
        ),
        (0, 1, 0)
    );
    assert_eq!(backed.content_confirmed, backed.content_total);
    assert_eq!((backed.photos_held, backed.photos_total), (1, 1));
    assert_eq!(backed.pending_bytes, 0);
    assert!(backed.waiting.is_empty(), "{:?}", backed.waiting);
    assert!(backed.classes.iter().all(|class| class.backed_up));
    assert_eq!(backed.destinations[0].behind_files, 0);
    assert!(backed.restoring.is_none());
    assert_eq!(
        restore_state(&phone, &clip_handle.content_hash).absent,
        vec![hex::decode(&clip_handle.content_hash).expect("hex")]
    );
    assert_eq!(
        restore_state(&phone, &kept_handle.content_hash).absent,
        Vec::<Vec<u8>>::new()
    );

    stage(&phone, owned("video/quicktime", &clip), &clip);
    let found = status(&phone);
    assert_eq!(found.absent_videos, 0);
    assert_eq!((found.photos_held, found.photos_total), (1, 2));
    assert!(found.content_confirmed < found.content_total);
    drain(&phone, at_home());
    let whole = status(&phone);
    assert_eq!((whole.photos_held, whole.photos_total), (2, 2));
    assert_eq!(whole.absent_videos, 0);
    assert!(
        gateway
            .held(&vault_id())
            .contains(&centraid_media::sealed::Name::from_bytes(
                *chunk_of(&clip, 0, centraid_media::sealed::Class::Originals).as_bytes()
            ))
    );
}

#[test]
fn videos_left_out_of_a_backup_are_told_as_not_in_it_after_a_restore() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    let without_videos = || wire::DrainRequest {
        exclude_videos: true,
        ..at_home()
    };
    let small = bytes_of("a short video", 120_000);
    let long = bytes_of("a long one", centraid_media::sealed::CHUNK_BYTES + 9_000);
    let clips = [&small, &long].map(|clip| {
        let handle = stage(&old, owned("video/quicktime", clip), clip);
        add_asset(&old, &handle, "video");
        handle
    });
    drain(&old, without_videos());
    assert_eq!(status(&old).left_out_items, 2);

    let new_dir = tempfile::tempdir().expect("a directory");
    let path = PathBuf::from(&restore(new_dir.path(), &gateway).vaults[0].path);
    let phone = reopen(&path);
    state(&path).set_exclude_videos(true).expect("still off");
    let before = status(&phone);
    assert_eq!((before.left_out_items, before.absent_videos), (2, 0));
    drain(&phone, without_videos());
    let after = status(&phone);
    assert_eq!((after.left_out_items, after.absent_videos), (0, 2));
    assert_eq!(after.left_out_bytes, 0);
    assert_eq!(after.content_confirmed, after.content_total);
    assert_eq!(after.destinations[0].behind_files, 0);
    for clip in &clips {
        assert_eq!(
            restore_state(&phone, &clip.content_hash).absent,
            vec![hex::decode(&clip.content_hash).expect("hex")]
        );
    }

    stage(&phone, owned("video/quicktime", &small), &small);
    let found = status(&phone);
    assert_eq!((found.left_out_items, found.absent_videos), (1, 1));
}

#[test]
fn an_original_the_backup_turns_out_not_to_have_is_told_so_after_it_was_asked_for() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &gateway);
    let clip = bytes_of("a video that was left out", 60_000);
    let handle = stage(&phone, owned("video/quicktime", &clip), &clip);
    add_asset(&phone, &handle, "video");
    drain(
        &phone,
        wire::DrainRequest {
            exclude_videos: true,
            ..at_home()
        },
    );
    let store =
        centraid_blobs::ByteStore::open(phone.path().with_extension("bytes")).expect("opens");
    assert!(
        store
            .remove(centraid_blobs::ContentHash::parse_hex(&handle.content_hash).expect("hash"))
            .expect("removes")
    );
    let absent = || restore_state(&phone, &handle.content_hash).absent.len();
    let fetch = || {
        let wire::response::Kind::FetchOriginal(answer) = ask(
            &phone,
            wire::request::Kind::FetchOriginal(wire::FetchOriginalRequest {
                paint_marks: false,
                content_hash: hex::decode(&handle.content_hash).expect("hex"),
            }),
        ) else {
            panic!("a fetch answers");
        };
        answer.outcome()
    };
    gateway.cable().cut();
    assert_eq!(fetch(), wire::FetchOutcome::Unreachable);
    assert_eq!(absent(), 0, "nobody answered");
    gateway.cable().mend();
    assert_eq!(fetch(), wire::FetchOutcome::NotInBackup);
    assert_eq!(absent(), 1);
}

#[test]
fn an_original_is_not_called_missing_while_the_photo_library_is_unread_or_no_gateway_was_asked() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    let clip = bytes_of("a video only the library has", 60_000);
    let clip_handle = stage(&phone, owned("video/quicktime", &clip), &clip);
    add_asset(&phone, &clip_handle, "video");
    let store =
        centraid_blobs::ByteStore::open(phone.path().with_extension("bytes")).expect("opens");
    assert!(
        store
            .remove(
                centraid_blobs::ContentHash::parse_hex(&clip_handle.content_hash).expect("hash")
            )
            .expect("removes")
    );
    assert_eq!(status(&phone).absent_videos, 0, "no gateway is paired");
    pair(&phone, &gateway);
    let follow = |request: wire::FollowRequest| {
        let wire::response::Kind::Follow(answer) =
            ask(&phone, wire::request::Kind::Follow(request))
        else {
            panic!("a follow answers");
        };
        answer
    };
    follow(wire::FollowRequest {
        verb: wire::FollowVerb::Enrol as i32,
        system: "camera_roll".to_owned(),
        ..Default::default()
    });
    let library_ask = || loop {
        let event = phone
            .next_event(std::time::Duration::from_millis(100))
            .expect("an event")
            .expect("the library is asked for");
        if let Some(wire::event::Kind::Effect(effect)) = event.kind
            && matches!(effect.kind, Some(wire::shell_effect::Kind::StoreRead(_)))
        {
            return effect.effect_id;
        }
    };
    let page = |cursor: &str, complete: bool| {
        let landed = follow(wire::FollowRequest {
            verb: wire::FollowVerb::Pass as i32,
            system: "camera_roll".to_owned(),
            ask_id: library_ask(),
            grant: wire::FollowGrant::Granted as i32,
            input_json: json!({
                "origin": {"ref": "camera-roll", "label": "Photos", "cursor": cursor},
                "records": [],
                "metadata_only": true,
                "complete": complete
            })
            .to_string(),
            ..Default::default()
        });
        assert!(!landed.declined, "{}", landed.sentence);
    };
    page("half", false);
    drain(&phone, at_home());
    drain(&phone, at_home());
    let unread = status(&phone);
    assert_eq!(unread.absent_videos, 0, "the library was not read through");
    assert!(unread.content_confirmed < unread.content_total);
    page("done", true);
    let read = status(&phone);
    assert_eq!(read.absent_videos, 1);
    assert_eq!(read.content_confirmed, read.content_total);
}

/// **A VAULT WITH NO FILES, AND ONE WHOSE LAST PASS WAS CUT SHORT** (#1080,
/// R8). The records alone restore; and what a restore brings back is the
/// last head the gateway acknowledged, with the counts the gateway holds.
#[test]
fn a_records_only_vault_and_a_cut_short_pass_restore_what_was_acknowledged() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old_path = old_dir.path().join("vault.db");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    note(&old, "Records", "a vault of records and no files");
    drain(&old, at_home());
    let acknowledged = rows(&old_path);

    // A LATER PASS IS CUT SHORT: a photograph and a new note, half sent.
    let photo = bytes_of("a photograph the cut pass carried", 400_000);
    let staged = stage(&old, owned("image/heic", &photo), &photo);
    add_asset(&old, &staged, "photo");
    note(&old, "Unsent", "written before the cut");
    // The vault is a few ranges, so the cut falls inside the snapshot, before its head.
    gateway.cable().cut_after(4096);
    let cut = drain(&old, at_home());
    assert_eq!(cut.stopped, wire::DrainStop::Unreachable as i32, "{cut:?}");

    gateway.cable().mend();
    let new_dir = tempfile::tempdir().expect("a directory");
    let restored = restore(new_dir.path(), &gateway);
    let path = PathBuf::from(&restored.vaults[0].path);
    assert_eq!(rows(&path), acknowledged, "the last head acknowledged");
    let phone = reopen(&path);
    drain(&phone, quietly());
    let backed = status(&phone);
    assert_eq!(
        backed.content_confirmed, backed.content_total,
        "the restored phone counts what the gateway holds: {:?}",
        backed.waiting
    );
}

/// **A RESTORED PHONE'S RE-WALK IS TOLD WHICH DERIVATIVES THE VAULT ALREADY
/// HOLDS** (#1080, the simulator run). The walk streams every library item
/// again, and finds `already_held` false — the original is the gateway's, not
/// the phone's — so it rendered and staged each photograph's thumbnail and
/// preview, which the restore had brought back with their rows. The stage
/// door now names the tiers the vault holds, rows and bytes both, so the shell
/// renders only the rest. A derivative whose bytes did not come back is not
/// held: the shell renders it, and staging replaces the row.
#[test]
fn a_restored_phones_walk_is_told_which_derivatives_the_vault_already_holds() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    let photo = bytes_of("a library photograph, with its two derivatives", 120_000);
    let original = followed_library_photo(&old, "lib-derived", "image/heic", &photo);
    assert!(
        original.derivatives_held.is_empty(),
        "nothing is held for a photograph the vault has never seen: {original:?}"
    );
    let thumb = bytes_of("its thumbnail", 4_000);
    let thumb_handle = stage(&old, thumb_of(&original, &thumb), &thumb);
    let preview = bytes_of("its preview", 9_000);
    let preview_handle = stage(
        &old,
        wire::StageBegin {
            tier: "preview".to_owned(),
            ..thumb_of(&original, &preview)
        },
        &preview,
    );
    drain(&old, at_home());

    let new_dir = tempfile::tempdir().expect("a directory");
    let path = PathBuf::from(&restore(new_dir.path(), &gateway).vaults[0].path);
    let phone = reopen(&path);
    // R3 (12c): thumbnails arrive in the background pass, even when Manual keeps originals home.
    drain(
        &phone,
        wire::DrainRequest {
            rule: wire::TransferRule::Manual as i32,
            ..wire::DrainRequest::default()
        },
    );
    let walked = stage(
        &phone,
        library("image/heic", "lib-derived", &photo, false),
        &photo,
    );
    assert!(
        !walked.already_held,
        "the original is the gateway's, not this phone's: {walked:?}"
    );
    assert_eq!(
        walked.derivatives_held,
        vec!["preview".to_owned(), "thumb".to_owned()],
        "the restore brought both back: {walked:?}"
    );

    // A DERIVATIVE WHOSE BYTES ARE NOT HERE IS NOT HELD, whatever its row says.
    let store = centraid_blobs::ByteStore::open(path.with_extension("bytes")).expect("opens");
    assert!(
        store
            .remove(
                centraid_blobs::ContentHash::parse_hex(&thumb_handle.content_hash).expect("a hash")
            )
            .expect("removes"),
        "the thumbnail was in the store"
    );
    let again = stage(
        &phone,
        library("image/heic", "lib-derived", &photo, false),
        &photo,
    );
    assert_eq!(
        again.derivatives_held,
        vec!["preview".to_owned()],
        "{again:?}"
    );
    assert_ne!(preview_handle.content_hash, thumb_handle.content_hash);
}

/// The three files that are a phone's backup ledger, removed: its record of
/// every gateway, its token and every acknowledgement.
fn lose_the_ledger(path: &std::path::Path) {
    let lost = centraid_vault::backup::state::DeviceState::path_for(path);
    for suffix in ["", "-wal", "-shm"] {
        let mut file = lost.clone().into_os_string();
        file.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(file));
    }
}

/// **A PHONE WITH NO RECORD OF THE GATEWAY, AND A COPY OLDER THAN THE HEAD,
/// TAKES NOTHING OVER** (#1080, the sweep's F4). The old phone was superseded
/// by a restore and lost its ledger as well, so nothing on it says it moved —
/// R-1080-C17 lets it claim. Its copy is older than the head the new phone
/// set, and a claim would put the vault back where it was and leave the new
/// phone's records out of the history. The claim first compares the head with
/// its own copy: the head was taken after the copy's last command and holds
/// commands the copy never ran, so the pairing is refused `MOVED`, nothing is
/// claimed, and the new phone goes on backing up.
#[test]
fn a_phone_with_no_record_of_the_gateway_and_an_older_copy_takes_nothing_over() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old_path = old_dir.path().join("vault.db");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    note(&old, "Before", "written before the move");
    drain(&old, at_home());
    let new_dir = tempfile::tempdir().expect("a directory");
    let (new, object) = moved_on(&gateway, new_dir.path());
    let writer = gateway.writer(&vault_id());
    let held = gateway.held(&vault_id());

    // THE OLD PHONE LOSES ITS LEDGER: nothing on it records the gateway, so
    // nothing tells it that another phone superseded it.
    drop(old);
    lose_the_ledger(&old_path);
    let old = reopen(&old_path);
    let refused = try_pair(&old, &gateway).expect_err("its copy is older than the head");
    assert_eq!(refused.code(), wire::ErrorCode::VaultMoved, "{refused}");
    assert_eq!(gateway.writer(&vault_id()), writer, "nothing was claimed");
    assert_eq!(gateway.held(&vault_id()), held, "no object moved");
    goes_on_writing(&new, &gateway, &object);

    // THE NEW PHONE'S RECORDS ARE WHAT A RESTORE BRINGS BACK, the newest note
    // included: the head never regressed.
    let restored_dir = tempfile::tempdir().expect("a directory");
    let restored = restore(restored_dir.path(), &gateway);
    let restored_rows = rows(&PathBuf::from(&restored.vaults[0].path));
    let new_rows = rows(new.path());
    assert_eq!(
        restored_rows, new_rows,
        "the newer phone's vault, row for row"
    );
}

/// **A COPY THAT RAN COMMANDS AFTER THE HEAD WAS TAKEN STILL TAKES ITS VAULT
/// OVER** (#1080, the sweep's F4, the other side of the comparison). The
/// head's `taken_at_ms` is the cheap gate: a phone whose last command ran
/// after it is not behind it, so a lost ledger costs the vault's own phone
/// nothing — and, with the head equal to its copy (the case above this one
/// in the file), the manifest's receipts say the same.
#[test]
fn a_copy_that_ran_commands_after_the_head_still_takes_its_vault_over() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let path = dir.path().join("vault.db");
    let phone = phone(dir.path());
    pair(&phone, &gateway);
    note(&phone, "Before", "written before the last snapshot");
    drain(&phone, at_home());
    note(&phone, "After", "written after the last snapshot");
    drop(phone);
    lose_the_ledger(&path);

    let phone = reopen(&path);
    pair(&phone, &gateway);
    assert_eq!(gateway.writer(&vault_id()).0, 2, "it claimed the vault");
    let next = drain(&phone, at_home());
    assert!(next.acked_at_ms.is_some(), "it backs up: {next:?}");
    let restored_dir = tempfile::tempdir().expect("a directory");
    let restored = restore(restored_dir.path(), &gateway);
    assert_eq!(
        rows(&PathBuf::from(&restored.vaults[0].path)),
        rows(&path),
        "the head is its vault, row for row, the note written last included"
    );
}

/// **THE SAME PHONE REPLACES ITS OLDER COPY AND IS NEVER FROZEN** (#1173, item
/// 22). A phone that holds an older copy of a vault the gateway has a newer head
/// for restores it: the head is laid down over the copy, the vault is claimed,
/// and the copy gives way. The "moved to your other phone" freeze is for a real
/// move to a phone that is not this one, so this phone backs up afterwards.
#[test]
fn restoring_onto_a_phone_that_holds_an_older_copy_replaces_it_and_freezes_nothing() {
    let _guard = backup_memory_lock();
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    note(&old, "Before", "written before the copy");
    drain(&old, at_home());

    // The phone restores once and holds the copy.
    let here = tempfile::tempdir().expect("a directory");
    let first = restore(here.path(), &gateway);
    let held = PathBuf::from(&first.vaults[0].path);
    let backup = tempfile::tempdir().expect("a directory");
    let older = backup.path().join("vault.db");
    std::fs::copy(&held, &older).expect("the copy");
    let older_ledger = centraid_vault::backup::state::DeviceState::path_for(&older);
    std::fs::copy(
        centraid_vault::backup::state::DeviceState::path_for(&held),
        &older_ledger,
    )
    .expect("the ledger");

    // It goes on, writes and backs up: the gateway holds a newer head.
    let phone_now = reopen(&held);
    note(&phone_now, "After", "written after the copy");
    assert!(drain(&phone_now, at_home()).acked_at_ms.is_some());
    let newer_rows = rows(&held);
    drop(phone_now);

    // The older copy comes back over the newer file, as a restored device
    // backup would put it there.
    for suffix in ["", "-wal", "-shm"] {
        let mut gone = held.clone().into_os_string();
        gone.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(gone));
    }
    std::fs::copy(&older, &held).expect("the older copy is back");
    std::fs::copy(
        &older_ledger,
        centraid_vault::backup::state::DeviceState::path_for(&held),
    )
    .expect("its ledger");
    assert_ne!(rows(&held), newer_rows, "the held copy is the older one");

    let again = restore(here.path(), &gateway);
    assert_eq!(
        again.vaults.len(),
        1,
        "the held vault is restored: {again:?}"
    );
    assert_eq!(PathBuf::from(&again.vaults[0].path), held);
    assert_eq!(rows(&held), newer_rows, "the older copy was replaced");
    let phone_after = reopen(&held);
    assert!(
        !status(&phone_after).frozen,
        "the same phone is not told it moved"
    );
    note(&phone_after, "Later", "written after the replacement");
    let next = drain(&phone_after, at_home());
    assert!(next.acked_at_ms.is_some(), "it backs up: {next:?}");
}

/// **A COPY THAT RAN WRITES ITS BACKUP LACKS IS NOT REPLACED** (#1173, item 22). The ruling
/// replaces an OLDER copy; one this phone has written to since its last backup is the newer, and a
/// restore over it would lose those writes. It is left as it is and answered as unclaimed, and the
/// gateway's writer is not moved.
#[test]
fn restoring_onto_a_phone_whose_copy_is_newer_than_the_backup_leaves_that_copy_alone() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    note(&old, "Before", "written before");
    drain(&old, at_home());

    let here = tempfile::tempdir().expect("a directory");
    let first = restore(here.path(), &gateway);
    let held = PathBuf::from(&first.vaults[0].path);
    let epoch = gateway.writer(&vault_id()).0;

    // The phone writes and does not back up.
    let phone_now = reopen(&held);
    note(&phone_now, "Unbacked", "written since the last backup");
    drop(phone_now);
    let with_the_note = rows(&held);

    let again = restore(here.path(), &gateway);
    assert!(again.vaults.is_empty(), "nothing was replaced: {again:?}");
    assert_eq!(again.unclaimed.len(), 1, "{again:?}");
    assert_eq!(
        again.unclaimed[0].reason, "this phone has changes outside this backup",
        "{again:?}"
    );
    assert_eq!(rows(&held), with_the_note, "the copy kept its writes");
    assert_eq!(gateway.writer(&vault_id()).0, epoch, "no claim was made");
}

fn mentions(path: &std::path::Path, text: &str) -> bool {
    rows(path)
        .values()
        .any(|table| table.iter().any(|row| row.contains(text)))
}

/// **A NEWEST BACKUP THAT WILL NOT OPEN IS NOT THE END; AN OLDER ONE IS OFFERED, NEVER TAKEN
/// SILENTLY** (#1188, B5, NB4). The first restore claims nothing and says what it found; the
/// second, after the member's yes, restores the older backup and the gateway's head follows it;
/// and with every backup damaged the restore says so and moves nothing.
#[test]
fn an_older_backup_is_offered_when_the_newest_will_not_open() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old_path = old_dir.path().join("vault.db");
    // THE VAULT'S CLOCK IS HELD, so the two backups fall on different days and the history
    // keeps both.
    let clock = std::sync::Arc::new(centraid_vault::clock::FixedClock::frozen());
    let old = {
        let clock = std::sync::Arc::clone(&clock);
        phone_with(old_dir.path(), move |config| {
            config.with_clock(
                clock.clone(),
                std::sync::Arc::new(centraid_vault::clock::ClockIds::new(Box::new(clock))),
            )
        })
    };
    let id = pair(&old, &gateway)
        .destination
        .expect("a destination")
        .gateway_id;
    note(&old, "First", "kept in the older backup");
    drain(&old, at_home());
    let older = head_of(&old_path, &id);
    clock.advance_days(2);
    note(&old, "Second", "only in the newest backup");
    drain(&old, at_home());
    let newest = head_of(&old_path, &id);
    assert_ne!(older, newest, "two backups");

    let slice_of = |name: centraid_media::sealed::Name| {
        gateway
            .spawned
            .object_slice(
                &vault_id(),
                &centraid_gateway::rules::ids::Name::from_bytes(*name.as_bytes()),
            )
            .expect("object in pack")
    };
    let (newest_file, newest_off, newest_size) = slice_of(newest);
    let sound = std::fs::read(&newest_file).expect("reads");
    Damage::Flip.apply(&newest_file, newest_off, newest_size);

    // THE OFFER: nothing restored, nothing claimed, nothing laid down.
    let asked = tempfile::tempdir().expect("a directory");
    let offered = restore(asked.path(), &gateway);
    assert!(offered.vaults.is_empty(), "{offered:?}");
    assert_eq!(offered.older_offers.len(), 1, "{offered:?}");
    let offer = &offered.older_offers[0];
    assert!(
        offer.offered_taken_at_ms < offer.newest_taken_at_ms,
        "{offer:?}"
    );
    assert_eq!(offer.device, gateway.spawned.shared().label());
    assert!(published_vaults(asked.path()).is_empty());
    assert_eq!(gateway.writer(&vault_id()), (1, Some(newest)), "no claim");

    // THE MEMBER SAYS YES.
    let took = try_ask(
        &shelf(asked.path()),
        wire::request::Kind::Restore(wire::RestoreRequest {
            phrase: WORDS.to_owned(),
            payload: gateway.payload(),
            use_older: true,
            confirm_unproven: true,
            ..wire::RestoreRequest::default()
        }),
    )
    .expect("restores");
    let wire::response::Kind::Restore(took) = took else {
        panic!("a restore answers as a restore");
    };
    assert_eq!(took.vaults.len(), 1, "{took:?}");
    assert!(took.older_offers.is_empty());
    let path = PathBuf::from(&took.vaults[0].path);
    assert!(mentions(&path, "First"));
    assert!(
        !mentions(&path, "Second"),
        "the older backup has no later note"
    );
    assert_eq!(
        gateway.writer(&vault_id()),
        (2, Some(older)),
        "the head follows the backup that was restored"
    );

    // WITH EVERY BACKUP DAMAGED THERE IS NOTHING TO OFFER.
    std::fs::write(&newest_file, sound).expect("mends");
    let (newest_file, newest_off, newest_size) = slice_of(newest);
    Damage::Flip.apply(&newest_file, newest_off, newest_size);
    let (older_file, older_off, older_size) = slice_of(older);
    Damage::Flip.apply(&older_file, older_off, older_size);
    let none = tempfile::tempdir().expect("a directory");
    let refused = try_restore(none.path(), &gateway.payload()).expect_err("nothing opens");
    assert_eq!(
        refused.code(),
        wire::ErrorCode::BackupUnreadable,
        "{refused}"
    );
    assert!(published_vaults(none.path()).is_empty());
}

/// Where a restore laid a vault down, by the file it keeps until the claim is adopted.
fn laid_down(dir: &std::path::Path) -> Option<PathBuf> {
    fn walk(dir: &std::path::Path) -> Option<PathBuf> {
        for entry in std::fs::read_dir(dir).ok()? {
            let path = entry.ok()?.path();
            if path.is_dir() {
                if let Some(found) = walk(&path) {
                    return Some(found);
                }
            } else if path
                .file_name()
                .is_some_and(|name| name == "vault.db.restoring")
            {
                return Some(path);
            }
        }
        None
    }
    walk(dir)
}

/// **A CLAIM THAT LANDED IS NEVER FORGOTTEN** (#1188, item 7). The gateway moved the writer to
/// this phone and froze the old one; adopting the vault then failed (here the ledger cannot be
/// written). The checked file stays, the answer names the vault as claimed and unfinished
/// (never "unclaimed" with the file deleted), and restoring again finishes it.
#[test]
fn a_claim_that_landed_is_never_forgotten_when_adopting_fails() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old_path = old_dir.path().join("vault.db");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    note(&old, "Before", "written before the phone was lost");
    drain(&old, at_home());

    let new_dir = tempfile::tempdir().expect("a directory");
    let runtime = runtime();
    let request = prepared_request(new_dir.path(), &gateway, &runtime);
    let mut broken = None;
    let first = centraid_core::phone::restore::run_hooked(
        &new_dir.path().join("custody.db"),
        &request,
        runtime.handle(),
        &mut |_| {},
        &mut |_| {
            // THE CLAIM LANDED; the restored ledger's place is taken by a directory, so adopting fails.
            let file = laid_down(new_dir.path()).expect("the checked file is laid down");
            let ledger = centraid_vault::backup::state::DeviceState::path_for(&file);
            for suffix in ["", "-wal", "-shm"] {
                let mut part = ledger.clone().into_os_string();
                part.push(suffix);
                let _ = std::fs::remove_file(PathBuf::from(part));
            }
            std::fs::create_dir_all(&ledger).expect("a directory where the ledger goes");
            broken = Some(ledger);
        },
    )
    .expect("a claim that landed is answered, not refused");
    assert!(first.vaults.is_empty(), "{first:?}");
    assert_eq!(first.unclaimed.len(), 1, "{first:?}");
    assert!(
        first.unclaimed[0].claimed,
        "the claim landed, and the answer says so: {first:?}"
    );
    assert_eq!(gateway.writer(&vault_id()).0, 2, "the claim landed");
    let kept = laid_down(new_dir.path()).expect("the checked file was not forgotten");
    assert!(
        !kept.with_file_name("vault.db").exists(),
        "nothing reads as held yet"
    );
    let refused = try_drain(&old, quietly()).expect_err("the old phone is frozen");
    assert_eq!(refused.code(), wire::ErrorCode::VaultMoved, "{refused}");

    // THE MEMBER RESTORES AGAIN, naming the vault, and it is finished.
    std::fs::remove_dir_all(broken.expect("the hook ran")).expect("the way is clear");
    let again = centraid_core::phone::restore::run_hooked(
        &new_dir.path().join("custody.db"),
        &wire::RestoreRequest {
            indices: first.unclaimed.iter().map(|vault| vault.index).collect(),
            ..request.clone()
        },
        runtime.handle(),
        &mut |_| {},
        &mut |_| {},
    )
    .expect("restores again");
    assert_eq!(again.vaults.len(), 1, "{again:?}");
    assert!(again.unclaimed.is_empty(), "{again:?}");
    assert_eq!(rows(&PathBuf::from(&again.vaults[0].path)), rows(&old_path));
}

/// **A SCAN HANDSHAKES ONCE, NOT ONCE PER INDEX** (#1188, item 17). A restore asks about the
/// vault's index and twenty more past it; every question was a new TCP and TLS connection.
#[test]
fn a_restore_scan_reuses_one_connection() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    note(&old, "Before", "written before the phone was lost");
    drain(&old, at_home());
    let before = gateway.cable().connections();

    let new_dir = tempfile::tempdir().expect("a directory");
    let restored = restore(new_dir.path(), &gateway);
    assert_eq!(restored.vaults.len(), 1, "{restored:?}");
    assert_eq!(
        restored.gap_scanned, 0,
        "single-vault v0 probes index 0 directly: {restored:?}"
    );
    let dialled = gateway.cable().connections() - before;
    assert!(dialled <= 3, "restore asked over {dialled} connections");
}

/// **RESTORE OPENS BEFORE THUMBNAILS AND RETRIES INTERRUPTED THUMBNAILS** (R3, 12c & 12d).
/// Restore returns as soon as records are in without waiting on thumbnails; a pass while the
/// gateway is offline keeps the restoring marker, and the next pass once the gateway is back
/// fetches every missing thumbnail and original and clears the marker.
#[test]
fn restore_opens_before_thumbnails_and_retries_interrupted_thumbnails() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    let mut thumbs = Vec::new();
    for index in 0..4 {
        let photo = bytes_of(&format!("retry photo {index}"), 40_000);
        let staged = stage(&old, owned("image/heic", &photo), &photo);
        let thumb = bytes_of(&format!("retry thumb {index}"), 4_000);
        add_asset(&old, &staged, "photo");
        let thumb_handle = stage(&old, thumb_of(&staged, &thumb), &thumb);
        thumbs.push((thumb_handle.content_hash, thumb));
    }
    drain(&old, at_home());

    let new_dir = tempfile::tempdir().expect("a directory");
    let restored = restore(new_dir.path(), &gateway);
    assert_eq!(restored.vaults.len(), 1, "{restored:?}");
    assert_eq!(restored.vaults[0].derivatives_total, 4, "{restored:?}");
    assert_eq!(
        restored.vaults[0].derivatives_landed, 0,
        "vault opens immediately without blocking on thumbnails"
    );
    let path = PathBuf::from(&restored.vaults[0].path);
    let bytes = centraid_blobs::ByteStore::open(path.with_extension("bytes")).expect("opens");
    for (hash, _) in &thumbs {
        assert!(
            bytes
                .read(centraid_blobs::ContentHash::parse_hex(hash).expect("hex"))
                .is_err(),
            "thumbnails have not been fetched before the vault opens"
        );
    }

    let phone = reopen(&path);
    // Pass 1 while offline: thumbnails are not fetched and the restoring marker stays.
    gateway.cable().cut();
    drain(&phone, at_home());
    let progress = status(&phone)
        .restoring
        .expect("interrupted thumbnails keep restoring active");
    assert_eq!(progress.previews_total, 4, "{progress:?}");
    assert_eq!(progress.previews_back, 0, "{progress:?}");

    // Pass 2 once back online: thumbnails are retried and complete, then originals land.
    gateway.cable().mend();
    drain(&phone, at_home());
    assert!(
        status(&phone).restoring.is_none(),
        "restoring clears once retried thumbnails and originals complete"
    );
    for (hash, thumb) in &thumbs {
        let held = bytes
            .read(centraid_blobs::ContentHash::parse_hex(hash).expect("hex"))
            .expect("thumbnail landed on retry");
        assert_eq!(&held, thumb);
    }
}

/// **RESTORED PREVIEWS TELL THE SCREENS** (#1301): previews that land after a restore queue a
/// `photo` change naming their photographs, so the Home tile redraws; a pass that lands nothing
/// queues none.
#[test]
fn previews_landing_after_a_restore_queue_a_photo_change() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    let photo = bytes_of("a video whose original is excluded", 40_000);
    let staged = stage(&old, owned("video/mp4", &photo), &photo);
    let thumb = bytes_of("its restored preview", 4_000);
    let asset = add_asset(&old, &staged, "video");
    stage(&old, thumb_of(&staged, &thumb), &thumb);
    drain(&old, at_home());

    let new_dir = tempfile::tempdir().expect("a directory");
    let path = PathBuf::from(&restore(new_dir.path(), &gateway).vaults[0].path);
    let phone = reopen(&path);
    let photo_changes = |phone: &centraid_core::Handle| {
        let mut named = Vec::new();
        while let Some(event) = phone
            .next_event(std::time::Duration::ZERO)
            .expect("the event queue reads")
        {
            if let Some(wire::event::Kind::Change(change)) = event.kind
                && change.table == "photo"
            {
                for key in change.pk_set {
                    for value in key.values {
                        if let Some(wire::value::Kind::Text(id)) = value.kind {
                            named.push(id);
                        }
                    }
                }
            }
        }
        named
    };
    photo_changes(&phone);

    gateway.cable().cut();
    drain(&phone, at_home());
    assert!(
        photo_changes(&phone).is_empty(),
        "nothing landed, nothing queued"
    );

    gateway.cable().mend();
    let mut request = at_home();
    request.exclude_videos = true;
    drain(&phone, request);
    assert!(
        photo_changes(&phone).contains(&asset),
        "the landed preview's photograph is named"
    );
}

/// **EXCLUDED VIDEOS AND CONFIRMED-ABSENT ORIGINALS STILL CLEAR RESTORING** (12e).
/// When the member excludes videos and another original is absent from every paired gateway,
/// finishing the fetchable items clears the restoring marker rather than leaving "Restoring…"
/// stuck forever.
#[test]
fn excluded_videos_and_absent_originals_still_clear_restoring() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old = phone(old_dir.path());
    pair(&old, &gateway);

    let photo = bytes_of("fetchable photo", 50_000);
    let photo_handle = stage(&old, owned("video/mp4", &photo), &photo);
    add_asset(&old, &photo_handle, "photo");

    let video = bytes_of("excluded video", 60_000);
    let video_handle = stage(&old, owned("video/mp4", &video), &video);
    add_asset(&old, &video_handle, "video");

    let absent = bytes_of("absent photo", 45_000);
    let absent_handle = stage(&old, owned("image/heic", &absent), &absent);
    add_asset(&old, &absent_handle, "photo");
    drain(&old, at_home());

    // Delete the absent photo's chunk from the only paired gateway.
    gateway
        .spawned
        .lose(
            &vault_id(),
            &chunk_of(&absent, 0, centraid_media::sealed::Class::Originals),
        )
        .expect("removes absent original chunk");

    let new_dir = tempfile::tempdir().expect("a directory");
    let path = PathBuf::from(&restore(new_dir.path(), &gateway).vaults[0].path);
    let phone = reopen(&path);

    let mut request = at_home();
    request.exclude_videos = true;
    drain(&phone, request);

    assert!(
        status(&phone).restoring.is_none(),
        "restoring clears when only excluded videos and confirmed-absent originals remain"
    );
    let bytes = centraid_blobs::ByteStore::open(path.with_extension("bytes")).expect("opens");
    assert!(
        bytes
            .path_of(
                centraid_blobs::ContentHash::parse_hex(&photo_handle.content_hash).expect("hex")
            )
            .expect("checks")
            .is_some(),
        "fetchable photo landed"
    );
    assert!(
        bytes
            .path_of(
                centraid_blobs::ContentHash::parse_hex(&video_handle.content_hash).expect("hex")
            )
            .expect("checks")
            .is_none(),
        "excluded video was not fetched"
    );
}

/// **AN OFFLINE GATEWAY IS DIALLED AT MOST ONCE PER RESTORE FETCH PASS** (12g).
/// With many originals owed, an unreachable gateway is skipped for the rest of the pass after
/// the first `Unreachable` instead of being redialled for every entry.
#[test]
fn offline_gateway_is_dialled_at_most_once_during_restore_fetch() {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old = phone(old_dir.path());
    pair(&old, &gateway);
    for index in 0..12 {
        let photo = bytes_of(&format!("offline photo {index}"), 20_000);
        let staged = stage(&old, owned("image/heic", &photo), &photo);
        add_asset(&old, &staged, "photo");
    }
    drain(&old, at_home());

    let new_dir = tempfile::tempdir().expect("a directory");
    let path = PathBuf::from(&restore(new_dir.path(), &gateway).vaults[0].path);
    let phone = reopen(&path);

    gateway.cable().cut();
    let before = gateway.cable().connections();
    drain(&phone, at_home());
    let dialled = gateway.cable().connections() - before;

    assert!(
        status(&phone).restoring.is_some(),
        "restoring stays active while the gateway is offline"
    );
    // `reach` dials once (up to 4 attempts with client retries) and `bring_originals` dials
    // once (up to 4 attempts) before skipping the offline gateway for all remaining 11 entries.
    // Without 12g, 12 entries would make 12 * 4 = 48+ connections.
    assert!(
        dialled <= 8,
        "offline gateway was redialled for multiple entries: {dialled} connections for 12 originals"
    );
}

/// **A STALE SPLIT-BRAIN PHONE WITH A LATER WALL CLOCK CANNOT CLAIM OVER A HIGHER-WRITES HEAD**
/// (spec §6, #1212): Phone A pairs, writes 1 note, drains. Phone B restores, writes 5 notes at an
/// earlier wall clock, drains. Phone A loses its `state.db`, writes 1 note at a later timestamp
/// (so `own.last_write_ms >= head.taken_at_ms` while `own.writes < head.writes`), and pairs again.
/// `pair` must refuse with `VaultMoved`, and the gateway's head must remain Phone B's.
#[test]
fn split_brain_stale_vault_with_later_timestamp_cannot_claim_over_higher_writes_head() {
    let gateway = gateway();
    let clock_a = std::sync::Arc::new(centraid_vault::clock::FixedClock::frozen());
    let clock_b = std::sync::Arc::new(centraid_vault::clock::FixedClock::frozen());

    let a_dir = tempfile::tempdir().expect("a directory");
    let a_path = a_dir.path().join("vault.db");
    let a = phone_with(a_dir.path(), {
        let clock = std::sync::Arc::clone(&clock_a);
        move |config| {
            config.with_clock(
                clock.clone(),
                std::sync::Arc::new(centraid_vault::clock::ClockIds::new(Box::new(clock))),
            )
        }
    });
    pair(&a, &gateway);
    note(&a, "On A", "initial note before split");
    drain(&a, at_home());

    // Phone B restores onto a fresh vault and runs 5 writes at an earlier timestamp than A's
    // later clock, then backs up.
    let b_dir = tempfile::tempdir().expect("a directory");
    let b_path = PathBuf::from(&restore(b_dir.path(), &gateway).vaults[0].path);
    let b = centraid_core::Core::open(
        centraid_core::CoreConfig::new(&b_path)
            .with_seed(seed(), 0)
            .with_clock(
                clock_b.clone(),
                std::sync::Arc::new(centraid_vault::clock::ClockIds::new(Box::new(clock_b))),
            ),
    )
    .expect("reopens B");
    b.open_own_bytes(b_path.with_extension("bytes"))
        .expect("opens B bytes");
    hand_over_tokens(&b);
    for i in 0..5 {
        note(&b, &format!("On B {i}"), "newer phone writes");
    }
    assert!(drain(&b, at_home()).acked_at_ms.is_some());
    let writer_b = gateway.writer(&vault_id());
    assert_eq!(writer_b.0, 2);

    // Phone A loses its state.db, advances its vault clock far ahead of B's head, writes 1 note
    // (fewer total writes than B's head, but strictly newer `written_at`), and tries to pair.
    drop(a);
    lose_the_ledger(&a_path);
    clock_a.advance_days(10);
    let a = centraid_core::Core::open(
        centraid_core::CoreConfig::new(&a_path)
            .with_seed(seed(), 0)
            .with_clock(
                clock_a.clone(),
                std::sync::Arc::new(centraid_vault::clock::ClockIds::new(Box::new(clock_a))),
            ),
    )
    .expect("reopens A");
    a.open_own_bytes(a_path.with_extension("bytes"))
        .expect("opens A bytes");
    note(&a, "Split on A", "written at later clock with fewer writes");

    let refused = try_pair(&a, &gateway).expect_err("stale split-brain vault cannot take over");
    assert_eq!(refused.code(), wire::ErrorCode::VaultMoved, "{refused}");
    assert_eq!(
        gateway.writer(&vault_id()),
        writer_b,
        "gateway head and epoch remain Phone B's"
    );
}

#[test]
fn review_unreadable_root_on_first_request() {
    check_older_restore(true);
}

#[test]
fn review_older_ui_retry() {
    check_older_restore(false);
}

fn check_older_restore(damage_root: bool) {
    let gateway = gateway();
    let old_dir = tempfile::tempdir().expect("a directory");
    let old_path = old_dir.path().join("vault.db");
    let clock = std::sync::Arc::new(centraid_vault::clock::FixedClock::frozen());
    let old = {
        let clock = std::sync::Arc::clone(&clock);
        phone_with(old_dir.path(), move |config| {
            config.with_clock(
                clock.clone(),
                std::sync::Arc::new(centraid_vault::clock::ClockIds::new(Box::new(clock))),
            )
        })
    };
    let id = pair(&old, &gateway)
        .destination
        .expect("a destination")
        .gateway_id;
    note(&old, "First", "kept in the older backup");
    drain(&old, at_home());
    let older = head_of(&old_path, &id);
    clock.advance_days(2);
    note(&old, "Second", "only in the newest backup");
    drain(&old, at_home());
    let newest = head_of(&old_path, &id);
    assert_ne!(older, newest, "two backups");

    let slice_of = |name: centraid_media::sealed::Name| {
        gateway
            .spawned
            .object_slice(
                &vault_id(),
                &centraid_gateway::rules::ids::Name::from_bytes(*name.as_bytes()),
            )
            .expect("object in pack")
    };

    let damaged = if damage_root {
        newest
    } else {
        let ledger = state(&old_path);
        let read_ranges = |name| {
            let bytes = ledger.get_node(&name).unwrap().unwrap();
            let r = centraid_media::sealed::records_ref(&keys().backup, &name, &bytes)
                .unwrap()
                .try_into()
                .unwrap();
            let root = centraid_vault::backup::tree::root_of(&ledger, &r).unwrap();
            centraid_vault::backup::tree::ranges_of(&ledger, &root)
                .unwrap()
                .into_iter()
                .map(|r| r.name)
                .collect::<std::collections::BTreeSet<_>>()
        };

        *read_ranges(newest)
            .difference(&read_ranges(older))
            .next()
            .expect("range unique to newest")
    };
    let (file, offset, size) = slice_of(damaged);
    Damage::Flip.apply(&file, offset, size);
    let dest = tempfile::tempdir().expect("destination");
    let request = |use_older, confirm_unproven| {
        let wire::response::Kind::Restore(answer) = try_ask(
            &shelf(dest.path()),
            wire::request::Kind::Restore(wire::RestoreRequest {
                phrase: WORDS.to_owned(),
                payload: gateway.payload(),
                use_older,
                confirm_unproven,
                ..Default::default()
            }),
        )
        .expect("a healthy older checkpoint remains") else {
            panic!("restore response")
        };
        answer
    };
    let first = request(false, false);
    let offered = if first.unproven_newest.is_empty() {
        first
    } else {
        request(false, true)
    };
    assert_eq!(offered.older_offers.len(), 1, "{offered:?}");
    assert!(published_vaults(dest.path()).is_empty());
    assert_eq!(gateway.writer(&vault_id()), (1, Some(newest)));
    let took = request(true, false);
    assert_eq!(
        took.vaults.len(),
        1,
        "asked for newest confirmation again {} times",
        took.unproven_newest.len()
    );
    let path = PathBuf::from(&took.vaults[0].path);
    assert!(mentions(&path, "First"));
    assert!(!mentions(&path, "Second"));
    assert_eq!(gateway.writer(&vault_id()), (2, Some(older)));
}

#[test]
fn review_linear_history_is_not_a_fork() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("original phone");
    let old = phone(dir.path());
    let id = pair(&old, &gateway).destination.expect("paired").gateway_id;
    for n in 0..(centraid_vault::backup::tree::MAX_ANCESTORS + 3) {
        note(&old, &format!("Note {n}"), "one writer");
        drain(&old, at_home());
    }
    let dest = tempfile::tempdir().expect("replacement phone");
    let took = restore(dest.path(), &gateway);
    let path = PathBuf::from(&took.vaults[0].path);
    let pinned = state(&path).pinned_checkpoints(&id).expect("pins");
    assert!(
        pinned.is_empty(),
        "ordinary ancestors were pinned: {pinned:?}"
    );
}

#[test]
fn accepting_a_changed_older_offer_returns_the_new_offer_without_claiming() {
    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let clock = std::sync::Arc::new(centraid_vault::clock::FixedClock::frozen());
    let original = phone_with(dir.path(), |config| {
        config.with_clock(
            clock.clone(),
            std::sync::Arc::new(centraid_vault::clock::ClockIds::new(Box::new(
                clock.clone(),
            ))),
        )
    });
    let id = pair(&original, &home).destination.unwrap().gateway_id;
    let mut roots = Vec::new();
    for title in ["Oldest", "Middle", "Newest"] {
        note(&original, title, title);
        drain(&original, at_home());
        roots.push(head_of(original.path(), &id));
        clock.advance_days(2);
    }
    let damage = |name: centraid_media::sealed::Name| {
        let (file, offset, size) = home
            .spawned
            .object_slice(
                &vault_id(),
                &centraid_gateway::rules::ids::Name::from_bytes(*name.as_bytes()),
            )
            .unwrap();
        Damage::Flip.apply(&file, offset, size);
    };
    damage(roots[2]);
    let dest = tempfile::tempdir().unwrap();
    let offered = restore(dest.path(), &home);
    let accepted = offered.older_offers[0].consent.clone().unwrap();
    damage(roots[1]);
    let wire::response::Kind::Restore(next) = ask(
        &shelf(dest.path()),
        wire::request::Kind::Restore(wire::RestoreRequest {
            phrase: WORDS.to_owned(),
            payload: home.payload(),
            use_older: true,
            consents: vec![accepted.clone()],
            ..Default::default()
        }),
    ) else {
        panic!("restore response")
    };
    assert!(next.vaults.is_empty());
    assert_eq!(next.older_offers.len(), 1);
    let current = next.older_offers[0].consent.clone().unwrap();
    assert_ne!(current.selected_root, accepted.selected_root);
    assert_eq!(home.writer(&vault_id()), (1, Some(roots[2])));
    assert!(published_vaults(dest.path()).is_empty());
    let wire::response::Kind::Restore(took) = ask(
        &shelf(dest.path()),
        wire::request::Kind::Restore(wire::RestoreRequest {
            phrase: WORDS.to_owned(),
            payload: home.payload(),
            use_older: true,
            consents: vec![current],
            ..Default::default()
        }),
    ) else {
        panic!("restore response")
    };
    assert_eq!(took.vaults.len(), 1);
    assert!(mentions(&PathBuf::from(&took.vaults[0].path), "Oldest"));
    assert!(!mentions(&PathBuf::from(&took.vaults[0].path), "Middle"));
}

fn dir_bytes(dir: &std::path::Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).expect("lists") {
        let path = entry.expect("an entry").path();
        if path.is_dir() {
            found.extend(dir_bytes(&path));
        } else {
            found.push((path.clone(), std::fs::read(&path).expect("reads")));
        }
    }
    found.sort();
    found
}

/// The phone's files as they stand: its vault and index byte for byte, its ledger by the
/// gateway row it keeps (opening a ledger rewrites its pages and changes nothing it says), and
/// not what a restore's staging left beside them (`vault.db.*`).
fn assert_same_files(before: &[(PathBuf, Vec<u8>)], after: &[(PathBuf, Vec<u8>)], what: &str) {
    let kept = |files: &[(PathBuf, Vec<u8>)]| -> Vec<(String, Vec<u8>)> {
        files
            .iter()
            .filter(|(path, _)| {
                !path
                    .file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("vault.db."))
            })
            .map(|(path, bytes)| {
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                if name.contains("state.db") {
                    let ledger = state(&path.with_file_name("vault.db"));
                    let row = format!("{:?}", ledger.paired_gateway().expect("reads"));
                    (name, row.into_bytes())
                } else {
                    (name, bytes.clone())
                }
            })
            .collect()
    };
    let (was, now) = (kept(before), kept(after));
    assert_eq!(
        was.iter().map(|(name, _)| name).collect::<Vec<_>>(),
        now.iter().map(|(name, _)| name).collect::<Vec<_>>(),
        "{what}: the files differ"
    );
    for ((name, was), (_, now)) in was.iter().zip(&now) {
        assert!(was == now, "{what}: {name} changed");
    }
}

fn try_restore_replacing(
    dir: &std::path::Path,
    gateway: &Gateway,
    replace: Vec<wire::UnsentConsent>,
) -> centraid_core::Result<wire::RestoreResponse> {
    try_ask(
        &shelf(dir),
        wire::request::Kind::Restore(wire::RestoreRequest {
            phrase: WORDS.to_owned(),
            payload: gateway.payload(),
            confirm_unproven: true,
            replace_unsent: replace,
            ..wire::RestoreRequest::default()
        }),
    )
    .map(|kind| {
        let wire::response::Kind::Restore(restored) = kind else {
            panic!("a restore answers as a restore");
        };
        keep_restored(&restored);
        restored
    })
}

fn consent_of(answer: &wire::RestoreResponse) -> wire::UnsentConsent {
    answer.unsent_local[0].consent.clone().expect("a consent")
}

/// A phone `a_dir` holds, frozen because another phone restored after it, with `unsent` notes
/// written after its last backup. Answers its vault file and the phone that took over.
fn frozen_with_unsent(
    gateway: &Gateway,
    a_dir: &std::path::Path,
    b_dir: &std::path::Path,
    unsent: usize,
) -> (PathBuf, centraid_core::Handle) {
    let first_dir = tempfile::tempdir().expect("a directory");
    let first = phone(first_dir.path());
    pair(&first, gateway);
    note(&first, "Before", "written before the move");
    drain(&first, at_home());
    let a_path = PathBuf::from(&restore(a_dir, gateway).vaults[0].path);
    let a = reopen(&a_path);
    for index in 0..unsent {
        note(&a, &format!("Unsent {index}"), "never reached a backup");
    }
    let b = reopen(&PathBuf::from(&restore(b_dir, gateway).vaults[0].path));
    let refused = try_drain(&a, quietly()).expect_err("superseded");
    assert_eq!(refused.code(), wire::ErrorCode::VaultMoved, "{refused}");
    assert!(status(&a).frozen);
    a.close_file()
        .expect("finish the local files before taking their snapshot");
    drop(a);
    (a_path, b)
}

fn titles(path: &std::path::Path) -> Vec<String> {
    rows(path)
        .get("entity")
        .map(|rows| {
            rows.iter()
                .filter(|row| row.contains("Unsent"))
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// **A PHONE ANOTHER PHONE TOOK THE VAULT FROM ASKS BEFORE IT REPLACES ITS UNSENT CHANGES**
/// (#1301). Nothing is claimed and nothing on the phone changes: not one byte of its vault, its
/// ledger or its index.
#[test]
fn without_the_tap_a_frozen_phones_unsent_changes_are_asked_about_and_nothing_is_replaced() {
    let _guard = backup_memory_lock();
    let gateway = gateway();
    let a_dir = tempfile::tempdir().expect("a directory");
    let b_dir = tempfile::tempdir().expect("a directory");
    let (a_path, _b) = frozen_with_unsent(&gateway, a_dir.path(), b_dir.path(), 2);
    let before = dir_bytes(a_dir.path());
    let epoch = gateway.writer(&vault_id()).0;

    let answer = try_restore_replacing(a_dir.path(), &gateway, Vec::new()).expect("answers");
    assert!(answer.vaults.is_empty(), "{answer:?}");
    assert_eq!(answer.unsent_local.len(), 1, "{answer:?}");
    assert_eq!(answer.unsent_local[0].items, Some(2), "{answer:?}");
    assert_same_files(&before, &dir_bytes(a_dir.path()), "asking");
    assert_eq!(gateway.writer(&vault_id()).0, epoch, "nothing was claimed");
    assert_eq!(titles(&a_path).len(), 2);
    assert!(status(&reopen(&a_path)).frozen, "it stays read-only");
}

/// **ONLY THE TAP REPLACES, AND THE OTHER PHONE IS FROZEN BY IT** (#1301).
#[test]
fn replacing_anyway_takes_the_vault_over_and_freezes_the_other_phone() {
    let _guard = backup_memory_lock();
    let gateway = gateway();
    let a_dir = tempfile::tempdir().expect("a directory");
    let b_dir = tempfile::tempdir().expect("a directory");
    let (a_path, b) = frozen_with_unsent(&gateway, a_dir.path(), b_dir.path(), 1);
    let asked = try_restore_replacing(a_dir.path(), &gateway, Vec::new()).expect("answers");
    let consent = consent_of(&asked);

    let done = try_restore_replacing(a_dir.path(), &gateway, vec![consent]).expect("restores");
    assert_eq!(done.vaults.len(), 1, "{done:?}");
    assert!(titles(&a_path).is_empty(), "the unsent change is gone");
    let refused = try_drain(&b, quietly()).expect_err("the other phone moved");
    assert_eq!(refused.code(), wire::ErrorCode::VaultMoved, "{refused}");
    let taken = reopen(&a_path);
    assert!(!status(&taken).frozen);
    assert!(drain(&taken, at_home()).acked_at_ms.is_some());
    for entry in std::fs::read_dir(a_path.parent().expect("a directory")).expect("lists") {
        let name = entry.expect("an entry").file_name();
        let name = name.to_string_lossy();
        assert!(
            !name.contains("replaced") && !name.ends_with(".swap"),
            "{name} was left behind"
        );
    }
}

/// **THE PERMISSION IS FOR WHAT THE MEMBER WAS SHOWN** (#1301). A change made after the tap, or a
/// backup other than the one shown, voids it: the restore asks again and replaces nothing.
#[test]
fn a_permission_for_what_was_shown_is_void_once_the_phone_or_the_backup_differs() {
    let _guard = backup_memory_lock();
    let gateway = gateway();
    let a_dir = tempfile::tempdir().expect("a directory");
    let b_dir = tempfile::tempdir().expect("a directory");
    let (a_path, _b) = frozen_with_unsent(&gateway, a_dir.path(), b_dir.path(), 1);
    let consent = consent_of(&try_restore_replacing(a_dir.path(), &gateway, Vec::new()).unwrap());

    let mut other_backup = consent.clone();
    other_backup.incoming_root[0] ^= 1;
    let before = dir_bytes(a_dir.path());
    let again = try_restore_replacing(a_dir.path(), &gateway, vec![other_backup]).expect("answers");
    assert!(
        again.vaults.is_empty() && again.unsent_local.len() == 1,
        "{again:?}"
    );
    assert_same_files(&before, &dir_bytes(a_dir.path()), "another backup");

    let a = reopen(&a_path);
    a.with_vault(|vault| Ok(centraid_vault::testdoor::seed_backup_notes(vault, 1, 8)?))
        .expect("a write that got in");
    a.close_file()
        .expect("finish the local files before taking their snapshot");
    drop(a);
    let before = dir_bytes(a_dir.path());
    let again =
        try_restore_replacing(a_dir.path(), &gateway, vec![consent.clone()]).expect("answers");
    assert!(again.vaults.is_empty(), "{again:?}");
    assert_eq!(again.unsent_local.len(), 1, "{again:?}");
    assert!(
        again.unsent_local[0]
            .consent
            .as_ref()
            .expect("consent")
            .local_writes
            > consent.local_writes
    );
    assert_same_files(&before, &dir_bytes(a_dir.path()), "a changed phone");
}

/// **A PHONE THAT WAS NOT TOLD IT MOVED CANNOT BE REPLACED BY A PERMISSION** (#1301): every other
/// restore still keeps the copy and refuses, whatever the request carries.
#[test]
fn a_permission_is_ignored_by_a_phone_nothing_took_the_vault_from() {
    let _guard = backup_memory_lock();
    let gateway = gateway();
    let first_dir = tempfile::tempdir().expect("a directory");
    let first = phone(first_dir.path());
    pair(&first, &gateway);
    note(&first, "Before", "written before");
    drain(&first, at_home());
    let here = tempfile::tempdir().expect("a directory");
    let restored = restore(here.path(), &gateway);
    let held = PathBuf::from(&restored.vaults[0].path);
    let phone_now = reopen(&held);
    note(&phone_now, "Unsent", "written since the last backup");
    phone_now
        .close_file()
        .expect("finish the local files before taking their snapshot");
    drop(phone_now);
    let before = dir_bytes(here.path());
    let forged = wire::UnsentConsent {
        index: 0,
        vault_id: restored.vaults[0].vault_id.clone(),
        incoming_root: vec![0; 32],
        local_writes: 1,
    };
    let again = try_restore_replacing(here.path(), &gateway, vec![forged]).expect("answers");
    assert!(
        again.vaults.is_empty() && again.unsent_local.is_empty(),
        "{again:?}"
    );
    assert_eq!(again.unclaimed.len(), 1, "{again:?}");
    assert_same_files(
        &before,
        &dir_bytes(here.path()),
        "a phone nothing took the vault from",
    );
}

/// **A FAILURE AFTER THE TAP LEAVES THE OLD COPY, AND RESTORE AGAIN ASKS AND FINISHES** (#1301).
/// The claim landed, so the other phone is frozen too; this phone keeps its data, read-only. A
/// second restore does not inherit the permission.
#[test]
fn a_failure_after_the_tap_keeps_the_old_copy_and_restoring_again_asks_again() {
    let _guard = backup_memory_lock();
    let gateway = gateway();
    let a_dir = tempfile::tempdir().expect("a directory");
    let b_dir = tempfile::tempdir().expect("a directory");
    let (a_path, _b) = frozen_with_unsent(&gateway, a_dir.path(), b_dir.path(), 1);
    let consent = consent_of(&try_restore_replacing(a_dir.path(), &gateway, Vec::new()).unwrap());
    let before = dir_bytes(a_dir.path());
    let blocked = block_swap_journal(a_dir.path());

    let failed = try_restore_replacing(a_dir.path(), &gateway, vec![consent]).expect("answers");
    assert!(failed.vaults.is_empty(), "{failed:?}");
    assert!(
        failed
            .unclaimed
            .iter()
            .any(|vault| vault.claimed && vault.reason.contains("vault.db.swap.tmp")),
        "{failed:?}"
    );
    assert_eq!(gateway.writer(&vault_id()).0, 4, "the claim landed");
    std::fs::remove_dir(blocked).expect("unblock the journal");
    let after = dir_bytes(a_dir.path());
    assert_same_files(&before, &after, "after the failure");
    assert!(status(&reopen(&a_path)).frozen, "read-only, as it was");
    assert_eq!(titles(&a_path).len(), 1, "its data is intact");

    let second = try_restore_replacing(a_dir.path(), &gateway, Vec::new()).expect("answers");
    assert!(
        second.vaults.is_empty() && second.unsent_local.len() == 1,
        "{second:?}"
    );
    let consent = consent_of(&second);
    let finished = try_restore_replacing(a_dir.path(), &gateway, vec![consent]).expect("restores");
    assert_eq!(finished.vaults.len(), 1, "{finished:?}");
}

/// **A COUNT THE LEDGER CANNOT STAND BEHIND IS NOT SAID** (#1301): a ledger that lost which items
/// changed answers with no number.
#[test]
fn a_ledger_that_cannot_itemize_the_changes_gives_no_number() {
    let _guard = backup_memory_lock();
    let gateway = gateway();
    let a_dir = tempfile::tempdir().expect("a directory");
    let b_dir = tempfile::tempdir().expect("a directory");
    let (a_path, _b) = frozen_with_unsent(&gateway, a_dir.path(), b_dir.path(), 1);
    centraid_vault::testdoor::lose_backup_reconciliation(&state(&a_path))
        .expect("the ledger lost track");
    let answer = try_restore_replacing(a_dir.path(), &gateway, Vec::new()).expect("answers");
    assert_eq!(answer.unsent_local.len(), 1, "{answer:?}");
    assert_eq!(answer.unsent_local[0].items, None, "{answer:?}");
}
