use crate::common;

use centraid_api_proto::core_v1 as wire;
use serde_json::json;

use common::*;

fn note(handle: &centraid_core::Handle, title: &str) {
    command(
        handle,
        "note.create",
        &json!({ "title": title, "body": "a note", "format": "plain" }),
        &format!("note:{title}"),
    );
}

fn restore_request(payload: String, confirm: bool) -> wire::RestoreRequest {
    wire::RestoreRequest {
        phrase: WORDS.to_owned(),
        payload,
        confirm_unproven: confirm,
        ..wire::RestoreRequest::default()
    }
}

fn restore_as_asked(dir: &std::path::Path, request: wire::RestoreRequest) -> wire::RestoreResponse {
    let wire::response::Kind::Restore(restored) =
        ask(&shelf(dir), wire::request::Kind::Restore(request))
    else {
        panic!("a restore answers as a restore");
    };
    keep_restored(&restored);
    restored
}

#[test]
fn a_restore_that_cannot_prove_the_newest_claims_nothing_until_the_member_says_yes() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let phone = phone(dir.path());
    pair(&phone, &gateway);
    note(&phone, "Before");
    drain(&phone, at_home());
    let epoch = gateway.writer(&vault_id()).0;
    let ledger = state(&dir.path().join("vault.db"));
    let (name, _) = ledger.device().expect("device").newest.expect("checkpoint");
    let plain = ledger.get_node(&name).expect("root cache").expect("root");
    let reference = centraid_media::sealed::records_ref(&keys().backup, &name, &plain)
        .expect("root ref")
        .try_into()
        .expect("records");
    let root = centraid_vault::backup::tree::root_of(&ledger, &reference).expect("root");
    let ranges = centraid_vault::backup::tree::ranges_of(&ledger, &root)
        .expect("ranges")
        .into_iter()
        .map(|r| *r.name.as_bytes())
        .collect::<std::collections::BTreeSet<_>>();
    assert!(!ranges.is_empty());
    let fetched_before = gateway.spawned.shared().store().knobs().get_names().len();

    let new_dir = tempfile::tempdir().expect("a directory");
    let asked = restore_as_asked(new_dir.path(), restore_request(gateway.payload(), false));
    assert!(asked.vaults.is_empty(), "nothing restored: {asked:?}");
    assert_eq!(asked.unproven_newest.len(), 1, "{asked:?}");
    assert!(asked.unproven_newest[0].taken_at_ms > 0);
    assert!(!asked.unproven_newest[0].label.is_empty());
    assert!(asked.unproven_newest[0].bytes > 0, "it says how much it is");
    assert!(asked.unproven_newest[0].elsewhere.is_empty());
    assert!(!asked.unproven_newest[0].replaces, "a phone with no vault");
    assert_eq!(gateway.writer(&vault_id()).0, epoch, "no writer moved");
    let fetched = gateway.spawned.shared().store().knobs().get_names();
    assert!(
        fetched[fetched_before..]
            .iter()
            .all(|name| !ranges.contains(name)),
        "the confirmation fetched database ranges"
    );
    assert!(
        !new_dir.path().join("vaults").exists()
            || std::fs::read_dir(new_dir.path().join("vaults"))
                .map(|mut entries| entries.next().is_none())
                .unwrap_or(true),
        "nothing was left on the phone"
    );

    let yes = restore_as_asked(new_dir.path(), restore_request(gateway.payload(), true));
    assert_eq!(yes.vaults.len(), 1, "the member said yes: {yes:?}");
    assert!(yes.unproven_newest.is_empty());
    assert_eq!(gateway.writer(&vault_id()).0, epoch + 1, "one claim");
}

#[test]
fn a_code_that_opened_the_backup_carries_the_members_yes_when_it_can_no_longer_be_looked_up() {
    use centraid_core::{Core, CoreConfig};
    use centraid_gateway::client::pkarr::{pkarr_client_with_relays, publish_short_code};
    use centraid_gateway::rules::short_code::ShortCode;

    let relay = centraid_gateway::server::harness::LocalPkarrRelay::spawn();
    let home = gateway();
    let dir = tempfile::tempdir().expect("a directory");
    let first = phone(dir.path());
    pair(&first, &home);
    note(&first, "Before");
    drain(&first, at_home());

    let code = ShortCode::generate([0x31, 0x62, 0x93, 0xC4, 0x05]);
    let pkarr = pkarr_client_with_relays(&[&relay.url]).expect("pkarr client");
    let list = |payload: &centraid_gateway::rules::payload::PairPayload| {
        home.runtime
            .block_on(publish_short_code(&code, payload, &pkarr))
            .expect("publishes the code");
    };
    let dest = tempfile::tempdir().expect("a directory");
    let look = || {
        try_ask(
            &Core::open(
                CoreConfig::new(dest.path().join("custody.db"))
                    .opening_existing()
                    .with_pkarr_relays(vec![relay.url.clone()]),
            )
            .expect("a core with no vault opens"),
            wire::request::Kind::Restore(restore_request(code.format(), false)),
        )
    };
    let real = home.spawned.pair_payload();
    let mut moved = real.clone();
    moved.addrs = vec!["127.0.0.1:1".to_owned()];
    moved.relay = None;
    list(&moved);
    let silent = look().expect_err("nobody is there");
    assert_eq!(silent.code(), wire::ErrorCode::PeerUnreachable);

    list(&real);
    let Ok(wire::response::Kind::Restore(asked)) = look() else {
        panic!("a computer that did not answer has its code looked up again");
    };
    assert_eq!(asked.unproven_newest.len(), 1, "{asked:?}");

    let yes = restore_as_asked(dest.path(), restore_request(code.format(), true));
    assert_eq!(
        yes.vaults.len(),
        1,
        "the same code carries the yes: {yes:?}"
    );
}

