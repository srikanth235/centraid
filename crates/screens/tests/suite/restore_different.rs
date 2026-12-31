//! A backup of another vault than the one on this phone (#1301, owner ruling 2026-12-24): the
//! member is asked once or stopped, the restored vault takes the other's place, and wherever the
//! process dies one whole vault opens. A real gateway holds both vaults' backups.

use std::path::{Path, PathBuf};

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_core::vaults::Vaults;
use centraid_screens::custody::{routes, secrets};
use centraid_screens::testing::FakeShell;
use centraid_screens::vault::{Found, Restored};
use wire::vault_here::Stop;
use wire::words_enter_event::Kind as K;

use crate::backup_survives_restart::{
    Gateway, Look, drain_when_free, gateway, launched, pair, status, until,
};
use crate::vault_support::*;
use crate::words_support::{owner_checked, words_a, words_b};

const JOURNAL: &str = "shelf.replacing";

fn seed_of(words: &[String]) -> String {
    let phrase = centraid_identity::RecoveryPhrase::parse(&words.join(" ")).expect("a phrase");
    centraid_screens::custody::door::to_hex(phrase.seed().as_bytes())
}

fn note(core: &Handle, title: &str) {
    core.command(
        "note.create",
        &serde_json::json!({ "title": title, "body": "a note" }),
        title,
    )
    .expect("a note is written");
}

fn holds(core: &Handle, title: &str) -> bool {
    core.with_vault(|vault| {
        Ok(vault.read(|db| Ok(centraid_vault::testdoor::live_entities_titled(db, title)))?)
    })
    .expect("the notes read")
        > 0
}

fn front(phone: &Phone) -> (String, Handle) {
    let id = phone.shelf.foreground_id().expect("a vault is in front");
    let core = phone.shelf.core_of(&id).expect("it is open");
    (id, core)
}

fn made(dir: &Path, words: &[String]) -> Phone {
    let mut phone = Phone::standard(dir);
    phone
        .shell
        .synced
        .insert(secrets::SEED_KEY.to_owned(), seed_of(words));
    phone
        .shell
        .device
        .insert(secrets::LOCAL_WORDS.to_owned(), words.join(" "));
    phone.launch();
    let found = phone.shelf.found(None, "My vault");
    assert!(matches!(found.value, Found::Made(_)), "{:?}", found.value);
    phone.apply(&found.writes);
    let (id, _) = front(&phone);
    let shell = phone.shell.clone();
    drop(phone);
    launched(dir, &id, shell)
}

fn save_the_key(phone: &mut Phone) {
    phone.apply(&[secrets::VaultSecrets::mark_words_saved()]);
}

fn back_up(phone: &mut Phone) {
    let (_, core) = front(phone);
    drain_when_free(phone, &core);
    let status = status(&core);
    assert_eq!(
        (status.pending_writes, status.pending_bytes),
        (0, 0),
        "{status:?}"
    );
}

/// The other vault: made on a phone that is gone, with a note in its backup.
fn their_backup(gateway: &Gateway) {
    let dir = scratch();
    let mut phone = made(&dir, &words_b());
    note(&front(&phone).1, "In their backup");
    pair(&mut phone, &gateway.payload());
    back_up(&mut phone);
}

/// The phone in hand: its own vault with two notes, paired and backed up, the key saved.
fn mine(gateway: &Gateway, dir: &Path) -> Phone {
    let mut phone = made(dir, &words_a());
    let (_, core) = front(&phone);
    core.command(
        "vault.rename",
        &serde_json::json!({ "name": "My vault" }),
        "name",
    )
    .expect("a name");
    note(&core, "Mine");
    note(&core, "Mine too");
    pair(&mut phone, &gateway.payload());
    back_up(&mut phone);
    save_the_key(&mut phone);
    phone
}

fn page(phone: &Phone, at: u64) -> wire::WordsEnterState {
    match &phone.driver.view(at).kind {
        Some(wire::view_state::Kind::WordsEnter(state)) => state.clone(),
        other => panic!("not the restore page: {other:?}"),
    }
}

fn tap(phone: &mut Phone, at: u64, kind: K) {
    phone.driver.send(
        at,
        wire::screen_event::Kind::WordsEnter(wire::WordsEnterEvent { kind: Some(kind) }),
    );
    phone.driver.serve(&mut phone.shell);
}

/// Wait for the restore that runs: the page it stops at, or `None` once it has closed itself.
fn answered(phone: &mut Phone, at: u64) -> Option<wire::WordsEnterState> {
    until(phone, |phone| {
        let Some(view) = phone.driver.views.get(&at) else {
            return Look::Ready(None);
        };
        match &view.kind {
            Some(wire::view_state::Kind::WordsEnter(state)) if state.finished => Look::Ready(None),
            Some(wire::view_state::Kind::WordsEnter(state))
                if state.phase == wire::words_enter_state::Phase::Working as i32 =>
            {
                Look::Busy
            }
            Some(wire::view_state::Kind::WordsEnter(state)) => Look::Ready(Some(state.clone())),
            other => panic!("not the restore page: {other:?}"),
        }
    })
}

