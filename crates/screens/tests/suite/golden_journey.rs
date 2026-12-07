//! THE GOLDEN JOURNEY, HEADLESS (#1257): found a vault, add a note, search finds it, back up to a
//! real gateway, lose the phone, restore on a fresh one from the recovery words, and the note and
//! its search hit are back. Every step goes through the same requests a shell sends.

#[path = "../../../core/tests/common/writer.rs"]
mod writer;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::apps::notes::{BY_ID, LIST};
use centraid_domain::read::{Args, Reader};
use centraid_gateway::server::harness;
use centraid_screens::room::snapshot;
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;
const TITLE: &str = "Sourdough starter";
const BODY: &str = "Feed the starter twice a day with equal parts flour and water.";
const TERM: &str = "flour";

fn seed() -> centraid_core::Seed {
    centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the recovery phrase parses")
        .seed()
}

fn configured(config: CoreConfig, ids: &str) -> CoreConfig {
    config
        .with_seed(seed(), 0)
        .with_pkarr_relays(Vec::new())
        .with_clock(Arc::new(FixedClock::at(NOW)), Arc::new(SeededIds::new(ids)))
}

fn ask(handle: &Handle, kind: wire::request::Kind) -> wire::response::Kind {
    writer::with_writer_credentials(kind, |request| {
        handle
            .call(&wire::Request {
                kind: Some(request),
            })
            .map(|response| response.kind.expect("an answer has a kind"))
    })
    .unwrap_or_else(|error| panic!("a request was refused: {error}"))
}

fn call(handle: &Handle, kind: wire::room_request::Kind) -> wire::RoomShown {
    let wire::response::Kind::Room(response) = ask(
        handle,
        wire::request::Kind::Room(wire::RoomRequest { kind: Some(kind) }),
    ) else {
        panic!("a room request answers as a room");
    };
    let shown = response.shown.into_iter().next().expect("a room is shown");
    settle(handle, shown)
}

fn settle(handle: &Handle, mut shown: wire::RoomShown) -> wire::RoomShown {
    let pending = |shown: &wire::RoomShown| {
        shown
            .room
            .as_ref()
            .and_then(|r| r.search.as_ref())
            .is_some_and(|s| s.feedback == "Searching…")
    };
    if !pending(&shown) {
        return shown;
    }
    let instance = shown.instance;
    let term = shown
        .room
        .as_ref()
        .and_then(|r| r.search.as_ref())
        .expect("search")
        .term
        .clone();
    for _ in 0..10_000 {
        let event = handle
            .next_event(std::time::Duration::from_secs(60))
            .expect("event queue")
            .expect("search worker completes");
        if let Some(wire::event::Kind::Room(next)) = event.kind
            && next.instance == instance
            && next.revision >= shown.revision
            && next
                .room
                .as_ref()
                .and_then(|r| r.search.as_ref())
                .is_some_and(|s| s.term == term)
        {
            shown = *next;
            if !pending(&shown) {
                return shown;
            }
        }
    }
    panic!("search did not settle within the event count bound");
}

fn send(handle: &Handle, instance: u64, event: wire::room_event::Kind) -> wire::RoomShown {
    call(
        handle,
        wire::room_request::Kind::Send(wire::RoomSend {
            instance,
            event: Some(wire::RoomEvent { kind: Some(event) }),
        }),
    )
}

fn search_notes(handle: &Handle, term: &str) -> String {
    let notes = call(
        handle,
        wire::room_request::Kind::Open(wire::RoomOpen {
            key: "notes".to_owned(),
            tab: "main".to_owned(),
            root: true,
            ..Default::default()
        }),
    );
    let band = notes
        .room
        .as_ref()
        .and_then(|room| room.band.as_ref())
        .expect("a band")
        .search_selector_id
        .clone();
    let opened = send(
        handle,
        notes.instance,
        wire::room_event::Kind::Tap(wire::RoomTap { selector_id: band }),
    );
    let field = opened
        .room
        .as_ref()
        .and_then(|room| room.search.as_ref())
        .expect("search")
        .selector_id
        .clone();
    let found = send(
        handle,
        opened.instance,
        wire::room_event::Kind::Change(wire::RoomChange {
            selector_id: field,
            seq: 1,
            value: Some(wire::room_change::Value::Text(term.to_owned())),
        }),
    );
    snapshot::render(found.room.as_ref().expect("a room"))
}

fn wait_for_index(handle: &Handle) {
    for _ in 0..1_000 {
        let left = handle
            .with_vault(|vault| Ok(vault.reindex_owed()?))
            .expect("the index drains");
        if left == 0 {
            return;
        }
    }
    panic!("the restored vault's search rows were never written");
}

fn notes_titled(path: &Path) -> Vec<(String, String)> {
    let reader = Reader::open(path).expect("the vault opens for reading");
    let mut notes = reader
        .run(&LIST, &Args::new())
        .expect("the notes list")
        .rows
        .into_iter()
        .map(|row| {
            let detail = reader
                .run(&BY_ID, &Args::new().text("id", row.id))
                .expect("the note reads")
                .rows
                .into_iter()
                .next()
                .expect("the note exists");
            (detail.title, detail.body)
        })
        .collect::<Vec<_>>();
    notes.sort();
    notes
}

