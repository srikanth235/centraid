use crate::common;

use std::collections::BTreeSet;

use centraid_api_proto::core_v1 as wire;
use centraid_core::CoreError;
use centraid_media::sealed::{self, CHUNK_BYTES, Class, Name};

use common::*;

/// The sealed names of `plaintext`'s chunks as class `class`, under the test keys.
fn names_of(class: Class, plaintext: &[u8]) -> Vec<Name> {
    plaintext
        .chunks(CHUNK_BYTES)
        .map(|chunk| sealed::name_of(&keys().backup, class, chunk))
        .collect()
}

/// A `photo.add` of an owned original of `size` bytes, labelled `label`.
fn owned_photo(phone: &centraid_core::Handle, label: &str, size: usize) -> Vec<u8> {
    let bytes = bytes_of(label, size);
    let staged = stage(phone, owned("image/heic", &bytes), &bytes);
    add_asset(phone, &staged, "photo");
    bytes
}

/// What the gateway committed, by name: each object once.
fn committed(gateway: &Gateway) -> usize {
    gateway.spawned.commit_order().len()
}

#[test]
fn two_vaults_restore_in_reverse_order_and_revoking_one_leaves_the_other_writable() {
    use centraid_core::rooms::RoomCtx as _;
    use centraid_core::{Core, CoreConfig};
    use centraid_identity::RecoveryPhrase;
    use centraid_vault::commands::locker::field_id_of;
    use serde_json::json;

    let gateway = gateway();
    let old = tempfile::tempdir().expect("two phones");
    let new = tempfile::tempdir().expect("replacements");
    let people = [
        RecoveryPhrase::generate().expect("first test vault"),
        RecoveryPhrase::generate().expect("second test vault"),
    ];
    let mut expected = Vec::new();
    for (n, person) in people.iter().enumerate() {
        let dir = old.path().join(n.to_string());
        let h = phone_with(&dir, |config| config.with_seed(person.seed(), 0));
        pair(&h, &gateway);
        let make = |name, input| command(&h, name, &input, name)["id"].clone();
        let note = make(
            "note.add",
            json!({"title":"Weekend","body":format!("List {n}")}),
        );
        let contact = make("person.add", json!({"title":"Neighbour"}));
        command(
            &h,
            "person.add_relationship",
            &json!({"id":contact,"name":"Pat","kind":"mother"}),
            "parent",
        );
        make("task.add", json!({"title":"Pack","due":"2027-02-01"}));
        let mint = || h.with_vault(|vault| Ok(vault.ids().next())).unwrap();
        let account = make(
            "account.add",
            json!({"title":"Travel","type":"checking","currency":"USD"}),
        );
        make(
            "goal.add",
            json!({"id":mint(),"account_id":account,"title":"Trip",
                "target": "100.00","currency":"USD","starting": "35.00"}),
        );
        let repeat = mint();
        make(
            "transaction.add_repeat",
            json!({"id":repeat,"account_id":account,"term":{
                "starts_on":"2026-12-01","rrule":"FREQ=MONTHLY","mode":"ask",
                "payment":{"title":"Rent","amount": "12.00", "flow": "out"}
            }}),
        );
        make(
            "transaction.respond_repeat",
            json!({"id":repeat,"expected_rev":1,"day":"2026-12-01","decision":"skip"}),
        );
        make(
            "medicine.add",
            json!({"id":mint(),"title":"Sample","plan":{
                "dose":"one","starts_on":"2026-01-01","times":["08:00"],"rule":"FREQ=DAILY"
            }}),
        );
        let widget = make(
            "vault.add_item",
            json!({"title":"Trip","recipe":{
                "size":"small","layout":"single","look":"own","parts":[{"source":"note","item_id":note}]
            }}),
        );
        let request = wire::MemberWidgetRequest {
            owner_vault_id: h.device_vault_id(),
            time_zone: "UTC".into(),
            platform: "ios".into(),
            operation: Some(wire::member_widget_request::Operation::Replace(
                wire::MemberWidgetPlacements {
                    ids: vec![widget.as_str().unwrap().to_owned()],
                    ahead: false,
                },
            )),
        };
        let placed = try_ask(
            &h,
            wire::request::Kind::Room(wire::RoomRequest {
                kind: Some(wire::room_request::Kind::MemberWidgets(request)),
            }),
        );
        assert!(placed.is_ok());
        assert!(h.device().unwrap().get("widget.member").unwrap().is_some());
        let login = mint();
        h.locker_unlock().expect("check");
        let field = field_id_of(&login, "password");
        let (value, key_id) = h.locker_seal_field(&field, "synthetic").expect("seal");
        command(
            &h,
            "locker.add_item",
            &json!({"id":login,"type":"login","title":"Sample",
                "fields":[{"field_key":"password","value":value,"key_id":key_id}]
            }),
            "saved",
        );
        h.locker_lock().expect("lock");
        let photo = owned_photo(&h, &format!("original {n}"), 64_000);
        assert!(drain(&h, at_home()).acked_at_ms.is_some());
        let path = h.path().to_path_buf();
        drop(h);
        expected.push((rows(&path), census(&path), photo, login));
    }
    let gateway = gateway.restart();
    let mut restored = Vec::new();
    for (n, person) in people.iter().enumerate().rev() {
        let dir = new.path().join(n.to_string());
        let answer = try_ask(
            &shelf(&dir),
            wire::request::Kind::Restore(wire::RestoreRequest {
                phrase: person.to_phrase_string(),
                payload: gateway.payload(),
                confirm_unproven: true,
                ..Default::default()
            }),
        )
        .expect("restore");
        let wire::response::Kind::Restore(answer) = answer else {
            panic!("restore reply")
        };
        assert_eq!(answer.vaults.len(), 1);
        keep_restored(&answer);
        let path = std::path::Path::new(&answer.vaults[0].path);
        let (records, files, photo, login) = &expected[n];
        assert!(rows(path) == *records);
        assert!(census(path) == *files);
        let h = Core::open(
            CoreConfig::new(path)
                .with_seed(person.seed(), 0)
                .with_pkarr_relays(Vec::new()),
        )
        .expect("restart");
        h.open_own_bytes(path.with_extension("bytes"))
            .expect("store");
        hand_over_tokens(&h);
        assert!(h.device().unwrap().get("widget.member").unwrap().is_none());
        assert_eq!(drain(&h, at_home()).pending_bytes, 0);
        let hash = centraid_blobs::ContentHash::from_bytes(*blake3::hash(photo).as_bytes());
        let file = h
            .bytes()
            .unwrap()
            .store()
            .path_of(hash)
            .unwrap()
            .expect("original");
        assert!(std::fs::read(file).unwrap() == *photo);
        h.locker_unlock().expect("check");
        let value = h
            .locker_reveal_field(login, &field_id_of(login, "password"))
            .expect("open");
        assert!(value.as_str() == "synthetic");
        h.locker_lock().expect("lock");
        restored.push(h);
    }
    let lost = centraid_core::phone::Keyring::derive(&people[0].seed(), 0)
        .unwrap()
        .vault_id();
    gateway
        .spawned
        .shared()
        .rules(|rules| {
            for pairing in rules.pairings()? {
                if pairing.vault.vault == lost {
                    for token in pairing.tokens {
                        rules.revoke_hash(&token.hash)?;
                    }
                }
            }
            Ok(())
        })
        .expect("revoke first");
    assert_eq!(
        drain(&restored[1], at_home()).stopped,
        wire::DrainStop::Refused as i32
    );
    note(&restored[0], "After", "Another edit");
    let next = drain(&restored[0], at_home());
    assert!(next.acked_at_ms.is_some() && next.pending_bytes == 0);
}