/// Type `words` and the gateway's code into the restore page and start it, past the owner check.
fn restore_typed(
    phone: &mut Phone,
    words: &[String],
    payload: &str,
) -> (u64, Option<wire::WordsEnterState>) {
    let at = phone.driver.push("home", routes::restore());
    phone.driver.serve(&mut phone.shell);
    if page(phone, at).another_label == "Use a code instead" {
        tap(phone, at, K::Another(wire::WordsAnother {}));
    }
    if !page(phone, at).words_label.is_empty() {
        tap(phone, at, K::UseWords(wire::WordsUseWords {}));
    }
    tap(
        phone,
        at,
        K::Typed(wire::WordsWordTyped {
            position: 1,
            text: words.join(" "),
        }),
    );
    tap(
        phone,
        at,
        K::Scanned(wire::WordsScanned {
            payload: payload.to_owned(),
        }),
    );
    let stopped = started(phone, at);
    (at, stopped)
}

/// Start the restore on page `at`, past the owner check, and wait for it.
fn started(phone: &mut Phone, at: u64) -> Option<wire::WordsEnterState> {
    tap(phone, at, K::Primary(wire::WordsPrimary {}));
    let asked = phone
        .driver
        .effects
        .iter()
        .position(|request| {
            request.instance == at
                && matches!(
                    request.effect.as_ref().and_then(|effect| effect.kind.as_ref()),
                    Some(wire::effect::Kind::OwnerCheck(check)) if !check.cancel
                )
        })
        .expect("a restore asks the owner check");
    let asked = phone.driver.effects.remove(asked);
    phone.driver.effects.insert(0, asked);
    phone
        .driver
        .answer_effect(owner_checked(wire::owner_checked::Outcome::Succeeded));
    phone.driver.serve(&mut phone.shell);
    answered(phone, at)
}

fn agree(phone: &mut Phone, at: u64) -> Option<wire::WordsEnterState> {
    tap(phone, at, K::Primary(wire::WordsPrimary {}));
    answered(phone, at)
}

fn settle(phone: &mut Phone) {
    until(phone, |phone| {
        if phone.dir.join(JOURNAL).exists() {
            Look::Idle("a removed vault still has something here".to_owned())
        } else {
            Look::Ready(())
        }
    });
}

fn restore_as_asked(
    phone: &Phone,
    words: &[String],
    payload: &str,
    replace_here: &str,
) -> wire::RestoreResponse {
    let mut request = wire::RestoreRequest {
        phrase: words.join(" "),
        payload: payload.to_owned(),
        confirm_unproven: true,
        replace_here: replace_here.to_owned(),
        ..Default::default()
    };
    let mut saved = Vec::new();
    loop {
        let answer = phone
            .driver
            .handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Restore(request.clone())),
            })
            .expect("the restore answers");
        let Some(wire::response::Kind::Restore(answer)) = answer.kind else {
            panic!("a restore answers as a restore");
        };
        if answer.credentials_to_store.is_empty() {
            return answer;
        }
        saved.extend(answer.credentials_to_store);
        request.credentials = Some(wire::WriterCredentials {
            saved: saved.clone(),
        });
    }
}

fn relaunched(dir: &Path, id: &str, shell: FakeShell) -> Phone {
    let mut phone = Phone::standard(dir);
    phone.shell = shell;
    phone.launch();
    until(&mut phone, |phone| {
        if phone.shelf.foreground_id().as_deref() == Some(id) {
            Look::Ready(())
        } else {
            Look::Idle(format!("in front is {:?}", phone.shelf.foreground_id()))
        }
    });
    phone
}

/// The app deleted and installed again: nothing on disk, the phone's key stores as they were.
fn reinstalled(dir: &Path, shell: FakeShell) -> Phone {
    let mut phone = Phone::standard(dir);
    phone.shell = shell;
    phone.launch();
    phone
}

/// "Get started" on the welcome page, and the launch after it.
fn get_started(mut phone: Phone, dir: &Path) -> Phone {
    phone.driver.push("home", routes::make());
    phone.driver.serve(&mut phone.shell);
    let (id, _) = front(&phone);
    let shell = phone.shell.clone();
    drop(phone);
    relaunched(dir, &id, shell)
}

fn words_of_the_vault_here(phone: &Phone) -> Vec<String> {
    let (id, _) = front(phone);
    match phone.secrets.own_seed_of(&id) {
        Some(own) => phone.secrets.own_words(&own),
        None => phone.secrets.words(),
    }
    .expect("its words are on the phone")
}

fn copied(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a directory");
    for entry in std::fs::read_dir(from).expect("a listing").flatten() {
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copied(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).expect("a copy");
        }
    }
}

