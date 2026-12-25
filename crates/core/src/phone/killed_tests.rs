use super::restore::{run_controlled, test_writer};
use super::*;
use crate::{Core, CoreConfig, Handle};
use centraid_gateway::rules::ids::Token;
use centraid_gateway::server::harness::{self, Spawned};
use centraid_vault::backup::state::DeviceState;
use serde_json::json;
use std::path::PathBuf;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";

struct Computer {
    runtime: tokio::runtime::Runtime,
    spawned: Spawned,
    _dir: tempfile::TempDir,
}

impl Computer {
    fn new() -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("a runtime");
        let dir = tempfile::tempdir().expect("a directory");
        let spawned = runtime
            .block_on(harness::spawn(dir.path()))
            .expect("the gateway starts");
        Self {
            runtime,
            spawned,
            _dir: dir,
        }
    }

    fn standing(&self) -> (u64, Option<centraid_gateway::rules::ids::Name>) {
        let pairings = self
            .spawned
            .shared()
            .rules(|rules| rules.pairings())
            .expect("pairings");
        let pairing = pairings
            .iter()
            .find(|pairing| pairing.vault.vault == keyring().vault_id())
            .expect("the vault is held");
        (
            pairing.vault.writer_epoch,
            pairing.head.as_ref().map(|head| head.name),
        )
    }
}

fn keyring() -> Keyring {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("words")
        .seed();
    Keyring::derive(&seed, 0).expect("keys")
}

fn open(path: &Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("words")
        .seed();
    Core::open(
        CoreConfig::new(path)
            .with_seed(seed, 0)
            .with_pkarr_relays(Vec::new())
            .for_fast_test(),
    )
    .expect("the core opens")
}

fn try_ask(handle: &Handle, kind: wire::request::Kind) -> Result<wire::response::Kind> {
    test_writer::with_writer_credentials(kind, |request| {
        handle
            .call(&wire::Request {
                kind: Some(request),
            })
            .map(|reply| reply.kind.expect("an answer"))
    })
}

fn back_up(handle: &Handle) -> Result<wire::DrainResponse> {
    try_ask(
        handle,
        wire::request::Kind::Drain(wire::DrainRequest {
            wants_snapshot: true,
            reach_now: true,
            rule: wire::TransferRule::WifiOnly as i32,
            ..wire::DrainRequest::default()
        }),
    )
    .map(|reply| match reply {
        wire::response::Kind::Drain(answer) => answer,
        other => panic!("a drain answers as one: {other:?}"),
    })
}

fn write(handle: &Handle, title: &str) -> Result<()> {
    handle
        .command(
            "note.create",
            &json!({ "title": title, "body": "a note", "format": "plain" }),
            &format!("note:{title}"),
        )
        .map(|outcome| assert_eq!(outcome.status, centraid_vault::CommandStatus::Executed))
}

fn refused_by(handle: &Handle) -> String {
    let wire::response::Kind::Act(answer) = try_ask(
        handle,
        wire::request::Kind::Act(Box::new(wire::ActRequest {
            app: "shell".to_owned(),
            action: "rename-chat".to_owned(),
            invoke_key: "rename".to_owned(),
            ..wire::ActRequest::default()
        })),
    )
    .expect("an act answers") else {
        panic!("an act answers as one");
    };
    answer.refusal.expect("a refusal").check
}

fn status(handle: &Handle) -> wire::BackupStatusResponse {
    let wire::response::Kind::BackupStatus(status) = try_ask(
        handle,
        wire::request::Kind::BackupStatus(wire::BackupStatusRequest::default()),
    )
    .expect("the status answers") else {
        panic!("a status answers as one");
    };
    status
}

fn unsettled(handle: &Handle) -> bool {
    let status = status(handle);
    assert!(!status.frozen, "nobody is said to have taken it");
    status.destinations[0].reach_state == wire::DestinationReach::Unsettled as i32
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("a directory");
    for entry in std::fs::read_dir(from).expect("lists") {
        let path = entry.expect("an entry").path();
        let target = to.join(path.file_name().expect("a name"));
        if path.is_dir() {
            copy_dir(&path, &target);
        } else {
            std::fs::copy(&path, &target).expect("copies");
        }
    }
}

struct Phone {
    shelf: tempfile::TempDir,
    kept: Vec<wire::GatewayToken>,
    pending: Vec<wire::GatewayToken>,
}

impl Phone {
    fn paired(computer: &Computer) -> Self {
        let shelf = tempfile::tempdir().expect("a directory");
        let home = shelf.path().join(keyring().home_name());
        std::fs::create_dir_all(&home).expect("a home");
        let phone = Self {
            shelf,
            kept: Vec::new(),
            pending: Vec::new(),
        };
        let core = open(&phone.file());
        core.with_vault(|vault| Ok(vault.found("Test", "Owner")?))
            .expect("it founds");
        let wire::response::Kind::PairPhone(paired) = try_ask(
            &core,
            wire::request::Kind::PairPhone(wire::PairRequest {
                payload: computer.spawned.payload().to_json(),
                ..Default::default()
            }),
        )
        .expect("it pairs") else {
            panic!("a pairing answers as one");
        };
        write(&core, "Before").expect("writes");
        back_up(&core).expect("the first backup");
        core.close();
        Self {
            kept: paired.tokens,
            ..phone
        }
    }