#[test]
fn one_gateway_holds_only_ciphertext_and_a_second_pairing_is_refused() {
    let (one, two) = (gateway(), gateway());
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &one);
    assert!(
        try_ask(
            &phone,
            wire::request::Kind::PairPhone(wire::PairRequest {
                payload: two.payload(),
                ..Default::default()
            })
        )
        .is_err(),
        "v0 refuses a second gateway before spending its pairing secret"
    );

    let photo = owned_photo(&phone, "a photograph the app holds", CHUNK_BYTES + 700_000);
    let photo_handle = stage(&phone, owned("image/heic", &photo), &photo);
    let thumb = bytes_of("its thumbnail", 6_000);
    stage(&phone, thumb_of(&photo_handle, &thumb), &thumb);
    let still = bytes_of("a photograph the library holds", 150_001);
    followed_library_photo(&phone, "lib-still", "image/heic", &still);
    note(&phone, "Quarrelsome zebra", "Meet by the lighthouse");

    // THE FIRST PASS: the records and the app's own bytes. The library item was only hashed at
    // import (nothing is sealed there), so the pass asks the shell for it.
    let first = drain(&phone, at_home());
    assert_eq!(first.stopped, wire::DrainStop::Empty as i32, "{first:?}");
    assert_eq!(first.need_bytes.len(), 1, "{first:?}");
    assert_eq!(first.need_bytes[0].os_ref, "lib-still");
    assert_eq!(first.need_bytes[0].size, still.len() as u64);
    assert_eq!(
        waiting(&status(&phone), wire::WaitReason::Bytes),
        1,
        "the library item waits for the shell"
    );

    stage(
        &phone,
        library("image/heic", "lib-still", &still, false),
        &still,
    );
    let second = drain(&phone, at_home());
    assert_eq!(second.stopped, wire::DrainStop::Empty as i32, "{second:?}");
    assert!(second.need_bytes.is_empty(), "{second:?}");
    assert_eq!(second.pending_bytes, 0);
    assert!(second.acked_at_ms.is_some());

    let backed = status(&phone);
    assert_eq!(backed.destinations.len(), 1);
    assert_eq!(backed.content_total, 3, "{backed:?}");
    assert_eq!(backed.content_confirmed, 3, "{backed:?}");
    assert!(backed.waiting.is_empty(), "{backed:?}");
    for class in &backed.classes {
        assert!(class.backed_up && class.owed == 0, "{backed:?}");
    }
    for destination in &backed.destinations {
        assert_eq!(destination.classes.len(), 3);
        assert!(destination.classes.iter().all(|class| class.backed_up));
    }

    let vault = vault_id();
    let held_one = one.held(&vault);
    let mut media: BTreeSet<Name> = names_of(Class::Originals, &photo).into_iter().collect();
    media.extend(names_of(Class::Thumbnails, &thumb));
    media.extend(names_of(Class::Originals, &still));
    assert_eq!(
        media.len(),
        4,
        "two chunks of the photograph, its thumbnail, the still"
    );
    assert!(media.is_subset(&held_one), "every media chunk is there");
    assert_eq!(
        committed(&one),
        held_one.len(),
        "each object committed once"
    );
    assert_eq!(
        drain(&phone, quietly()).confirmed_parts,
        0,
        "nothing is owed"
    );
    assert_eq!(status(&phone).spool_bytes, 0, "no disk spool remains");

    // A SECOND PASS WITH NOTHING NEW moves no object, asks `exists` of nothing and sends next
    // to nothing.
    let asked_one = one.spawned.exists_asked();
    let (sent_one, commits_one) = (one.spawned.cable().sent(), committed(&one));
    let idle = drain(&phone, quietly());
    assert_eq!(idle.confirmed_parts, 0, "{idle:?}");
    assert_eq!(
        one.spawned.exists_asked(),
        asked_one,
        "no name was asked about"
    );
    assert_eq!(committed(&one), commits_one);
    assert!(
        one.spawned.cable().sent() - sent_one < 64 * 1024,
        "an idle pass sends a head read and little else"
    );

    // THE CANARY (#1080 invariant): no plaintext, no name, no plaintext hash and no key reaches
    // either gateway's directory.
    let keys = keys();
    {
        let gateway = &one;
        let files = gateway.files();
        assert!(files.len() > 4, "the gateway holds objects");
        for (label, plaintext) in [("photo", &photo), ("thumb", &thumb), ("still", &still)] {
            let middle = &plaintext[plaintext.len() / 2..plaintext.len() / 2 + 64];
            let hash = blake3::hash(plaintext);
            for (path, held) in &files {
                assert!(
                    !contains(held, middle),
                    "{label}'s bytes are in {}",
                    path.display()
                );
                assert!(
                    !contains(held, hash.as_bytes()),
                    "{label}'s hash is in {}",
                    path.display()
                );
                assert!(
                    !contains(held, hash.to_hex().as_bytes()),
                    "{label}'s hash, in hex, is in {}",
                    path.display()
                );
            }
        }
        for (path, held) in &files {
            for word in [
                "Quarrelsome",
                "zebra",
                "lighthouse",
                "lib-still",
                "image/heic",
            ] {
                assert!(
                    !contains(held, word.as_bytes()),
                    "{word} is in {}",
                    path.display()
                );
            }
            for key in [
                keys.backup.k_backup(),
                keys.backup.k_name(),
                keys.vault.root.as_bytes(),
            ] {
                assert!(!contains(held, key), "a key is in {}", path.display());
            }
        }
    }
}

#[test]
fn a_cut_connection_mid_bundle_resends_at_most_the_cut_chunk() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &home);
    let mut names = BTreeSet::new();
    for label in ["one", "two", "three"] {
        let bytes = owned_photo(&phone, label, CHUNK_BYTES);
        names.extend(names_of(Class::Originals, &bytes));
    }
    assert_eq!(names.len(), 3, "three originals of one chunk each");
    let vault = vault_id();

    // THE CABLE IS CUT INSIDE THE ORIGINALS' BUNDLE: the records go first (a little over a
    // megabyte), then a body of three chunks, of which the cut lands inside the second.
    home.cable().cut_after(CHUNK_BYTES as u64 + 2 * 1024 * 1024);
    let cut = drain(&phone, at_home());
    assert_eq!(cut.stopped, wire::DrainStop::Unreachable as i32, "{cut:?}");
    let landed = names.intersection(&home.held(&vault)).count();
    assert!(
        (1..3).contains(&landed),
        "frames before the cut are committed and the cut one is not: {landed} of 3"
    );

    // MENDED, THE NEXT PASS SENDS WHAT IS MISSING AND NOTHING THAT LANDED: the bytes it sends
    // are bounded by the missing chunks (the cut one among them) plus a little for the records'
    // head and the questions.
    home.cable().mend();
    let sent = home.cable().sent();
    let done = drain(&phone, at_home());
    assert_eq!(done.stopped, wire::DrainStop::Empty as i32, "{done:?}");
    assert!(names.is_subset(&home.held(&vault)));
    let missing = (3 - landed) as u64 * (CHUNK_BYTES as u64 + 128);
    let resent = home.cable().sent() - sent;
    assert!(
        resent <= missing + 512 * 1024,
        "{resent} bytes sent for {missing} missing: a finished frame went again"
    );
    assert_eq!(
        committed(&home),
        home.held(&vault).len(),
        "no object committed twice"
    );
}