fn tokens_of(phone: &Phone, identity: &str) -> usize {
    let device = phone.shell.device.keys();
    device.filter(|key| key.contains(identity)).count()
}

fn home_of(core: &Handle) -> PathBuf {
    core.path().parent().expect("a directory").to_path_buf()
}

#[test]
fn a_backed_up_vault_is_replaced_after_one_question_and_comes_back_with_its_own_key() {
    let gateway = gateway();
    their_backup(&gateway);
    let dir = scratch();
    let mut phone = mine(&gateway, &dir);
    let (mine_id, core) = front(&phone);
    let mine_home = home_of(&core);
    let mine_identity = core.vault_hex().expect("keyed");
    keep_login(&core, "Login of mine");
    drop(core);
    assert_eq!(phone.say_fill_key([1; 32]), wire::LockerFillCopied::Kept);
    assert!(
        phone
            .fill_copy([1; 32])
            .is_some_and(|copy| copy.contains("Login of mine"))
    );
    back_up(&mut phone);

    let (at, asked) = restore_typed(&mut phone, &words_b(), &gateway.payload());
    let asked = asked.expect("a different vault is asked about");
    assert_eq!(asked.title, "Replace the vault on this phone?");
    assert!(
        asked
            .body
            .starts_with("This replaces the vault here. Its backup stays on ")
            && asked.body.ends_with(" and needs its own recovery key."),
        "{}",
        asked.body
    );
    assert_eq!(asked.footer, "On this phone: 2 notes");
    assert_eq!(asked.primary_label, "Replace and restore");
    assert!(asked.primary_enabled && !asked.primary_destructive);
    assert_eq!(asked.secondary_label, "Cancel");
    assert_eq!(asked.another_label, "");
    assert_eq!(asked.offer_rows.len(), 1, "the backup that was found");
    assert_eq!(phone.ids(), std::slice::from_ref(&mine_id));

    let after = agree(&mut phone, at);
    assert!(after.is_none(), "{after:?}");
    let (theirs, core) = front(&phone);
    assert_ne!(theirs, mine_id);
    assert!(holds(&core, "In their backup") && !holds(&core, "Mine"));
    assert_eq!(
        phone.ids(),
        std::slice::from_ref(&theirs),
        "one vault is here"
    );
    assert!(!mine_home.exists());
    assert!(
        phone.fill_copy([1; 32]).is_none(),
        "nothing of the one that left is filled"
    );
    assert_eq!(phone.say_fill_key([1; 32]), wire::LockerFillCopied::NewKey);
    assert_eq!(phone.say_fill_key([2; 32]), wire::LockerFillCopied::Kept);
    assert!(
        phone
            .fill_copy([2; 32])
            .is_some_and(|copy| !copy.contains("Login of mine"))
    );

    settle(&mut phone);
    assert_eq!(tokens_of(&phone, &mine_identity), 0);
    assert_eq!(tokens_of(&phone, &mine_id), 0, "nor its place in the list");
    assert!(!phone.shell.device.contains_key(secrets::LOCAL_WORDS));
    assert!(!phone.shell.device.contains_key(secrets::WORDS_SAVED));
    assert!(
        phone.shell.synced.contains_key(secrets::SEED_KEY),
        "another phone may read it"
    );
    assert_eq!(
        phone.shell.synced.len(),
        3,
        "with the restored one's seed and the list of one"
    );
    assert!(phone.secrets.key_held() && phone.secrets.key_saved());
    assert!(phone.secrets.key_words_here() && !phone.secrets.needs_a_saved_copy());

    // THE RESTORED VAULT IS THE ONE THAT OPENS, keyed, and it backs up from here.
    let shell = phone.shell.clone();
    drop(core);
    drop(phone);
    let mut phone = relaunched(&dir, &theirs, shell);
    assert!(phone.held(&theirs).keyed);
    note(&front(&phone).1, "Written after");
    back_up(&mut phone);

    // AND THE ONE THAT LEFT COMES BACK WITH ITS OWN KEY.
    let (at, asked) = restore_typed(&mut phone, &words_a(), &gateway.payload());
    assert_eq!(
        asked.expect("asked again").title,
        "Replace the vault on this phone?"
    );
    let after = agree(&mut phone, at);
    assert!(after.is_none(), "{after:?}");
    let (back, core) = front(&phone);
    assert_eq!(back, mine_id);
    assert!(holds(&core, "Mine") && holds(&core, "Mine too"));
    settle(&mut phone);
    assert_eq!(phone.ids(), [mine_id]);
    assert_eq!(phone.shell.synced.len(), 3, "neither key was lost");
}

#[test]
fn a_named_vault_is_said_by_its_name() {
    let gateway = gateway();
    their_backup(&gateway);
    let dir = scratch();
    let mut phone = mine(&gateway, &dir);
    let (id, _) = front(&phone);
    assert!(phone.shelf.rename(&id, "Home"));
    back_up(&mut phone);
    let (_, asked) = restore_typed(&mut phone, &words_b(), &gateway.payload());
    assert_eq!(asked.expect("asked").footer, "On this phone: Home");
}

