//! "Lock Locker when I leave": Immediately (the default) or After 1 minute. A state test over an
//! injected clock: nothing here reads a real one.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};

use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::read::Reader;
use centraid_identity::RecoveryPhrase;
use centraid_screens::room::{Done, Door, Refused, Rooms};
use centraid_vault::clock::{FixedClock, SeededIds};

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const START: i64 = 1_795_687_200_000;
const KEY: &str = "settings.locker-lock";

struct Away {
    reader_path: std::path::PathBuf,
    open: AtomicBool,
    now: AtomicI64,
    setting: Mutex<Option<String>>,
    locks: AtomicUsize,
}

impl Away {
    fn choose(&self, value: &str) {
        *self.setting.lock().unwrap() = Some(format!(r#"{{"v":1,"value":"{value}"}}"#));
    }

    fn lock(&self) -> Result<(), &'static str> {
        self.locks.fetch_add(1, Ordering::SeqCst);
        self.open.store(false, Ordering::SeqCst);
        Ok(())
    }
}

impl Door for Away {
    fn undo_generation(&self) -> u64 {
        0
    }

    fn act(&self, _act: &centraid_screens::room::selector::Act) -> Result<Done, Refused> {
        Err(Refused("unavailable".to_owned()))
    }

    fn undo(&self) -> Result<Done, Refused> {
        Err(Refused("unavailable".to_owned()))
    }

    fn now_ms(&self) -> i64 {
        self.now.load(Ordering::SeqCst)
    }

    fn reader(&self) -> Result<Reader, Refused> {
        Reader::open(&self.reader_path).map_err(|_| Refused("unavailable".to_owned()))
    }

    fn locker_unlocked(&self) -> bool {
        self.open.load(Ordering::SeqCst)
    }

    fn locker_failed_unlocks(&self) -> Result<(u32, Option<String>), Refused> {
        Ok((0, None))
    }

    fn device_get(&self, key: &str) -> Option<String> {
        (key == KEY)
            .then(|| self.setting.lock().unwrap().clone())
            .flatten()
    }
}

fn phone(path: &std::path::Path) -> Handle {
    let seed = RecoveryPhrase::parse(WORDS).expect("phrase").seed();
    let handle = Core::open(
        CoreConfig::new(path.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(START)),
                Arc::new(SeededIds::new("locker-lock-delay")),
            ),
    )
    .expect("core");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("vault");
    handle
}

fn away(dir: &std::path::Path) -> (Away, Rooms, Handle) {
    let core = phone(dir);
    let reader_path = core
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    let door = Away {
        reader_path,
        open: AtomicBool::new(true),
        now: AtomicI64::new(START),
        setting: Mutex::new(None),
        locks: AtomicUsize::new(0),
    };
    let mut rooms = Rooms::new(centraid_screens::room::locker::registry());
    rooms.open(&door, "locker", "home", true).expect("Locker");
    (door, rooms, core)
}

#[test]
fn immediately_is_the_default_and_locks_on_leaving() {
    let dir = tempfile::tempdir().unwrap();
    let (door, mut rooms, _core) = away(dir.path());
    rooms.background(&door, || door.lock());
    assert_eq!(door.locks.load(Ordering::SeqCst), 1);
    assert!(!door.locker_unlocked());
}

#[test]
fn after_one_minute_keeps_the_key_for_a_short_trip_and_locks_a_long_one() {
    let dir = tempfile::tempdir().unwrap();
    let (door, mut rooms, _core) = away(dir.path());
    door.choose("minute");

    rooms.background(&door, || door.lock());
    assert_eq!(
        door.locks.load(Ordering::SeqCst),
        0,
        "leaving does not lock yet"
    );
    door.now.fetch_add(59_000, Ordering::SeqCst);
    rooms.returned(&door, || door.lock());
    assert_eq!(
        door.locks.load(Ordering::SeqCst),
        0,
        "back inside the minute"
    );
    assert!(door.locker_unlocked());

    rooms.background(&door, || door.lock());
    door.now.fetch_add(60_000, Ordering::SeqCst);
    let shown = rooms.returned(&door, || door.lock());
    assert_eq!(
        door.locks.load(Ordering::SeqCst),
        1,
        "a minute away relocks on return"
    );
    assert!(!door.locker_unlocked());
    assert!(
        shown.iter().any(|shown| shown.room.secure),
        "the rebuilt Locker is the wall"
    );
}

#[test]
fn a_locker_that_was_already_locked_is_locked_through_the_delay() {
    let dir = tempfile::tempdir().unwrap();
    let (door, mut rooms, _core) = away(dir.path());
    door.choose("minute");
    door.open.store(false, Ordering::SeqCst);
    rooms.background(&door, || door.lock());
    assert_eq!(
        door.locks.load(Ordering::SeqCst),
        1,
        "nothing is left open to wait on"
    );
}