    fn file(&self) -> PathBuf {
        self.shelf
            .path()
            .join(keyring().home_name())
            .join("vault.db")
    }

    fn launch(&self) -> Handle {
        swap::recover_at_launch(&self.file()).expect("launch puts the old copy back");
        let core = open(&self.file());
        try_ask(
            &core,
            wire::request::Kind::GatewayTokens(wire::GatewayTokensRequest {
                tokens: self.kept.clone(),
                pending: self.pending.clone(),
            }),
        )
        .expect("the tokens are handed over");
        core
    }

    fn ledger(&self) -> DeviceState {
        DeviceState::open_beside(&self.file()).expect("the ledger opens")
    }

    /// Restores the vault over itself. The answer is the phone as it stood on disk when the
    /// claim had landed, cut short with its old copy set aside.
    fn restored_over_itself(&mut self, computer: &Computer) -> Self {
        let mut config =
            CoreConfig::new(self.shelf.path().join("custody.db")).with_pkarr_relays(Vec::new());
        config.create = false;
        let front = Core::open(config).expect("the restore door opens");
        let mut request = wire::RestoreRequest {
            phrase: WORDS.to_owned(),
            payload: computer.spawned.payload().to_json(),
            indices: vec![0],
            confirm_unproven: true,
            ..wire::RestoreRequest::default()
        };
        let Some(wire::response::Kind::Restore(prepared)) = front
            .call(&wire::Request {
                kind: Some(wire::request::Kind::Restore(request.clone())),
            })
            .expect("prepares the credentials")
            .kind
        else {
            panic!("a restore answers as one");
        };
        let saved = prepared.credentials_to_store;
        request.credentials = Some(wire::WriterCredentials {
            saved: saved.clone(),
        });
        let killed = Self {
            shelf: tempfile::tempdir().expect("a directory"),
            kept: self.kept.clone(),
            pending: saved.clone(),
        };
        let mut landed = 0;
        let restored = run_controlled(
            front.path(),
            &request,
            computer.runtime.handle(),
            &mut |_| (),
            &mut |_| {
                landed += 1;
                copy_dir(self.shelf.path(), killed.shelf.path());
            },
            None,
            None,
            Some(&[]),
            None,
        )
        .expect("the restore finishes");
        assert_eq!((restored.vaults.len(), landed), (1, 1));
        front.close();
        swap::begin(&killed.file()).expect("the old copy is set aside");
        assert!(!killed.file().exists());
        swap::forget_running(&killed.file());
        self.pending = saved;
        killed
    }
}

#[test]
fn the_old_copy_writes_again_after_a_restore_killed_with_the_claim_its_own() {
    let computer = Computer::new();
    let killed = Phone::paired(&computer).restored_over_itself(&computer);
    let (epoch, head) = computer.standing();
    assert_eq!(epoch, 2);

    let phone = killed.launch();
    assert!(unsettled(&phone));
    write(&phone, "Too soon").expect_err("read-only");
    assert_eq!(refused_by(&phone), "vault_unsettled");

    let answer = back_up(&phone).expect("the computer says the claim is this phone's");
    assert_eq!(answer.stopped, wire::DrainStop::Empty as i32);
    assert!(!unsettled(&phone));
    write(&phone, "After").expect("writes");
    back_up(&phone).expect("it backs up");
    let written = computer.standing();
    assert_eq!(written.0, epoch, "no second claim was made");
    assert_ne!(written.1, head);
    phone.close();

    let again = killed.launch();
    write(&again, "After a relaunch").expect("writes");
    back_up(&again).expect("the next launch writes with the same token");
    assert_eq!(computer.standing().0, epoch);
    assert_ne!(computer.standing().1, written.1);
    again.close();
}

#[test]
fn the_old_copy_stays_shut_when_another_phone_has_claimed_since() {
    let computer = Computer::new();
    let killed = Phone::paired(&computer).restored_over_itself(&computer);
    let other = tempfile::tempdir().expect("a directory");
    let mut config = CoreConfig::new(other.path().join("custody.db")).with_pkarr_relays(Vec::new());
    config.create = false;
    let door = Core::open(config).expect("the restore door opens");
    let wire::response::Kind::Restore(restored) = try_ask(
        &door,
        wire::request::Kind::Restore(wire::RestoreRequest {
            phrase: WORDS.to_owned(),
            payload: computer.spawned.payload().to_json(),
            confirm_unproven: true,
            ..wire::RestoreRequest::default()
        }),
    )
    .expect("the other phone restores") else {
        panic!("a restore answers as one");
    };
    assert_eq!(restored.vaults.len(), 1);
    let taken = computer.standing();
    assert_eq!(taken.0, 3);

    let phone = killed.launch();
    let refused = back_up(&phone).expect_err("another phone holds it");
    assert_eq!(refused.code(), wire::ErrorCode::VaultMoved);
    assert!(status(&phone).frozen);
    write(&phone, "Refused").expect_err("read-only");
    assert_eq!(refused_by(&phone), "vault_moved");
    back_up(&phone).expect_err("it stays refused");
    assert_eq!(computer.standing(), taken, "nothing was written there");
    phone.close();
    door.close();
}