#[test]
fn the_members_rule_decides_each_class_and_video_originals_never_cross_a_metered_link() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &home);
    let photo = owned_photo(&phone, "a photograph", 40_000);
    let film = bytes_of("a film", 50_000);
    let film_handle = stage(&phone, owned("video/mp4", &film), &film);
    add_asset(&phone, &film_handle, "video");
    let thumb = bytes_of("the photograph's thumbnail", 3_000);
    let photo_handle = stage(&phone, owned("image/heic", &photo), &photo);
    stage(&phone, thumb_of(&photo_handle, &thumb), &thumb);
    let vault = vault_id();
    let metered = |rule, asked| wire::DrainRequest {
        metered: true,
        rule: rule as i32,
        asked,
        ..at_home()
    };
    let photo_chunks = names_of(Class::Originals, &photo);
    let film_chunks = names_of(Class::Originals, &film);
    let thumb_chunks = names_of(Class::Thumbnails, &thumb);

    let unread = status(&phone);
    assert_eq!(
        waiting(&unread, wire::WaitReason::Wifi),
        0,
        "no pass has read the link: {unread:?}"
    );
    assert!(waiting(&unread, wire::WaitReason::Window) > 0, "{unread:?}");

    let held = drain(&phone, metered(wire::TransferRule::WifiOnly, false));
    assert_eq!(held.stopped, wire::DrainStop::Empty as i32, "{held:?}");
    assert_eq!(held.confirmed_parts, 0, "{held:?}");
    assert!(home.held(&vault).is_empty());
    let records = status(&phone);
    assert!(records.pending_writes > 0, "{records:?}");
    assert!(waiting(&records, wire::WaitReason::Wifi) > 0);

    phone
        .command(
            "note.add",
            &serde_json::json!({"title": "Manual records"}),
            "manual-records",
        )
        .expect("a note is written");
    let manual = drain(&phone, metered(wire::TransferRule::Manual, false));
    assert_eq!(manual.stopped, wire::DrainStop::Empty as i32, "{manual:?}");
    assert_eq!(manual.confirmed_parts, 0, "{manual:?}");
    assert!(status(&phone).pending_writes > 0);
    assert!(home.held(&vault).is_empty());

    phone
        .command(
            "note.add",
            &serde_json::json!({"title": "Tapped records"}),
            "tapped-records",
        )
        .expect("a note is written");
    let tapped = drain(&phone, metered(wire::TransferRule::WifiOnly, true));
    assert_eq!(tapped.stopped, wire::DrainStop::Empty as i32, "{tapped:?}");
    assert_eq!(status(&phone).pending_writes, 0);
    let after_tap = home.held(&vault);
    assert!(
        !after_tap.is_empty(),
        "the requested Records were backed up"
    );
    for name in photo_chunks.iter().chain(&film_chunks).chain(&thumb_chunks) {
        assert!(
            !after_tap.contains(name),
            "a class the rule keeps home crossed"
        );
    }

    // PHOTOS ON CELLULAR: the photograph's original and thumbnail cross, the film's does not.
    drain(
        &phone,
        metered(wire::TransferRule::WifiAndCellularPhotos, false),
    );
    let on_cellular = home.held(&vault);
    for name in photo_chunks.iter().chain(&thumb_chunks) {
        assert!(
            on_cellular.contains(name),
            "a photograph did not cross on cellular"
        );
    }
    for name in &film_chunks {
        assert!(
            !on_cellular.contains(name),
            "a video original crossed a metered link"
        );
    }
    assert_eq!(
        waiting(&status(&phone), wire::WaitReason::Wifi),
        1,
        "the film waits for a link that is not metered"
    );
    owned_photo(&phone, "a photograph the rule lets cross", 20_000);
    let added = status(&phone);
    assert_eq!(waiting(&added, wire::WaitReason::Wifi), 1, "{added:?}");
    assert!(waiting(&added, wire::WaitReason::Window) > 0, "{added:?}");

    // ON AN UNMETERED LINK THE FILM CROSSES TOO.
    let home_again = drain(&phone, at_home());
    assert_eq!(home_again.stopped, wire::DrainStop::Empty as i32);
    assert!(
        home.held(&vault)
            .is_superset(&film_chunks.iter().copied().collect())
    );
}

/// A library item (its bytes only the OS library holds), staged as the shell would at import.
fn import_library_item(phone: &centraid_core::Handle, os_ref: &str, media: &str, bytes: &[u8]) {
    followed_library_photo(phone, os_ref, media, bytes);
}

#[test]
fn a_library_item_is_asked_for_streamed_through_the_stage_door_and_backed_up() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &home);
    let still = bytes_of("a photograph the library holds", 2 * CHUNK_BYTES + 1);
    import_library_item(&phone, "lib-still", "image/heic", &still);
    // NOTHING WAS SEALED AT IMPORT: staging is empty and no key reached a file.
    assert_eq!(status(&phone).spool_bytes, 0);

    let first = drain(&phone, at_home());
    assert_eq!(first.need_bytes.len(), 1, "{first:?}");
    assert_eq!(first.waiting_bytes_parts, 1);
    assert_eq!(status(&phone).content_confirmed, 0);

    stage(
        &phone,
        library("image/heic", "lib-still", &still, false),
        &still,
    );
    assert_eq!(status(&phone).spool_bytes, 0);
    assert!(!phone.path().with_extension("staging").exists());
    let done = drain(&phone, at_home());
    assert_eq!(done.stopped, wire::DrainStop::Empty as i32, "{done:?}");
    assert!(done.need_bytes.is_empty(), "{done:?}");
    let backed = status(&phone);
    assert_eq!(
        (backed.content_total, backed.content_confirmed),
        (1, 1),
        "{backed:?}"
    );
    let names = names_of(Class::Originals, &still);
    assert_eq!(names.len(), 3);
    assert!(
        home.held(&vault_id())
            .is_superset(&names.iter().copied().collect())
    );
    drain(&phone, quietly());
    assert_eq!(
        status(&phone).spool_bytes,
        0,
        "no disk spool remains after confirmation"
    );
}

#[test]
fn a_library_film_streams_once_without_a_disk_spool() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &home);
    let film = bytes_of("a film the library holds", 3 * CHUNK_BYTES);
    import_library_item(&phone, "lib-film", "video/mp4", &film);
    let names = names_of(Class::Originals, &film);
    assert_eq!(names.len(), 3);

    let mut streams = 0;
    let mut round = drain(&phone, at_home());
    while !round.need_bytes.is_empty() {
        streams += 1;
        assert!(
            streams <= 4,
            "a window per round, and no more rounds than chunks"
        );
        stage(
            &phone,
            library("video/mp4", "lib-film", &film, false),
            &film,
        );
        assert_eq!(status(&phone).spool_bytes, 0);
        assert!(!phone.path().with_extension("staging").exists());
        round = drain(&phone, at_home());
    }
    assert_eq!(streams, 1, "the whole file was read once: {round:?}");
    assert_eq!(round.stopped, wire::DrainStop::Empty as i32);
    assert!(
        home.held(&vault_id())
            .is_superset(&names.into_iter().collect())
    );
    let backed = status(&phone);
    assert_eq!(
        (backed.content_total, backed.content_confirmed),
        (1, 1),
        "{backed:?}"
    );
}

#[test]
fn held_whole_names_the_gateways_that_hold_an_original_and_says_none_before_the_pass() {
    let (one, two) = (gateway(), gateway());
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    let one_id = pair(&phone, &one)
        .destination
        .expect("a destination")
        .gateway_id;
    let photo = bytes_of("a photograph", 60_000);
    let handle = stage(&phone, owned("image/heic", &photo), &photo);
    add_asset(&phone, &handle, "photo");
    let hash = hex::decode(&handle.content_hash).expect("hex");
    let held_whole = |hash: &[u8]| {
        let wire::response::Kind::HeldWhole(answer) = ask(
            &phone,
            wire::request::Kind::HeldWhole(wire::HeldWholeRequest {
                content_hash: hash.to_vec(),
                ..Default::default()
            }),
        ) else {
            panic!("a held_whole answers");
        };
        answer
    };
    assert!(
        !held_whole(&hash).held_whole,
        "before any pass no gateway holds it"
    );
    drain(&phone, at_home());
    assert_eq!(held_whole(&hash).gateway_ids, vec![one_id.clone()]);
    assert!(
        try_ask(
            &phone,
            wire::request::Kind::PairPhone(wire::PairRequest {
                payload: two.payload(),
                ..Default::default()
            })
        )
        .is_err()
    );
    assert_eq!(held_whole(&hash).gateway_ids, vec![one_id]);
    assert!(
        !held_whole(&[7; 32]).held_whole,
        "a hash nothing names is held nowhere"
    );
    // MANY AT ONCE: of three hashes with one repeated, only the one nothing holds comes back,
    // once, in the order asked.
    let wire::response::Kind::HeldWhole(many) = ask(
        &phone,
        wire::request::Kind::HeldWhole(wire::HeldWholeRequest {
            content_hash: Vec::new(),
            content_hashes: vec![vec![7; 32], hash.clone(), vec![7; 32], vec![8; 32]],
        }),
    ) else {
        panic!("a held_whole answers");
    };
    assert_eq!(many.not_held, vec![vec![7; 32], vec![8; 32]]);
    assert!(
        try_ask(
            &phone,
            wire::request::Kind::HeldWhole(wire::HeldWholeRequest {
                content_hash: vec![1, 2, 3],
                ..Default::default()
            })
        )
        .is_err(),
        "a hash is 32 bytes"
    );
}