#[test]
fn a_refused_second_gateway_is_untouched_when_the_vault_is_restored() {
    let first = gateway();
    let second = gateway();
    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    pair(&phone, &first);
    note(&phone, "Only on the paired gateway");
    drain(&phone, at_home());
    let before = first.writer(&vault_id());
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
    assert!(
        second
            .spawned
            .shared()
            .rules(|rules| rules.pairings())
            .expect("pairings")
            .is_empty()
    );
    assert_eq!(first.writer(&vault_id()), before);
    let target = tempfile::tempdir().expect("restored phone");
    let restored = restore_as_asked(target.path(), restore_request(first.payload(), true));
    assert_eq!(restored.vaults.len(), 1, "{restored:?}");
    assert_eq!(restored.tokens.len(), 1);
    assert!(restored.unclaimed.is_empty());
    assert_eq!(first.writer(&vault_id()).0, before.0 + 1);
    assert!(
        second
            .spawned
            .shared()
            .rules(|rules| rules.pairings())
            .expect("pairings")
            .is_empty()
    );
    let restored_path = std::path::PathBuf::from(&restored.vaults[0].path);
    assert_eq!(rows(&restored_path), rows(&dir.path().join("vault.db")));
    assert_eq!(status(&reopen(&restored_path)).destinations.len(), 1);
}

#[test]
fn an_unreachable_only_gateway_claims_nothing_and_restore_retries_once() {
    let gateway = gateway();
    let dir = tempfile::tempdir().expect("phone");
    let phone = phone(dir.path());
    pair(&phone, &gateway);
    note(&phone, "Before disconnect");
    drain(&phone, at_home());
    let before = gateway.writer(&vault_id());
    let target = tempfile::tempdir().expect("restored phone");
    gateway.cable().cut();
    assert!(try_restore(target.path(), &gateway.payload()).is_err());
    assert_eq!(gateway.writer(&vault_id()), before);
    gateway.cable().mend();
    let restored = restore_as_asked(target.path(), restore_request(gateway.payload(), true));
    assert_eq!(restored.vaults.len(), 1, "{restored:?}");
    assert_eq!(gateway.writer(&vault_id()).0, before.0 + 1);
    let old = try_drain(&phone, at_home()).expect_err("the old phone is fenced");
    assert_eq!(old.code(), wire::ErrorCode::VaultMoved);
}

#[test]
fn accepting_a_changed_checkpoint_requires_a_new_confirmation() {
    let home = gateway();
    let dir = tempfile::tempdir().unwrap();
    let original = phone(dir.path());
    pair(&original, &home);
    note(&original, "First checkpoint");
    drain(&original, at_home());
    let dest = tempfile::tempdir().unwrap();
    let first = restore_as_asked(dest.path(), restore_request(home.payload(), false));
    let consent = first.unproven_newest[0].consent.clone().unwrap();
    note(&original, "Changed checkpoint");
    drain(&original, at_home());
    let epoch = home.writer(&vault_id()).0;
    let retry = restore_as_asked(
        dest.path(),
        wire::RestoreRequest {
            consents: vec![consent.clone()],
            ..restore_request(home.payload(), true)
        },
    );
    assert!(retry.vaults.is_empty());
    assert_eq!(retry.unproven_newest.len(), 1);
    assert_ne!(
        retry.unproven_newest[0]
            .consent
            .as_ref()
            .unwrap()
            .newest_root,
        consent.newest_root
    );
    assert_eq!(home.writer(&vault_id()).0, epoch);
    let current = retry.unproven_newest[0].consent.clone().unwrap();
    let took = restore_as_asked(
        dest.path(),
        wire::RestoreRequest {
            consents: vec![current],
            ..restore_request(home.payload(), true)
        },
    );
    assert_eq!(took.vaults.len(), 1);
}