#[test]
fn a_vault_nobody_used_gives_way_without_a_question_of_its_own() {
    let gateway = gateway();
    their_backup(&gateway);
    let dir = scratch();
    let mut phone = made(&dir, &words_a());
    let (mine_id, core) = front(&phone);
    let mine_home = home_of(&core);
    drop(core);
    let (at, asked) = restore_typed(&mut phone, &words_b(), &gateway.payload());
    let asked = asked.expect("the backup found is still shown");
    assert_eq!(asked.title, "Restore this backup?");
    assert_eq!(asked.footer, "");
    let after = agree(&mut phone, at);
    assert!(after.is_none(), "{after:?}");
    let (theirs, core) = front(&phone);
    assert!(holds(&core, "In their backup"));
    settle(&mut phone);
    assert_eq!(phone.ids(), [theirs]);
    assert!(!mine_home.exists());
    assert!(!phone.shell.synced.contains_key(secrets::SEED_KEY));
    assert_ne!(phone.shelf.foreground_id(), Some(mine_id));
}

#[test]
fn the_replacement_warning_keeps_other_kinds_in_order_and_cycle_private() {
    use crate::room_support::command;
    use centraid_vault::clock::{Ids as _, SeededIds};
    use serde_json::json;

    let dir = scratch();
    let phone = made(&dir, &words_a());
    let ids = SeededIds::new("held-kinds");
    let (_, core) = front(&phone);
    let theirs = phone.dir.join("vault-elsewhere");
    let here = || phone.shelf.vault_here(std::slice::from_ref(&theirs));
    assert!(here().is_none());
    command(
        &core,
        "cycle_day.add",
        json!({"id": ids.next(), "day": "2026-11-26", "bleeding": "medium"}),
        "private",
    );
    let private = here().expect("a vault with private entries must not be replaced silently");
    assert_eq!(private.stop(), Stop::NoBackup);
    assert!(private.held.iter().all(|row| row.kind != "cycle_day"));
    command(
        &core,
        "medicine.add",
        json!({"id": ids.next(), "title": "Example", "zone": "UTC", "plan": {
            "starts_on": "2026-01-01", "dose": "1 tablet", "rule": "FREQ=DAILY", "times": ["08:00"]
        }}),
        "medicine",
    );
    note(&core, "First");
    note(&core, "Second");
    let inventory = here().expect("the vault still needs a backup").held;
    assert!(inventory.windows(2).all(|pair| pair[0].kind < pair[1].kind));
    assert_eq!(
        inventory
            .iter()
            .filter(|row| matches!(row.kind.as_str(), "cycle_day" | "medicine" | "note"))
            .map(|row| (row.kind.as_str(), row.count))
            .collect::<Vec<_>>(),
        [("medicine", 1), ("note", 2)]
    );
}

fn stopped_at(phone: &mut Phone, gateway: &Gateway) -> (u64, wire::WordsEnterState) {
    let before = front(phone).0;
    let (at, stopped) = restore_typed(phone, &words_b(), &gateway.payload());
    let stopped = stopped.expect("it stops");
    assert!(stopped.cells.is_empty() && stopped.offer_rows.is_empty());
    assert_eq!(stopped.another_label, "", "no way round");
    assert_eq!(stopped.secondary_label, "Cancel");
    assert!(stopped.primary_enabled && !stopped.primary_destructive);
    assert_eq!(phone.ids(), [before]);
    assert!(!phone.dir.join(JOURNAL).exists());
    (at, stopped)
}

fn opened(phone: &Phone, at: u64) -> String {
    phone
        .driver
        .effects
        .iter()
        .filter(|request| request.instance == at)
        .find_map(|request| match request.effect.as_ref()?.kind.as_ref()? {
            wire::effect::Kind::OpenRoute(open) => open.route.clone(),
            _ => None,
        })
        .expect("another page opens")
        .screen
}

#[test]
fn changes_no_backup_has_stop_the_restore() {
    let gateway = gateway();
    let theirs = crate::backup_survives_restart::gateway();
    their_backup(&theirs);
    let dir = scratch();
    let mut phone = mine(&gateway, &dir);
    let (_, core) = front(&phone);
    gateway.cut();
    note(&core, "Never sent");
    let (at, stopped) = stopped_at(&mut phone, &theirs);
    assert_eq!(stopped.title, "Back up this phone first");
    assert_eq!(
        stopped.body,
        "1 item on this phone isn’t backed up yet. Back it up, then start the restore again."
    );
    assert_eq!(stopped.primary_label, "Back up now");
    tap(&mut phone, at, K::Primary(wire::WordsPrimary {}));
    assert_eq!(opened(&phone, at), "backup.home");

    // ONCE THAT BACKUP IS DONE the restore, started again, is the one question.
    gateway.mend();
    back_up(&mut phone);
    let (_, asked) = restore_typed(&mut phone, &words_b(), &theirs.payload());
    assert_eq!(
        asked.expect("asked").title,
        "Replace the vault on this phone?"
    );
}