#[test]
fn the_old_copy_stays_shut_when_the_token_it_claimed_with_is_gone() {
    let computer = Computer::new();
    let mut killed = Phone::paired(&computer).restored_over_itself(&computer);
    killed.pending.clear();
    let before = computer.standing();
    let phone = killed.launch();
    let refused = back_up(&phone).expect_err("nothing here says the claim was its own");
    assert_eq!(refused.code(), wire::ErrorCode::VaultMoved);
    assert!(status(&phone).frozen);
    assert_eq!(computer.standing(), before, "nothing was written there");
    phone.close();
}

#[test]
fn the_old_copy_stays_shut_when_the_backup_holds_what_it_lacks() {
    let computer = Computer::new();
    let mut phone = Phone::paired(&computer);
    let mut older = Phone {
        shelf: tempfile::tempdir().expect("a directory"),
        kept: phone.kept.clone(),
        pending: Vec::new(),
    };
    copy_dir(phone.shelf.path(), older.shelf.path());
    let core = phone.launch();
    write(&core, "Only in the backup").expect("writes");
    back_up(&core).expect("the backup moves on");
    core.close();
    phone.kept.clear();

    let killed = older.restored_over_itself(&computer);
    let before = computer.standing();
    assert_eq!(before.0, 2);
    let old = killed.launch();
    assert!(unsettled(&old));
    let refused = back_up(&old).expect_err("the backup is ahead");
    assert_eq!(refused.code(), wire::ErrorCode::VaultMoved);
    assert!(status(&old).frozen);
    write(&old, "Refused").expect_err("read-only");
    assert_eq!(computer.standing(), before, "nothing was written there");
    old.close();
    let again = killed.launch();
    assert!(status(&again).frozen, "a relaunch does not forget it");
    again.close();
}

#[test]
fn with_the_computer_away_the_old_copy_is_read_only_and_waits_for_it() {
    let computer = Computer::new();
    let killed = Phone::paired(&computer).restored_over_itself(&computer);
    let before = computer.standing();
    computer.spawned.cable().cut();

    let phone = killed.launch();
    for _ in 0..2 {
        let answer = back_up(&phone).expect("nobody answers");
        assert_eq!(answer.stopped, wire::DrainStop::Unreachable as i32);
        assert!(unsettled(&phone));
        let refused = write(&phone, "Too soon").expect_err("read-only");
        assert_eq!(
            refused.sentence(),
            "This phone is read-only until your backup device answers. Open Backup to try again."
        );
    }
    phone.close();

    let phone = killed.launch();
    assert!(unsettled(&phone), "a relaunch does not forget it");
    write(&phone, "Still too soon").expect_err("read-only");
    computer.spawned.cable().mend();
    back_up(&phone).expect("the computer is back");
    write(&phone, "After").expect("writes");
    back_up(&phone).expect("it backs up");
    assert_eq!(computer.standing().0, before.0);
    assert_ne!(computer.standing().1, before.1);
    phone.close();
}

#[test]
fn a_claim_that_never_arrived_leaves_the_vault_as_it_was() {
    let computer = Computer::new();
    let mut phone = Phone::paired(&computer);
    let gateway = phone.kept[0].gateway_id.clone();
    phone
        .ledger()
        .set_claim_sent(&gateway, true)
        .expect("the claim is noted");
    phone.pending = vec![wire::GatewayToken {
        token: Token::from_bytes([7; 32]).hex(),
        ..phone.kept[0].clone()
    }];
    let core = phone.launch();
    assert!(unsettled(&core));
    back_up(&core).expect("the first token still stands");
    write(&core, "After").expect("writes");
    back_up(&core).expect("it backs up");
    assert_eq!(computer.standing().0, 1);
    core.close();
    let row = phone.ledger().gateway(&gateway).expect("reads");
    assert!(!row.expect("a row").claim_sent);
}

#[test]
fn a_restore_that_finished_before_the_shell_kept_its_token_goes_on_backing_up() {
    let computer = Computer::new();
    let mut phone = Phone::paired(&computer);
    phone.restored_over_itself(&computer);
    let before = computer.standing();
    let core = phone.launch();
    assert!(!unsettled(&core));
    write(&core, "After").expect("writes");
    back_up(&core).expect("it writes with the token it claimed with");
    assert_eq!(computer.standing().0, before.0);
    assert_ne!(computer.standing().1, before.1);
    core.close();
}
