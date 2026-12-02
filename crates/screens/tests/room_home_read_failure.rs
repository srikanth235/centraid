use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::read::Reader;
use centraid_screens::room::selector::Act;
use centraid_screens::room::{Done, Door, Refused, Rooms, home};
use centraid_vault::clock::{FixedClock, SeededIds};

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const NOW: i64 = 1_795_687_200_000;

fn founded(path: &Path) -> Handle {
    let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
        .expect("the test recovery phrase parses")
        .seed();
    let handle = Core::open(
        CoreConfig::new(path.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(NOW)),
                Arc::new(SeededIds::new("home-count-read")),
            ),
    )
    .expect("Core opens the test vault");
    handle
        .with_vault(|vault| Ok(vault.found("Home", "Ada")?))
        .expect("the vault is founded");
    handle
}

struct FailFirstReader {
    unavailable: PathBuf,
    healthy: PathBuf,
    calls: AtomicUsize,
}

impl Door for FailFirstReader {
    fn undo_generation(&self) -> u64 {
        0
    }

    fn act(&self, _: &Act) -> Result<Done, Refused> {
        Err(Refused("no actions in this read-only fixture".to_owned()))
    }

    fn undo(&self) -> Result<Done, Refused> {
        Err(Refused("no Undo in this read-only fixture".to_owned()))
    }

    fn now_ms(&self) -> i64 {
        NOW
    }

    fn reader(&self) -> Result<Reader, Refused> {
        let path = if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            &self.unavailable
        } else {
            &self.healthy
        };
        Reader::open(path).map_err(|error| Refused(error.to_string()))
    }
}

fn tap(selector_id: &str) -> wire::RoomEvent {
    wire::RoomEvent {
        kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: selector_id.to_owned(),
        })),
    }
}

#[test]
fn home_count_read_failure_fails_closed_and_retry_rebuilds_from_live_counts() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = founded(dir.path());
    let unavailable = dir.path().join("unavailable.db");
    std::fs::File::create(&unavailable).expect("empty database makes the registered read fail");
    let door = FailFirstReader {
        unavailable,
        healthy: handle.path().to_path_buf(),
        calls: AtomicUsize::new(0),
    };
    let mut rooms = Rooms::new(home::registry());

    let failed = rooms
        .open(&door, centraid_screens::room::shell::HOME, "home", true)
        .expect("Home opens into a failed state");
    let Some(wire::room::State::Failed(state)) = failed.room.state.as_ref() else {
        panic!("failed LIVE_COUNTS_BY_KIND must not render empty Home claims")
    };
    assert_eq!(state.sentence, "Couldn't read this. Try again.");
    assert!(failed.room.header.as_ref().unwrap().keys.is_empty());
    assert_eq!(door.calls.load(Ordering::SeqCst), 1);

    let retried = rooms
        .event(&door, failed.instance, &tap(&state.retry_selector_id))
        .expect("retry event is accepted")
        .expect("retry returns a rebuilt Home room");
    assert_eq!(door.calls.load(Ordering::SeqCst), 2);
    assert_eq!(retried.room.kind, wire::RoomKind::SystemPlace as i32);
    assert_eq!(retried.room.key, "welcome");
    assert!(matches!(
        retried.room.state,
        Some(wire::room::State::Ready(_))
    ));
}