#[test]
fn a_vault_with_no_backup_stops_the_restore() {
    let gateway = gateway();
    their_backup(&gateway);
    let dir = scratch();
    let mut phone = made(&dir, &words_a());
    save_the_key(&mut phone);
    note(&front(&phone).1, "Mine");
    let (at, stopped) = stopped_at(&mut phone, &gateway);
    assert_eq!(stopped.title, "Back up this phone first");
    assert_eq!(
        stopped.body,
        "The vault on this phone has no backup. Set one up, then start the restore again."
    );
    assert_eq!(stopped.primary_label, "Set up backup");
    tap(&mut phone, at, K::Primary(wire::WordsPrimary {}));
    assert_eq!(opened(&phone, at), "pair.laptop");
}

#[test]
fn a_key_nobody_saved_stops_the_restore() {
    let gateway = gateway();
    their_backup(&gateway);
    let dir = scratch();
    let mut phone = mine(&gateway, &dir);
    let drop_it = secrets::VaultSecrets::mark_words_saved();
    phone.shell.device.remove(secrets::WORDS_SAVED);
    phone.apply(&[wire::SecretOp {
        op: wire::secret_op::Op::Delete as i32,
        value: Vec::new(),
        ..drop_it
    }]);
    let (at, stopped) = stopped_at(&mut phone, &gateway);
    assert_eq!(stopped.title, "Save your recovery key first");
    assert_eq!(
        stopped.body,
        "The recovery key for the vault here was never saved. Without it, that backup can’t be \
         opened."
    );
    assert_eq!(stopped.primary_label, "Show recovery key");
    tap(&mut phone, at, K::Primary(wire::WordsPrimary {}));
    assert_eq!(opened(&phone, at), "words.show");
}

#[test]
fn a_state_that_cannot_be_read_counts_as_not_backed_up() {
    let gateway = gateway();
    their_backup(&gateway);
    let dir = scratch();
    let phone = mine(&gateway, &dir);
    let (id, core) = front(&phone);
    let ledger = home_of(&core).join("vault.state.db");
    assert!(ledger.exists(), "the backup's ledger");
    let spoil = centraid_vault::rusqlite::Connection::open(&ledger).expect("the ledger opens");
    spoil
        .execute_batch("ALTER TABLE gateway RENAME TO gone;")
        .expect("the ledger is spoiled");
    let theirs = phone.dir.join("vault-elsewhere");
    let here = phone
        .shelf
        .vault_here(std::slice::from_ref(&theirs))
        .expect("it stops");
    assert_eq!((here.stop(), here.items), (Stop::Unsent, None));
    let refused = phone.shelf.make_room(&theirs, &id).expect("it answers");
    assert_eq!(refused.expect("it stops").stop(), Stop::Unsent);
    assert!(!phone.dir.join(JOURNAL).exists());
}

fn backup_card(phone: &mut Phone) -> wire::BackupCard {
    let at = phone
        .driver
        .push("home", centraid_screens::backup::routes::home());
    until(phone, |phone| match &phone.driver.view(at).kind {
        Some(wire::view_state::Kind::BackupHome(wire::BackupHomeState {
            body: Some(wire::backup_home_state::Body::Data(data)),
            ..
        })) => Look::Ready(data.card.clone().expect("a card")),
        Some(wire::view_state::Kind::BackupHome(_)) => Look::Busy,
        other => panic!("not the backup page: {other:?}"),
    })
}

#[test]
fn a_damaged_backup_record_stops_another_vaults_restore_until_backup_is_set_up_again() {
    let gateway = gateway();
    their_backup(&gateway);
    let dir = scratch();
    let phone = mine(&gateway, &dir);
    let (id, core) = front(&phone);
    let record = home_of(&core).join("vault.state.db");
    let shell = phone.shell.clone();
    drop((core, phone));
    centraid_vault::pagesource::fold_wal(&record).expect("the backup record is checkpointed");
    let mut bytes = std::fs::read(&record).expect("the record");
    bytes[..4096].fill(0xa5);
    std::fs::write(&record, &bytes).expect("it is damaged");

    let mut phone = relaunched(&dir, &id, shell);
    let card = backup_card(&mut phone);
    assert_eq!(card.title, "Set up backup again");
    assert_eq!(
        card.sentence,
        "This phone can’t read its backup record. Your vault is fine."
    );
    assert_eq!(card.action_label, "Set up backup");
    let (_, stopped) = restore_typed(&mut phone, &words_b(), &gateway.payload());
    let stopped = stopped.expect("it stops");
    assert_eq!(
        stopped.body,
        "The vault on this phone has no backup. Set one up, then start the restore again."
    );
    assert_ne!(stopped.primary_label, "Replace anyway");
    let theirs = phone.dir.join("vault-elsewhere");
    let refused = phone.shelf.make_room(&theirs, &id).expect("it answers");
    assert_eq!(refused.expect("it stops").stop(), Stop::NoBackup);
    assert!(!phone.dir.join(JOURNAL).exists());
    assert_eq!(std::fs::read(&record).expect("reads"), bytes);

    pair(&mut phone, &gateway.payload());
    back_up(&mut phone);
    let (still, core) = front(&phone);
    assert_eq!(still, id);
    assert!(holds(&core, "Mine") && holds(&core, "Mine too"));
    assert_eq!(backup_card(&mut phone).title, "Backed up");
    let here = phone
        .shelf
        .vault_here(std::slice::from_ref(&theirs))
        .expect("it asks");
    assert_eq!(here.stop(), Stop::Unspecified, "it may be replaced now");
}