fn found(dir: &std::path::Path) -> wire::PhraseFound {
    let answer = ask(
        &shelf(dir),
        wire::request::Kind::Phrase(wire::PhraseRequest {
            op: Some(wire::phrase_request::Op::Here(wire::PhraseHere {
                words: WORDS.split(' ').map(str::to_owned).collect(),
                seed: None,
            })),
        }),
    );
    let wire::response::Kind::Phrase(wire::PhraseResponse {
        answer: Some(wire::phrase_response::Answer::Found(found)),
    }) = answer
    else {
        panic!("a phrase answers as a phrase: {answer:?}");
    };
    found
}

#[test]
fn a_phone_that_holds_the_vault_asks_its_own_device_and_needs_no_code() {
    let home = gateway();
    let made = tempfile::tempdir().expect("the first phone");
    let first = phone(made.path());
    pair(&first, &home);
    note(&first, "Kept");
    drain(&first, at_home());

    let dir = tempfile::tempdir().expect("this phone");
    assert_eq!(found(dir.path()), wire::PhraseFound::default());
    let restored = restore_as_asked(dir.path(), restore_request(home.payload(), true));
    assert_eq!(restored.vaults.len(), 1, "{restored:?}");
    let row = state(std::path::Path::new(&restored.vaults[0].path))
        .paired_gateway()
        .expect("reads")
        .expect("paired");
    assert!(row.reach_ms.is_some(), "it answered the restore: {row:?}");

    let here = found(dir.path());
    assert!(here.vault);
    let device = here.device.expect("its own device");
    assert!(!device.is_empty());
    let asked = restore_as_asked(dir.path(), restore_request(String::new(), false));
    assert_eq!(asked.unproven_newest.len(), 1, "{asked:?}");
    assert_eq!(asked.unproven_newest[0].label, device);
    assert!(asked.unproven_newest[0].replaces);

    home.cable().cut();
    assert!(try_restore(dir.path(), "").is_err());
}

#[test]
fn a_newer_backup_is_spoken_of_only_when_another_known_device_is_silent_or_holds_one() {
    let known = gateway();
    let other = gateway();
    let made = tempfile::tempdir().expect("the phone that made the vault");
    let first = phone(made.path());
    pair(&first, &known);
    note(&first, "Kept");
    drain(&first, at_home());
    let dir = tempfile::tempdir().expect("this phone");
    let restored = restore_as_asked(dir.path(), restore_request(known.payload(), true));
    assert_eq!(restored.vaults.len(), 1, "{restored:?}");

    let elsewhere = tempfile::tempdir().expect("a phone paired with the other device");
    let second = phone(elsewhere.path());
    pair(&second, &other);
    note(&second, "Also kept");
    drain(&second, at_home());

    let ask_other = || {
        let asked = restore_as_asked(dir.path(), restore_request(other.payload(), false));
        assert_eq!(asked.unproven_newest.len(), 1, "{asked:?}");
        asked.unproven_newest[0].elsewhere.clone()
    };
    assert!(ask_other().is_empty(), "it answered with an older backup");
    let asked = restore_as_asked(dir.path(), restore_request(known.payload(), false));
    assert!(asked.unproven_newest[0].elsewhere.is_empty());

    known.cable().cut();
    let silent = ask_other();
    assert_eq!(silent.len(), 1);
    assert_eq!(Some(silent[0].name.clone()), found(dir.path()).device);
    assert_eq!(silent[0].newer_ms, 0);
}

#[test]
fn a_direct_offer_still_warns_about_a_newer_discovered_copy_without_claiming_either() {
    use centraid_core::{Core, CoreConfig};
    use centraid_gateway::server::harness::LocalPkarrRelay;

    let old = gateway();
    let newer = gateway();
    let relay = LocalPkarrRelay::spawn();
    let original = tempfile::tempdir().expect("first phone");
    let first = phone(original.path());
    pair(&first, &old);
    note(&first, "First copy");
    drain(&first, at_home());

    let replacement = tempfile::tempdir().expect("replacement phone");
    let second = phone_with(replacement.path(), |config| {
        config.with_pkarr_relays(vec![relay.url.clone()])
    });
    pair(&second, &newer);
    note(&second, "Newer copy");
    drain(&second, at_home());

    let before = [old.writer(&vault_id()), newer.writer(&vault_id())];
    let dest = tempfile::tempdir().expect("fresh phone");
    let blank = Core::open(
        CoreConfig::new(dest.path().join("custody.db"))
            .opening_existing()
            .with_pkarr_relays(vec![relay.url.clone()]),
    )
    .expect("empty phone opens");
    let wire::response::Kind::Restore(offer) = ask(
        &blank,
        wire::request::Kind::Restore(restore_request(old.payload(), false)),
    ) else {
        panic!("expected a restore offer");
    };
    assert_eq!(offer.unproven_newest.len(), 1);
    let alternatives = &offer.unproven_newest[0].elsewhere;
    assert_eq!(alternatives.len(), 1);
    assert!(alternatives[0].newer_ms > 0);
    assert_eq!([old.writer(&vault_id()), newer.writer(&vault_id())], before);
}