/// An older gateway: real iroh QUIC, one protocol below the required version.
mod older {
    use std::sync::{Arc, Mutex};

    use centraid_gateway::rules::code::RefusalBody;
    use centraid_gateway::rules::ids::GatewayId;
    use centraid_gateway::rules::wire::{Info, RpcOp, RpcResponse};
    use centraid_gateway::server::identity::Identity;
    use centraid_gateway::server::rpc::{read_request_header, write_response_header};
    use centraid_gateway::server::serve::{Cable, GatewayEndpoint, RelayConfig, run_custom};

    pub struct Stub {
        /// Kept alive: the stub serves on it.
        #[allow(dead_code)]
        pub runtime: tokio::runtime::Runtime,
        pub addr: std::net::SocketAddr,
        pub gateway_id: GatewayId,
        pub ops: Arc<Mutex<Vec<String>>>,
        _dir: tempfile::TempDir,
    }

    pub fn spawn() -> Stub {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("a runtime");
        let dir = tempfile::tempdir().expect("a directory");
        let identity = Identity::load_or_mint(dir.path()).expect("an identity");
        let gateway_id = identity.gateway_id();
        let ops: Arc<Mutex<Vec<String>>> = Arc::default();
        let addr = runtime.block_on(async {
            let cable = Arc::new(Cable::default());
            let endpoint = GatewayEndpoint::bind(
                identity.secret_key().clone(),
                Some("127.0.0.1:0".parse().expect("addr")),
                RelayConfig::Off,
                Arc::clone(&cable),
            )
            .await
            .expect("binds");
            let addr = endpoint.local_addrs()[0];
            let seen = Arc::clone(&ops);
            let handler_cable = Arc::clone(&cable);
            let handler = Arc::new(move |mut send, mut recv| {
                let seen = Arc::clone(&seen);
                let cable = Arc::clone(&handler_cable);
                async move {
                    let Ok(req) = read_request_header(&mut recv, &cable).await else {
                        return;
                    };
                    let label = match req.op {
                        RpcOp::Info => "info",
                        _ => "other",
                    };
                    seen.lock().expect("ops").push(label.to_owned());
                    let resp = if matches!(req.op, RpcOp::Info) {
                        RpcResponse::Ok {
                            body: Some(
                                serde_json::to_value(Info {
                                    gateway_id,
                                    protocol: centraid_gateway::rules::limits::REQUIRED_PROTOCOL
                                        .saturating_sub(1),
                                    time_ms: 1,
                                    label: None,
                                    incarnation:
                                        centraid_gateway::rules::ids::Incarnation::from_bytes(
                                            [7; 16],
                                        ),
                                })
                                .expect("json"),
                            ),
                        }
                    } else {
                        RpcResponse::Refused {
                            refusal: Box::new(RefusalBody::bare(
                                centraid_gateway::rules::code::Code::NotFound,
                                1,
                            )),
                        }
                    };
                    let _ = write_response_header(&mut send, &cable, &resp).await;
                    let _ = send.finish();
                }
            });
            tokio::spawn(run_custom(endpoint, handler, std::future::pending()));
            addr
        });
        Stub {
            runtime,
            addr,
            gateway_id,
            ops,
            _dir: dir,
        }
    }
}

#[test]
fn a_gateway_older_than_this_build_is_told_to_be_updated() {
    use centraid_vault::backup::state::{Gateway as Row, Reach};
    use centraid_vault::backup::store::StoreError;

    // The typed reach: protocol below the required one is `too_old`, never `unreachable`.
    assert_eq!(
        centraid_core::phone::link::reach_of(&StoreError::GatewayOld {
            found: u64::from(centraid_gateway::rules::limits::REQUIRED_PROTOCOL.saturating_sub(1)),
            required: u64::from(centraid_gateway::rules::limits::REQUIRED_PROTOCOL)
        }),
        Some(Reach::TooOld)
    );

    let stub = older::spawn();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    let state = centraid_core::phone::Plane::of(&dir.path().join("vault.db"))
        .state()
        .expect("opens");
    state
        .add_gateway(&Row::paired(
            stub.gateway_id.hex(),
            vec![stub.addr.to_string()],
            None,
            false,
            "old".to_owned(),
            1,
            1,
        ))
        .expect("writes");
    drop(state);
    let token = centraid_gateway::rules::ids::Token::from_bytes([9; 32]);
    ask(
        &phone,
        wire::request::Kind::GatewayTokens(wire::GatewayTokensRequest {
            tokens: vec![wire::GatewayToken {
                vault_id: keys().vault_hex(),
                gateway_id: stub.gateway_id.hex(),
                token: token.hex(),
            }],
            ..Default::default()
        }),
    );
    // A vault with something to back up, so a pass would have work for a gateway.
    owned_photo(&phone, "a photograph", 10_000);
    let drained = drain(&phone, at_home());
    assert_eq!(
        drained.stopped,
        wire::DrainStop::TooOld as i32,
        "{drained:?}"
    );
    let seen = stub.ops.lock().expect("ops").clone();
    assert!(
        seen.iter().all(|op| op == "info"),
        "nothing but the version was asked of it: {seen:?}"
    );
    let status = status(&phone);
    let destination = &status.destinations[0];
    assert_eq!(
        destination.reach_state,
        wire::DestinationReach::GatewayOld as i32
    );
    assert!(
        waiting(&status, wire::WaitReason::Gateway) > 0,
        "{status:?}"
    );
    assert_eq!(status.pending_bytes, 10_000);
}

fn refresh(
    handle: &centraid_core::Handle,
    id: &str,
    candidates: &[String],
) -> wire::RefreshDestinationResponse {
    let wire::response::Kind::RefreshDestination(answer) = ask(
        handle,
        wire::request::Kind::RefreshDestination(wire::RefreshDestinationRequest {
            gateway_id: id.to_owned(),
            candidates: candidates.to_vec(),
        }),
    ) else {
        panic!("a refresh answers");
    };
    answer
}

#[test]
fn a_gateway_that_moved_is_found_again_by_its_identity_and_only_by_it() {
    let first = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let handle = phone(dir.path());
    let id = pair(&handle, &first)
        .destination
        .expect("a destination")
        .gateway_id;
    let recorded = first.spawned.addr.to_string();
    drain(&handle, at_home());

    // THE LAPTOP WOKE AT ANOTHER ADDRESS: the same state and so the same
    // identity and certificate, on a new port.
    let Gateway {
        runtime,
        dir: state,
        spawned,
    } = first;
    runtime.block_on(spawned.shutdown());
    drop(runtime);
    let moved = gateway_in(state);
    let found = moved.spawned.addr.to_string();
    assert_ne!(found, recorded, "the test needs a new address");
    let cut = drain(&handle, at_home());
    assert_eq!(
        cut.stopped,
        wire::DrainStop::Unreachable as i32,
        "the recorded address is dead: {cut:?}"
    );

    // ANOTHER GATEWAY'S ADDRESS, A DEAD PORT, A NAME AND NONSENSE are never
    // recorded: the certificate refuses the first, nothing answers the second,
    // and the last two are not addresses the core dials.
    let stranger = gateway();
    let answer = refresh(
        &handle,
        &id,
        &[
            stranger.spawned.addr.to_string(),
            "127.0.0.1:1".to_owned(),
            "laptop.local:7443".to_owned(),
            "not an address".to_owned(),
            "[fe80::1]:7443".to_owned(),
        ],
    );
    assert!(!answer.refreshed, "{answer:?}");
    assert_eq!(answer.addrs, vec![recorded.clone()], "{answer:?}");

    // THE ONE THAT ANSWERS AS THE PINNED GATEWAY GOES FIRST, AHEAD OF THE
    // STALE ONE, which stays as a fallback.
    let answer = refresh(&handle, &id, &["127.0.0.1:1".to_owned(), found.clone()]);
    assert!(answer.refreshed, "{answer:?}");
    assert_eq!(answer.addrs, vec![found.clone(), recorded.clone()]);
    let wire::response::Kind::Pins(pins) =
        ask(&handle, wire::request::Kind::Pins(wire::PinsRequest {}))
    else {
        panic!("pins answer");
    };
    assert_eq!(pins.destinations[0].addrs, vec![found, recorded]);
    let back = drain(&handle, at_home());
    assert_ne!(
        back.stopped,
        wire::DrainStop::Unreachable as i32,
        "the next pass reaches it: {back:?}"
    );

    // A GATEWAY THE LEDGER DOES NOT HOLD IS AN ANSWER, NOT A REFUSAL.
    let none = refresh(
        &handle,
        "not-a-paired-gateway",
        &[moved.spawned.addr.to_string()],
    );
    assert!(!none.refreshed && none.addrs.is_empty(), "{none:?}");
}