#[test]
fn a_change_after_the_question_stops_the_restore_before_the_claim() {
    let gateway = gateway();
    let theirs = crate::backup_survives_restart::gateway();
    their_backup(&theirs);
    let dir = scratch();
    let mut phone = mine(&gateway, &dir);
    let (id, core) = front(&phone);
    let (at, asked) = restore_typed(&mut phone, &words_b(), &theirs.payload());
    assert_eq!(
        asked.expect("asked").title,
        "Replace the vault on this phone?"
    );
    gateway.cut();
    note(&core, "In between");
    let stopped = agree(&mut phone, at).expect("it stops");
    assert_eq!(stopped.title, "Back up this phone first");
    assert_eq!(phone.ids(), std::slice::from_ref(&id));
    assert!(holds(&core, "In between"));

    // THE YES IS JUDGED AGAIN RIGHT BEFORE THE CLAIM, whatever was answered before.
    let theirs = phone.dir.join("vault-elsewhere");
    assert_eq!(
        phone
            .shelf
            .make_room(&theirs, &id)
            .expect("it answers")
            .expect("it stops")
            .stop(),
        Stop::Unsent
    );
    gateway.mend();
    back_up(&mut phone);
    let unasked = phone.shelf.make_room(&theirs, "").expect("it answers");
    assert_eq!(unasked.expect("it asks").stop(), Stop::Unspecified);
    assert!(!phone.dir.join(JOURNAL).exists());
    assert!(
        phone
            .shelf
            .make_room(&theirs, &id)
            .expect("it answers")
            .is_none()
    );
    assert!(phone.dir.join(JOURNAL).exists());
}

#[test]
fn a_change_after_the_claim_keeps_the_vault_here_and_gives_the_restored_one_up() {
    let gateway = gateway();
    let theirs = crate::backup_survives_restart::gateway();
    their_backup(&theirs);
    let dir = scratch();
    let mut phone = mine(&gateway, &dir);
    let (id, core) = front(&phone);
    let answer = restore_as_asked(&phone, &words_b(), &theirs.payload(), &id);
    assert_eq!(answer.vaults.len(), 1, "{answer:?}");
    gateway.cut();
    let own = phone
        .secrets
        .keep_own_seed("0123456789abcdef", &seed_of(&words_b()), "", true);
    phone.apply(&own.first());
    note(&core, "After the claim");
    drop(core);
    let record = Restored {
        path: answer.vaults[0].path.clone(),
        index: 0,
        own: Some("0123456789abcdef".to_owned()),
    };
    assert_eq!(phone.adopt_restored(std::slice::from_ref(&record)).value, 0);
    let (still, core) = front(&phone);
    assert_eq!(still, id);
    assert!(holds(&core, "After the claim") && holds(&core, "Mine"));
    let keeper: &dyn centraid_screens::custody::keeper::Keeper = &*phone.shelf;
    assert!(keeper.take_back(), "the restored one was still waiting");
    assert!(!Path::new(&record.path).exists());
    assert!(!phone.dir.join(JOURNAL).exists());
    note(&core, "And it goes on");
}