struct Gateway {
    runtime: tokio::runtime::Runtime,
    _dir: tempfile::TempDir,
    spawned: harness::Spawned,
}

fn gateway() -> Gateway {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("a runtime");
    let dir = tempfile::tempdir().expect("a directory");
    let spawned = runtime
        .block_on(harness::spawn(dir.path()))
        .expect("the gateway starts");
    Gateway {
        runtime,
        _dir: dir,
        spawned,
    }
}

impl Gateway {
    fn payload(&self) -> String {
        let _ = &self.runtime;
        self.spawned.payload().to_json()
    }
}

fn found(dir: &Path) -> Handle {
    let handle = Core::open(configured(
        CoreConfig::new(dir.join("vault.db")),
        "golden-journey",
    ))
    .expect("the core opens");
    let wire::response::Kind::Found(_) = ask(
        &handle,
        wire::request::Kind::Found(wire::FoundRequest {
            display_name: "Household".to_owned(),
            owner_name: "Ada".to_owned(),
            content: wire::FoundContent::Unspecified as i32,
        }),
    ) else {
        panic!("a found answers as a found");
    };
    handle
        .open_own_bytes(dir.join("vault.bytes"))
        .expect("the byte store opens");
    centraid_screens::attach(&handle);
    handle
}

fn hand_tokens(handle: &Handle, tokens: Vec<wire::GatewayToken>) {
    ask(
        handle,
        wire::request::Kind::GatewayTokens(wire::GatewayTokensRequest { tokens }),
    );
}

#[test]
fn a_member_founds_writes_backs_up_loses_the_phone_and_restores_by_words() {
    let gateway = gateway();
    let original = tempfile::tempdir().expect("the first phone's directory");
    let phone = found(original.path());

    let outcome = phone
        .command(
            "note.create",
            &json!({ "title": TITLE, "body": BODY }),
            "golden-note",
        )
        .expect("the note is written");
    assert_eq!(outcome.status, centraid_vault::CommandStatus::Executed);
    assert_eq!(
        notes_titled(&original.path().join("vault.db")),
        vec![(TITLE.to_owned(), BODY.to_owned())]
    );
    let shown = search_notes(&phone, TERM);
    assert!(
        shown.contains(TITLE),
        "search finds the note before backup:\n{shown}"
    );

    let wire::response::Kind::PairPhone(paired) = ask(
        &phone,
        wire::request::Kind::PairPhone(wire::PairRequest {
            credentials: None,
            payload: gateway.payload(),
            short_code: String::new(),
        }),
    ) else {
        panic!("a pairing answers");
    };
    assert_eq!(paired.tokens.len(), 1, "one gateway is paired");
    hand_tokens(&phone, paired.tokens.clone());
    let wire::response::Kind::Drain(drained) = ask(
        &phone,
        wire::request::Kind::Drain(wire::DrainRequest {
            deadline_ms: 0,
            rule: wire::TransferRule::WifiOnly as i32,
            metered: false,
            charging: true,
            wants_snapshot: true,
            exclude_videos: false,
            asked: false,
            records_only: false,
        }),
    ) else {
        panic!("a drain answers");
    };
    assert_eq!(drained.pending_bytes, 0, "the pass left nothing behind");
    assert!(drained.acked_at_ms.is_some(), "the gateway acknowledged");
    drop(phone);
    drop(original);

    let blank = tempfile::tempdir().expect("the fresh phone's directory");
    let shelf = Core::open(
        CoreConfig::new(blank.path().join("custody.db"))
            .opening_existing()
            .with_pkarr_relays(Vec::new()),
    )
    .expect("a core with no vault opens");
    assert!(!shelf.holds_a_replica());
    let wire::response::Kind::Restore(restored) = ask(
        &shelf,
        wire::request::Kind::Restore(wire::RestoreRequest {
            phrase: WORDS.to_owned(),
            payload: gateway.payload(),
            confirm_unproven: true,
            ..wire::RestoreRequest::default()
        }),
    ) else {
        panic!("a restore answers as a restore");
    };
    assert_eq!(restored.vaults.len(), 1, "{restored:?}");
    assert!(restored.vaults[0].rows > 0, "rows came back: {restored:?}");

    let path = PathBuf::from(&restored.vaults[0].path);
    let reopened = Core::open(configured(
        CoreConfig::new(&path),
        "golden-journey-restored",
    ))
    .expect("the restored vault opens");
    centraid_screens::attach(&reopened);
    assert_eq!(
        notes_titled(&path),
        vec![(TITLE.to_owned(), BODY.to_owned())]
    );
    wait_for_index(&reopened);
    let shown = search_notes(&reopened, TERM);
    assert!(
        shown.contains(TITLE),
        "search finds the note after restore:\n{shown}"
    );
}