#[test]
fn forgetting_a_gateway_revokes_this_phones_token_there() {
    let kept = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let handle = phone(dir.path());
    let id = pair(&handle, &kept)
        .destination
        .expect("a destination")
        .gateway_id;
    drain(&handle, at_home());
    assert_eq!(tokens(&kept), 1, "the pairing minted one token");

    let forgot = forget(&handle, &id);
    assert!(forgot.forgotten && forgot.revoked, "{forgot:?}");
    assert_eq!(tokens(&kept), 0, "the gateway forgot the token too");
    let kept_there = status(&handle).forgotten.expect("the last gateway");
    assert!(!kept_there.label.is_empty() && kept_there.last_ack_ms.is_some());

    // A GATEWAY THAT IS GONE IS FORGOTTEN ANYWAY, and the answer says its
    // token was not revoked.
    let gone = gateway();
    let gone_id = pair(&handle, &gone)
        .destination
        .expect("a destination")
        .gateway_id;
    drop(gone);
    let forgot = forget(&handle, &gone_id);
    assert!(forgot.forgotten && !forgot.revoked, "{forgot:?}");
    let wire::response::Kind::Pins(pins) =
        ask(&handle, wire::request::Kind::Pins(wire::PinsRequest {}))
    else {
        panic!("pins answer");
    };
    assert!(pins.destinations.is_empty(), "{:?}", pins.destinations);
    assert!(
        !forget(&handle, &gone_id).forgotten,
        "a second forget finds nothing"
    );
}

#[test]
fn a_machine_that_is_not_the_pinned_gateway_is_untrusted_and_a_damaged_copy_is_damaged() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    let id = pair(&phone, &home)
        .destination
        .expect("a destination")
        .gateway_id;
    let photo = bytes_of("an original the gateway will damage", 250_000);
    let photo_handle = stage(&phone, owned("image/heic", &photo), &photo);
    add_asset(&phone, &photo_handle, "photo");
    drain(&phone, at_home());
    let door = phone.bytes().expect("a door");
    let hash = centraid_blobs::ContentHash::parse_hex(&photo_handle.content_hash).expect("hex");
    assert!(door.store().remove(hash).expect("removes"));
    let fetch = || {
        let wire::response::Kind::FetchOriginal(fetched) = ask(
            &phone,
            wire::request::Kind::FetchOriginal(wire::FetchOriginalRequest {
                paint_marks: false,
                content_hash: hex::decode(&photo_handle.content_hash).expect("hex"),
            }),
        ) else {
            panic!("a fetch answers");
        };
        fetched
    };

    // DAMAGED: one bit flipped in the gateway's copy, which no scrub has
    // marked yet, so the gateway still serves it.
    let vault = vault_id();
    for name in names_of(Class::Originals, &photo) {
        home.spawned
            .corrupt(
                &vault,
                &centraid_gateway::rules::ids::Name::from_bytes(*name.as_bytes()),
            )
            .expect("a bit flips");
    }
    let damaged = fetch();
    assert_eq!(
        damaged.outcome,
        wire::FetchOutcome::Damaged as i32,
        "{damaged:?}"
    );
    assert!(
        door.store().path_of(hash).expect("reads").is_none(),
        "nothing damaged lands"
    );

    // UNTRUSTED: another machine answers at the pinned gateway's address.
    let impostor = gateway();
    let ledger =
        centraid_vault::backup::state::DeviceState::open_beside(&dir.path().join("vault.db"))
            .expect("the device state opens");
    let mut row = ledger
        .gateway(&id)
        .expect("reads")
        .expect("the gateway is paired");
    row.addrs = vec![impostor.spawned.addr.to_string()];
    ledger.add_gateway(&row).expect("writes");
    let untrusted = fetch();
    assert_eq!(
        untrusted.outcome,
        wire::FetchOutcome::Untrusted as i32,
        "{untrusted:?}"
    );
    let fresh = bytes_of("taken while another machine answers", 40_000);
    let fresh_handle = stage(&phone, owned("image/heic", &fresh), &fresh);
    add_asset(&phone, &fresh_handle, "photo");
    let drained = drain(&phone, at_home());
    assert_eq!(
        drained.stopped,
        wire::DrainStop::Untrusted as i32,
        "{drained:?}"
    );
    let status = status(&phone);
    assert!(
        status
            .waiting
            .iter()
            .any(|row| row.reason == wire::WaitReason::Untrusted as i32),
        "{status:?}"
    );
    assert_eq!(tokens(&impostor), 0, "nothing paired with the impostor");
}

#[test]
fn a_second_pass_with_no_write_walks_nothing() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &home);
    owned_photo(&phone, "a photograph the app holds", 90_000);

    let first = drain(&phone, at_home());
    assert_eq!(first.stopped, wire::DrainStop::Empty as i32, "{first:?}");
    let held = home.held(&vault_id());
    let commits = committed(&home);
    assert!(commits > 0, "the first pass sent the vault");

    // NOTHING WAS WRITTEN: the pass finds the vault unchanged, takes no snapshot, sends nothing.
    let second = drain(&phone, at_home());
    assert_eq!(second.stopped, wire::DrainStop::Empty as i32, "{second:?}");
    assert_eq!(second.confirmed_parts, 0, "{second:?}");
    assert_eq!(committed(&home), commits, "no object was committed again");
    assert_eq!(
        home.held(&vault_id()),
        held,
        "the gateway holds the same set"
    );
}

#[test]
fn backups_do_not_need_free_disk_space_for_a_ciphertext_spool() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    pair(&phone, &home);
    let photo = owned_photo(&phone, "a photograph the app holds", 90_000);
    phone.pretend_free_bytes(Some(0));
    let pass = drain(&phone, at_home());
    assert_eq!(pass.stopped, wire::DrainStop::Empty as i32);
    assert!(home.held(&vault_id()).contains(&sealed::chunk_name(
        &keys().backup,
        &sealed::PlaintextHash::of(&photo)
    )));
    assert_eq!(status(&phone).spool_bytes, 0);
    assert!(!phone.path().with_extension("staging").exists());
}