#[test]
fn a_kill_before_the_claim_or_after_it_leaves_the_vault_here_whole_and_in_front() {
    let gateway = gateway();
    their_backup(&gateway);
    let dir = scratch();
    let phone = mine(&gateway, &dir);
    let (id, core) = front(&phone);
    drop(core);
    let theirs = dir.join("vault-elsewhere");
    assert!(
        phone
            .shelf
            .make_room(&theirs, &id)
            .expect("it answers")
            .is_none()
    );
    let shell = phone.shell.clone();
    drop(phone);
    assert!(dir.join(JOURNAL).exists());
    let phone = relaunched(&dir, &id, shell);
    assert!(!dir.join(JOURNAL).exists());
    assert!(holds(&front(&phone).1, "Mine"));

    let answer = restore_as_asked(&phone, &words_b(), &gateway.payload(), &id);
    let laid = PathBuf::from(&answer.vaults[0].path);
    assert!(laid.exists() && dir.join(JOURNAL).exists());
    let shell = phone.shell.clone();
    drop(phone);
    let mut phone = relaunched(&dir, &id, shell);
    assert_eq!(
        phone.ids(),
        std::slice::from_ref(&id),
        "never two, one unreachable"
    );
    assert!(!laid.exists() && !dir.join(JOURNAL).exists());
    assert!(holds(&front(&phone).1, "Mine"));

    // RESTORING AGAIN FINISHES IT.
    let (at, asked) = restore_typed(&mut phone, &words_b(), &gateway.payload());
    assert_eq!(
        asked.expect("asked").title,
        "Replace the vault on this phone?"
    );
    let after = agree(&mut phone, at);
    assert!(after.is_none(), "{after:?}");
    assert!(holds(&front(&phone).1, "In their backup"));
}

#[test]
fn a_kill_during_the_removal_is_finished_by_the_next_launch() {
    let gateway = gateway();
    their_backup(&gateway);
    let dir = scratch();
    let mut phone = mine(&gateway, &dir);
    let (id, core) = front(&phone);
    let home = home_of(&core);
    let identity = core.vault_hex().expect("keyed");
    drop(core);
    let answer = restore_as_asked(&phone, &words_b(), &gateway.payload(), &id);
    let entry = "0123456789abcdef";
    let own = phone
        .secrets
        .keep_own_seed(entry, &seed_of(&words_b()), "", true);
    phone.apply(&own.first());
    let aside = scratch();
    copied(&home, &aside.join("kept"));
    let adopted = phone.adopt_restored(&[Restored {
        path: answer.vaults[0].path.clone(),
        index: 0,
        own: Some(entry.to_owned()),
    }]);
    assert_eq!(adopted.value, 1);
    let theirs = front(&phone).0;
    assert!(!home.exists());
    // THE PROCESS DIES with the removal half done: the files are still there, and so are the keys.
    let mut shell = phone.shell.clone();
    drop(phone);
    copied(&aside.join("kept"), &home);
    std::fs::write(dir.join("shelf.foreground"), &id).expect("the old front");
    assert!(dir.join(JOURNAL).exists());
    assert!(shell.synced.contains_key(secrets::SEED_KEY));

    // THE STORES REFUSE FOR A WHILE: the vault is gone all the same, and its keys go later.
    shell.synced_works = false;
    shell.refuse_device_writes = true;
    let phone = relaunched(&dir, &theirs, shell);
    assert!(!home.exists());
    assert_eq!(phone.ids(), std::slice::from_ref(&theirs));
    assert!(dir.join(JOURNAL).exists(), "its keys are still owed");
    let mut shell = phone.shell.clone();
    drop(phone);
    shell.synced_works = true;
    shell.refuse_device_writes = false;
    let mut phone = relaunched(&dir, &theirs, shell);
    settle(&mut phone);
    assert!(phone.shell.synced.contains_key(secrets::SEED_KEY));
    assert!(!phone.shell.device.contains_key(secrets::LOCAL_WORDS));
    assert!(!dir.join(JOURNAL).exists());
    assert_eq!(tokens_of(&phone, &identity), 0);
    assert!(
        phone
            .shell
            .synced
            .contains_key(&format!("vault-seed.{entry}"))
    );
    assert!(phone.held(&theirs).keyed);
    assert!(holds(&front(&phone).1, "In their backup"));
}

/// Another phone of the member's took the vault, and may read its key from the synchronised store.
#[test]
fn a_vault_another_phone_took_leaves_its_synchronised_key_behind() {
    let gateway = gateway();
    their_backup(&gateway);
    let other = scratch();
    let dir = scratch();
    let mut phone = mine(&gateway, &dir);
    let (_, core) = front(&phone);
    let identity = core.vault_hex().expect("keyed");
    crate::vault_taken_back::taken_by_another_phone(&other, &gateway.payload());
    until(&mut phone, |_| {
        if status(&core).frozen {
            return Look::Ready(());
        }
        let _ = core.call(&wire::Request {
            kind: Some(wire::request::Kind::Drain(wire::DrainRequest {
                rule: wire::TransferRule::WifiOnly as i32,
                charging: true,
                wants_snapshot: true,
                ..Default::default()
            })),
        });
        Look::Idle("the phone has not heard that its vault moved".to_owned())
    });
    drop(core);
    let (at, asked) = restore_typed(&mut phone, &words_b(), &gateway.payload());
    assert_eq!(
        asked.expect("asked").title,
        "Replace the vault on this phone?"
    );
    let after = agree(&mut phone, at);
    assert!(after.is_none(), "{after:?}");
    settle(&mut phone);
    assert_eq!(tokens_of(&phone, &identity), 0);
    assert!(!phone.shell.device.contains_key(secrets::LOCAL_WORDS));
    assert!(phone.shell.synced.contains_key(secrets::SEED_KEY));
}