#[test]
fn exclude_videos_confirms_originals_without_stalling_and_toggling_back_uploads_the_video() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    let gateway_id = pair(&phone, &home)
        .destination
        .expect("a destination")
        .gateway_id;

    let photo = bytes_of("a photograph", 40_000);
    let photo_handle = stage(&phone, owned("image/heic", &photo), &photo);
    add_asset(&phone, &photo_handle, "photo");
    let photo_hash = hex::decode(&photo_handle.content_hash).expect("hex");

    let film = bytes_of("a film", 50_000);
    let film_handle = stage(&phone, owned("video/mp4", &film), &film);
    add_asset(&phone, &film_handle, "video");
    let film_hash = hex::decode(&film_handle.content_hash).expect("hex");

    let poster = bytes_of("the film's poster", 3_000);
    stage(&phone, thumb_of(&film_handle, &poster), &poster);

    let vault = vault_id();
    let photo_chunks = names_of(Class::Originals, &photo);
    let film_chunks = names_of(Class::Originals, &film);
    let poster_chunks = names_of(Class::Thumbnails, &poster);

    let held_whole = |hash: &[u8]| {
        let wire::response::Kind::HeldWhole(answer) = ask(
            &phone,
            wire::request::Kind::HeldWhole(wire::HeldWholeRequest {
                content_hash: hash.to_vec(),
                ..Default::default()
            }),
        ) else {
            panic!("a held_whole answers");
        };
        answer
    };

    let first = drain(
        &phone,
        wire::DrainRequest {
            exclude_videos: true,
            ..at_home()
        },
    );
    assert_eq!(first.stopped, wire::DrainStop::Empty as i32, "{first:?}");

    let held_after_first = home.held(&vault);
    for name in photo_chunks.iter().chain(&poster_chunks) {
        assert!(
            held_after_first.contains(name),
            "photo original and video poster should be backed up"
        );
    }
    for name in &film_chunks {
        assert!(
            !held_after_first.contains(name),
            "excluded video original must not be uploaded"
        );
    }

    let state = centraid_core::phone::Plane::of(&dir.path().join("vault.db"))
        .state()
        .expect("opens");
    let row = state
        .gateway(&gateway_id)
        .expect("reads")
        .expect("gateway row");
    assert!(row.conf.is_some(), "conf should be confirmed");
    let before_video_upload = row.conf.map(|(name, _)| name);
    let before_video_writes = row.acked_writes;
    assert!(before_video_upload.is_some());
    assert!(
        state.exclude_videos().expect("reads"),
        "device row records exclude_videos = true"
    );
    drop(state);

    let backed = status(&phone);
    for class in &backed.classes {
        assert!(
            class.backed_up && class.owed == 0,
            "all classes should read backed up: {backed:?}"
        );
    }
    assert_eq!(
        held_whole(&photo_hash).gateway_ids,
        vec![gateway_id.clone()],
        "backed-up photo is held whole"
    );
    assert!(
        !held_whole(&film_hash).held_whole,
        "excluded video must NOT be reported as held whole (R4)"
    );

    let second = drain(&phone, at_home());
    assert_eq!(second.stopped, wire::DrainStop::Empty as i32, "{second:?}");

    let held_after_second = home.held(&vault);
    for name in &film_chunks {
        assert!(
            held_after_second.contains(name),
            "video original should be uploaded once exclude_videos is turned off"
        );
    }
    let state = centraid_core::phone::Plane::of(&dir.path().join("vault.db"))
        .state()
        .expect("opens");
    let row = state
        .gateway(&gateway_id)
        .expect("reads")
        .expect("gateway row");
    assert_eq!(
        row.conf.map(|(name, _)| name),
        before_video_upload,
        "uploading the video does not change the records checkpoint"
    );
    assert_eq!(row.acked_writes, before_video_writes);
    assert!(
        !state.exclude_videos().expect("reads"),
        "device row records exclude_videos = false"
    );
    drop(state);

    assert_eq!(
        held_whole(&photo_hash).gateway_ids,
        vec![gateway_id.clone()]
    );
    assert_eq!(
        held_whole(&film_hash).gateway_ids,
        vec![gateway_id],
        "video is now reported as held whole"
    );
}

#[test]
fn a_metered_wifi_only_pass_skips_read_back_with_zero_gets() {
    let _guard = backup_memory_lock();
    let home = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    let gateway_id = pair(&phone, &home)
        .destination
        .expect("a destination")
        .gateway_id;
    owned_photo(&phone, "a photograph on the gateway", 250_000);

    // First pass on unmetered Wi-Fi backs everything up and runs one read-back sample.
    let first = drain(&phone, at_home());
    assert_eq!(first.stopped, wire::DrainStop::Empty as i32, "{first:?}");
    let sample_counter = || {
        centraid_core::phone::Plane::of(&dir.path().join("vault.db"))
            .state()
            .expect("opens")
            .gateway(&gateway_id)
            .expect("reads")
            .expect("gateway row")
            .sample_counter
    };
    let after_wifi = sample_counter();
    assert_eq!(
        after_wifi, 1,
        "unmetered pass should have run one read-back sample"
    );

    centraid_core::phone::Plane::of(&dir.path().join("vault.db"))
        .state()
        .expect("opens")
        .set_readback_ms(&gateway_id, 0)
        .expect("read-back is due");

    // METERED + WI-FI ONLY: read-back must NOT run (0 object GETs). Cap gateway response bytes
    // well below the 250 KiB photo so any object GET would cut the cable and fail the pass.
    home.cable().cut_after_answers(16 * 1024);
    let wifi_only = drain(
        &phone,
        wire::DrainRequest {
            metered: true,
            rule: wire::TransferRule::WifiOnly as i32,
            ..at_home()
        },
    );
    assert_eq!(
        wifi_only.stopped,
        wire::DrainStop::Empty as i32,
        "metered Wi-Fi-only pass must not issue object GETs: {wifi_only:?}"
    );
    assert_eq!(
        sample_counter(),
        after_wifi,
        "read-back must not advance sample_counter under metered Wi-Fi-only"
    );

    // METERED + MANUAL: read-back must also be skipped (0 object GETs).
    home.cable().cut_after_answers(16 * 1024);
    let manual = drain(
        &phone,
        wire::DrainRequest {
            metered: true,
            rule: wire::TransferRule::Manual as i32,
            ..at_home()
        },
    );
    assert_eq!(
        manual.stopped,
        wire::DrainStop::Empty as i32,
        "metered Manual pass must not issue object GETs: {manual:?}"
    );
    assert_eq!(
        sample_counter(),
        after_wifi,
        "read-back must not advance sample_counter under metered Manual"
    );

    // METERED + WIFI_AND_CELLULAR_PHOTOS: read-back runs with the metered sample size.
    home.cable().mend();
    let cellular_photos = drain(
        &phone,
        wire::DrainRequest {
            metered: true,
            rule: wire::TransferRule::WifiAndCellularPhotos as i32,
            ..at_home()
        },
    );
    assert_eq!(
        cellular_photos.stopped,
        wire::DrainStop::Empty as i32,
        "{cellular_photos:?}"
    );
    assert_eq!(
        sample_counter(),
        after_wifi + 1,
        "read-back should run under metered WifiAndCellularPhotos"
    );
}

#[test]
fn a_metered_pass_does_not_clear_an_earlier_refusal() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &home);
    owned_photo(&phone, "a photograph", 60_000);

    home.spawned.fill_disk(true);
    let refused = drain(&phone, at_home());
    assert_eq!(
        refused.stopped,
        wire::DrainStop::Refused as i32,
        "{refused:?}"
    );
    assert!(
        waiting(&status(&phone), wire::WaitReason::Refused) > 0,
        "disk-full refusal should be surfaced"
    );

    let metered_noop = drain(
        &phone,
        wire::DrainRequest {
            metered: true,
            rule: wire::TransferRule::WifiOnly as i32,
            ..at_home()
        },
    );
    assert_eq!(metered_noop.confirmed_parts, 0, "{metered_noop:?}");
    assert_eq!(
        status(&phone).destinations[0].reach,
        wire::WaitReason::Refused as i32,
        "a metered pass that sends nothing must preserve the refusal"
    );

    home.cable().cut();
    let offline = drain(&phone, at_home());
    assert_eq!(
        offline.stopped,
        wire::DrainStop::Unreachable as i32,
        "{offline:?}"
    );
    let offline_status = status(&phone);
    assert_eq!(waiting(&offline_status, wire::WaitReason::Refused), 0);
    let row = &offline_status.destinations[0];
    assert_eq!(row.reach, wire::WaitReason::Gateway as i32);
    assert_eq!(row.reach_state, wire::DestinationReach::Unreachable as i32);

    home.cable().mend();
    let still_full = drain(&phone, at_home());
    assert_eq!(still_full.stopped, wire::DrainStop::Refused as i32);
    home.spawned.fill_disk(false);
    let recovered = drain(&phone, at_home());
    assert_eq!(
        recovered.stopped,
        wire::DrainStop::Empty as i32,
        "{recovered:?}"
    );
    let recovered_status = status(&phone);
    assert_ne!(
        recovered_status.destinations[0].reach_state,
        wire::DestinationReach::Refused as i32
    );
    assert_eq!(
        waiting(&recovered_status, wire::WaitReason::Refused),
        0,
        "refusal clears once a pass actually steps and succeeds"
    );
}

#[test]
fn revoked_token_stops_with_pair_again_and_persists_across_restart() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    let id = pair(&phone, &home)
        .destination
        .expect("a destination")
        .gateway_id;
    owned_photo(&phone, "a photograph before revocation", 60_000);
    let first = drain(&phone, at_home());
    assert_eq!(first.stopped, wire::DrainStop::Empty as i32, "{first:?}");
    assert_eq!(tokens(&home), 1);

    // A previous refusal must not hide the new pairing requirement.
    state(phone.path())
        .update_gateway_notes(&id, |notes| {
            notes.refusal_code = Some(wire::WaitReason::TooLarge as i32)
        })
        .unwrap();

    // Revoke this phone's token on the gateway.
    home.spawned
        .shared()
        .rules(|rules| {
            for pairing in rules.pairings()? {
                for token in pairing.tokens {
                    rules.revoke_hash(&token.hash)?;
                }
            }
            Ok(())
        })
        .expect("revokes token");
    assert_eq!(tokens(&home), 0);

    // Next pass hits 401 Unauthorized -> stops with Refused and persists Reach::PairAgain.
    let after_revoke = drain(&phone, at_home());
    assert_eq!(
        after_revoke.stopped,
        wire::DrainStop::Refused as i32,
        "{after_revoke:?}"
    );
    let st = status(&phone);
    let dest = st
        .destinations
        .iter()
        .find(|d| d.gateway_id == id)
        .expect("gateway row present");
    assert_eq!(
        dest.reach_state,
        wire::DestinationReach::PairAgain as i32,
        "status must report PairAgain immediately after revoked token: {st:?}"
    );
    assert_eq!(
        dest.reach,
        wire::WaitReason::PairAgain as i32,
        "wait reason must be PairAgain: {st:?}"
    );
    assert!(dest.pair_again, "pair_again flag must be set: {dest:?}");

    // Restart (reopen Core without running a pass yet): backup_status still reports PairAgain
    // from persisted state.db.
    let path = phone.path().to_owned();
    drop(phone);
    let reopened = reopen(&path);
    let after_restart = status(&reopened);
    let dest_after = after_restart
        .destinations
        .iter()
        .find(|d| d.gateway_id == id)
        .expect("gateway row present after restart");
    assert_eq!(
        dest_after.reach_state,
        wire::DestinationReach::PairAgain as i32,
        "status must still report PairAgain after restart: {after_restart:?}"
    );
    assert_eq!(
        dest_after.reach,
        wire::WaitReason::PairAgain as i32,
        "wait reason must still be PairAgain after restart: {after_restart:?}"
    );
    assert!(
        dest_after.pair_again,
        "pair_again flag must still be set after restart: {dest_after:?}"
    );
}

#[test]
fn a_second_gateway_is_refused_after_local_originals_are_freed() {
    use centraid_vault::bytes::BlobStore as _;

    let first = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &first);

    // Stage and commit an owned original photo + thumbnail, then back up to the first gateway.
    let photo = owned_photo(&phone, "a freed-up cloud-only photo", 80_000);
    let photo_hash_hex = centraid_media::sealed::PlaintextHash::of(&photo).to_hex();
    let photo_handle = stage(&phone, owned("image/heic", &photo), &photo);
    let thumb = bytes_of("its thumbnail", 4_000);
    stage(&phone, thumb_of(&photo_handle, &thumb), &thumb);
    let initial = drain(&phone, at_home());
    assert_eq!(
        initial.stopped,
        wire::DrainStop::Empty as i32,
        "{initial:?}"
    );

    // Simulate "Free up space" by removing the local original from the phone's byte store
    // and confirming staging is empty.
    let store = phone.bytes().expect("byte door");
    assert!(
        store
            .remove(&photo_hash_hex)
            .expect("removes local original"),
        "local original existed before free-up-space"
    );
    assert_eq!(status(&phone).spool_bytes, 0);

    let second = gateway();
    assert!(
        try_ask(
            &phone,
            wire::request::Kind::PairPhone(wire::PairRequest {
                payload: second.payload(),
                ..Default::default()
            })
        )
        .is_err()
    );
    assert_eq!(status(&phone).destinations.len(), 1);
    let wire::response::Kind::FetchOriginal(fetched) = ask(
        &phone,
        wire::request::Kind::FetchOriginal(wire::FetchOriginalRequest {
            paint_marks: false,
            content_hash: hex::decode(&photo_hash_hex).expect("hash"),
        }),
    ) else {
        panic!("fetch reply")
    };
    assert_eq!(fetched.outcome, wire::FetchOutcome::Landed as i32);
    assert_eq!(
        std::fs::read(&fetched.path).expect("restored original"),
        photo
    );
}

#[test]
fn gateway_notes_persist_across_core_reopen() {
    let _guard = backup_memory_lock();
    let gw = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    let id = pair(&phone, &gw)
        .destination
        .expect("destination")
        .gateway_id;
    let photo = owned_photo(&phone, "persisted sample notes", 24_000);
    let handle = stage(&phone, owned("image/heic", &photo), &photo);
    let thumb = bytes_of("persisted thumb", 2_000);
    stage(&phone, thumb_of(&handle, &thumb), &thumb);
    assert_eq!(
        drain(&phone, at_home()).stopped,
        wire::DrainStop::Empty as i32
    );

    let before = status(&phone);
    let row_before = before
        .destinations
        .iter()
        .find(|d| d.gateway_id == id)
        .expect("gateway row before restart");
    assert!(row_before.sample_checked > 0, "{row_before:?}");
    assert!(row_before.sample_of > 0, "{row_before:?}");

    let path = phone.path().to_owned();
    drop(phone);
    gw.cable().cut();
    let reopened = reopen(&path);
    let after = status(&reopened);
    let row_after = after
        .destinations
        .iter()
        .find(|d| d.gateway_id == id)
        .expect("gateway row after restart");
    assert_eq!(row_after.sample_checked, row_before.sample_checked);
    assert_eq!(row_after.sample_of, row_before.sample_of);
}

fn note(handle: &centraid_core::Handle, title: &str, body: &str) {
    command(
        handle,
        "note.add",
        &serde_json::json!({ "title": title, "body": body, "format": "plain" }),
        &format!("note:{title}"),
    );
}

/// In-memory HTTP Pkarr relay for deterministic offline tests: `PUT /{id}`
/// stores the signed packet bytes and `GET /{id}` returns them (or 404).
use centraid_gateway::server::harness::LocalPkarrRelay;

#[test]
fn short_code_pairing_resolves_sealed_envelope_and_backs_up() {
    use centraid_gateway::client::pkarr::{pkarr_client_with_relays, publish_short_code};
    use centraid_gateway::rules::short_code::ShortCode;

    let pkarr_relay = LocalPkarrRelay::spawn();
    let home = gateway();
    let payload = home.spawned.pair_payload();
    let code = ShortCode::generate([0x12, 0x34, 0x56, 0x78, 0x9A]);

    let pkarr = pkarr_client_with_relays(&[&pkarr_relay.url]).expect("pkarr client");
    home.runtime
        .block_on(publish_short_code(&code, &payload, &pkarr))
        .expect("publishes short code");

    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone_with(dir.path(), |config| {
        config.with_pkarr_relays(vec![pkarr_relay.url.clone()])
    });

    // Pair using the 8-character short code directly in `PairRequest.short_code`.
    let wire::response::Kind::PairPhone(paired) = ask(
        &phone,
        wire::request::Kind::PairPhone(wire::PairRequest {
            credentials: None,
            payload: String::new(),
            short_code: code.format(),
            ..Default::default()
        }),
    ) else {
        panic!("a pairing answers");
    };
    keep_tokens_at(phone.path(), &paired.tokens);
    let destination = paired.destination.expect("a destination");
    assert_eq!(destination.gateway_id, home.spawned.gateway_id.hex());

    // Back up a note and a photo to prove the paired iroh gateway works end to end.
    note(&phone, "Short code", "paired via 8-char code");
    let photo = owned_photo(&phone, "short-code photo", 48_000);
    let drained = drain(&phone, at_home());
    assert_eq!(
        drained.stopped,
        wire::DrainStop::Empty as i32,
        "{drained:?}"
    );
    assert!(drained.acked_at_ms.is_some());
    let held = home.held(&vault_id());
    for name in names_of(Class::Originals, &photo) {
        assert!(held.contains(&name), "gateway holds original chunk");
    }
}