#[test]
fn a_vault_that_cannot_be_read_stays_on_the_phone_and_the_restored_one_opens() {
    let gateway = gateway();
    their_backup(&gateway);
    let dir = scratch();
    let phone = mine(&gateway, &dir);
    let (_, core) = front(&phone);
    let file = core.path().to_path_buf();
    drop(core);
    let shell = phone.shell.clone();
    drop(phone);
    std::fs::write(&file, [0xa5; 16384]).expect("the vault is spoiled");
    let mut phone = Phone::over_damaged(&dir);
    phone.shell = shell;
    phone.launch();
    assert!(phone.ids().is_empty(), "nothing opens");

    let answer = restore_as_asked(&phone, &words_b(), &gateway.payload(), "");
    let entry = "0123456789abcdef";
    let own = phone
        .secrets
        .keep_own_seed(entry, &seed_of(&words_b()), "", true);
    phone.apply(&own.first());
    let adopted = phone.adopt_restored(&[Restored {
        path: answer.vaults[0].path.clone(),
        index: 0,
        own: Some(entry.to_owned()),
    }]);
    assert_eq!(adopted.value, 1);
    let (theirs, core) = front(&phone);
    assert!(holds(&core, "In their backup"));
    settle(&mut phone);
    assert_eq!(std::fs::metadata(&file).expect("it stays").len(), 16384);
    assert!(
        phone.shell.synced.contains_key(secrets::SEED_KEY),
        "and so does its key"
    );
    let shell = phone.shell.clone();
    drop(core);
    drop(phone);
    relaunched(&dir, &theirs, shell);
}

#[test]
fn a_vault_made_after_the_app_was_deleted_has_a_key_of_its_own_that_brings_it_back() {
    let gateway = gateway();
    let phone = mine(&gateway, &scratch());
    let kept = phone.shell.clone();
    drop(phone);

    let dir = scratch();
    let mut phone = get_started(reinstalled(&dir, kept), &dir);
    note(&front(&phone).1, "Made after");
    pair(&mut phone, &gateway.payload());
    back_up(&mut phone);
    assert!(
        phone.secrets.needs_a_saved_copy(),
        "the older key was saved, this one was not"
    );
    let words = words_of_the_vault_here(&phone);
    assert!(words != words_a(), "one key brings one vault back");
    drop(phone);

    for (words, title) in [(words, "Made after"), (words_a(), "Mine")] {
        let mut empty = reinstalled(&scratch(), FakeShell::default());
        let (at, asked) = restore_typed(&mut empty, &words, &gateway.payload());
        if asked.is_some() {
            let after = agree(&mut empty, at);
            assert!(after.is_none(), "{after:?}");
        }
        assert!(holds(&front(&empty).1, title), "{title}");
    }
}

#[test]
fn two_keys_found_on_an_empty_phone_bring_back_the_vault_it_last_had_and_no_second_one() {
    let gateway = gateway();
    let phone = mine(&gateway, &scratch());
    let kept = phone.shell.clone();
    drop(phone);
    let dir = scratch();
    let mut phone = get_started(reinstalled(&dir, kept), &dir);
    note(&front(&phone).1, "Made after");
    pair(&mut phone, &gateway.payload());
    back_up(&mut phone);
    let kept = phone.shell.clone();
    drop(phone);

    let mut phone = reinstalled(&scratch(), kept);
    let at = phone.driver.push("home", routes::restore());
    phone.driver.serve(&mut phone.shell);
    tap(
        &mut phone,
        at,
        K::Scanned(wire::WordsScanned {
            payload: gateway.payload(),
        }),
    );
    if started(&mut phone, at).is_some() {
        let after = agree(&mut phone, at);
        assert!(after.is_none(), "{after:?}");
    }
    assert_eq!(phone.ids().len(), 1, "one vault is on the phone");
    assert!(holds(&front(&phone).1, "Made after"));
}

#[test]
fn the_restore_page_goes_by_the_key_of_the_vault_here_not_by_one_that_left() {
    let gateway = gateway();
    their_backup(&gateway);
    let dir = scratch();
    let mut phone = mine(&gateway, &dir);
    let (at, asked) = restore_typed(&mut phone, &words_b(), &gateway.payload());
    assert!(asked.is_some());
    let after = agree(&mut phone, at);
    assert!(after.is_none(), "{after:?}");
    settle(&mut phone);
    assert!(
        phone.shell.synced.contains_key(secrets::SEED_KEY),
        "the key of the vault that left is still in the synchronised store"
    );

    let at = phone.driver.push("home", routes::restore());
    phone.driver.serve(&mut phone.shell);
    let page = page(&phone, at);
    assert!(
        page.body
            .contains("has your backup, so you don’t need a code."),
        "{}",
        page.body
    );
}