#[test]
fn a_code_issued_in_the_previous_hour_still_pairs() {
    use centraid_gateway::client::pkarr::{
        current_hour, pkarr_client_with_relays, publish_short_code_for_hour,
    };
    use centraid_gateway::rules::short_code::ShortCode;

    let pkarr_relay = LocalPkarrRelay::spawn();
    let home = gateway();
    let payload = home.spawned.pair_payload();
    let code = ShortCode::generate([0x21, 0x43, 0x65, 0x87, 0xA9]);
    let pkarr = pkarr_client_with_relays(&[&pkarr_relay.url]).expect("pkarr client");
    home.runtime
        .block_on(publish_short_code_for_hour(
            &code,
            &payload,
            &pkarr,
            current_hour() - 1,
        ))
        .expect("publishes short code");
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone_with(dir.path(), |config| {
        config.with_pkarr_relays(vec![pkarr_relay.url.clone()])
    });
    let wire::response::Kind::PairPhone(paired) = ask(
        &phone,
        wire::request::Kind::PairPhone(wire::PairRequest {
            credentials: None,
            payload: String::new(),
            short_code: code.format(),
            ..Default::default()
        }),
    ) else {
        panic!("a pairing answers");
    };
    assert_eq!(
        paired.destination.expect("a destination").gateway_id,
        home.spawned.gateway_id.hex()
    );
}

#[test]
fn twenty_four_words_only_discovery_restores_full_vault_in_r3_order() {
    use centraid_core::{Core, CoreConfig};

    let pkarr_relay = LocalPkarrRelay::spawn();
    let home = gateway();
    let old_dir = tempfile::tempdir().expect("old phone dir");
    let old = phone_with(old_dir.path(), |config| {
        config.with_pkarr_relays(vec![pkarr_relay.url.clone()])
    });

    // Pairing automatically publishes the encrypted `DiscoveryRecord` sealed under `k_backup`.
    pair(&old, &home);
    note(&old, "Discovery note", "restored with 24 words only");
    let photo = bytes_of("discovery photo original", 64_000);
    let photo_handle = stage(&old, owned("image/heic", &photo), &photo);
    add_asset(&old, &photo_handle, "photo");
    let thumb = bytes_of("discovery photo thumb", 4_000);
    stage(&old, thumb_of(&photo_handle, &thumb), &thumb);

    let backed = drain(&old, at_home());
    assert_eq!(backed.stopped, wire::DrainStop::Empty as i32, "{backed:?}");
    assert!(backed.acked_at_ms.is_some());
    let expected_rows = rows(old.path());
    drop(old);

    // Brand-new phone: 24 words ONLY, empty `payload`, pointing at the local Pkarr relay.
    let new_dir = tempfile::tempdir().expect("new phone dir");
    let shelf = Core::open(
        CoreConfig::new(new_dir.path().join("custody.db"))
            .opening_existing()
            .with_pkarr_relays(vec![pkarr_relay.url.clone()]),
    )
    .expect("shelf opens");
    let wire::response::Kind::Restore(restored) = ask(
        &shelf,
        wire::request::Kind::Restore(wire::RestoreRequest {
            phrase: WORDS.to_owned(),
            payload: String::new(),
            confirm_unproven: true,
            ..wire::RestoreRequest::default()
        }),
    ) else {
        panic!("restore answers");
    };
    keep_restored(&restored);
    assert_eq!(restored.vaults.len(), 1, "{restored:?}");
    let restored_path = std::path::PathBuf::from(&restored.vaults[0].path);
    assert_eq!(
        rows(&restored_path),
        expected_rows,
        "R3 phase 1: records restored immediately from 24 words only"
    );

    // Reopen restored vault and run a pass to bring back thumbnails and originals (R3 phases 2 & 3).
    let new = reopen(&restored_path);
    let after_pass = drain(&new, at_home());
    assert_eq!(
        after_pass.stopped,
        wire::DrainStop::Empty as i32,
        "{after_pass:?}"
    );
    let bytes = new.bytes().expect("content store");
    let thumb_hash = centraid_blobs::ContentHash::from_bytes(*blake3::hash(&thumb).as_bytes());
    let photo_hash = centraid_blobs::ContentHash::from_bytes(*blake3::hash(&photo).as_bytes());
    assert!(
        bytes.store().path_of(thumb_hash).expect("reads").is_some(),
        "R3 phase 2: thumbnail restored"
    );
    assert!(
        bytes.store().path_of(photo_hash).expect("reads").is_some(),
        "R3 phase 3: original restored"
    );
}

#[test]
fn an_address_that_cannot_be_published_is_not_tried_again_on_every_pass() {
    let relay = LocalPkarrRelay::refusing();
    let home = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone_with(dir.path(), |config| {
        config.with_pkarr_relays(vec![relay.url.clone()])
    });
    pair(&phone, &home);
    let paired = relay.calls();
    assert!(paired > 0, "pairing publishes the address");

    let unasked = wire::DrainRequest {
        reach_now: false,
        ..at_home()
    };
    for title in ["One", "Two", "Three"] {
        note(&phone, title, "words");
        let answer = drain(&phone, unasked);
        assert_eq!(answer.stopped, wire::DrainStop::Empty as i32, "{answer:?}");
    }
    assert_eq!(relay.calls(), paired, "it waits its turn");

    drain(&phone, at_home());
    assert!(relay.calls() > paired);
}

#[test]
fn a_stopped_pairing_ends_and_leaves_no_gateway() {
    let relay = LocalPkarrRelay::silent();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone_with(dir.path(), |config| {
        config.with_pkarr_relays(vec![relay.url.clone()])
    });
    let attempt = |attempt: u64, stop: bool| {
        try_ask(
            &phone,
            wire::request::Kind::PairPhone(wire::PairRequest {
                short_code: "K7QM-4XPD".to_owned(),
                attempt,
                stop,
                ..Default::default()
            }),
        )
    };
    std::thread::scope(|scope| {
        let pairing = scope.spawn(|| attempt(7, false));
        while relay.calls() == 0 {
            assert!(!pairing.is_finished(), "the lookup reaches the relay");
            std::thread::yield_now();
        }
        attempt(7, true).expect("a stop answers");
        assert!(matches!(
            pairing.join().expect("the attempt ends"),
            Err(CoreError::Cancelled { .. })
        ));
    });
    assert!(status(&phone).destinations.is_empty());

    attempt(8, true).expect("a stop answers");
    assert!(
        matches!(attempt(8, false), Err(CoreError::Cancelled { .. })),
        "a stop that arrives before its attempt still ends it"
    );
}

#[test]
fn a_stop_ends_only_the_attempt_it_names() {
    let home = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    let ask_with = |attempt: u64, stop: bool, credentials| {
        let wire::response::Kind::PairPhone(paired) = ask(
            &phone,
            wire::request::Kind::PairPhone(wire::PairRequest {
                payload: home.payload(),
                attempt,
                stop,
                credentials,
                ..Default::default()
            }),
        ) else {
            panic!("a pairing answers");
        };
        paired
    };
    ask_with(1, true, None);
    let paired = ask_with(2, false, None);
    assert!(paired.destination.is_some());
    assert_eq!(status(&phone).destinations.len(), 1);
}
