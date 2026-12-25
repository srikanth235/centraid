//! "Lock Locker" (Immediately, or After 1 minute) and a relock that fails. A state
//! test over an injected clock, with the Door standing in for Core's session.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};

use centraid_api_proto::core_v1 as wire;
use centraid_domain::read::Reader;
use centraid_screens::room::{Done, Door, Refused, Rooms, snapshot};

use super::room_support::{NOW, phone};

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

/// A Door over a founded vault, with Locker open or closed, and the Locker room open on it.
fn away(dir: &std::path::Path, open: bool) -> (Away, Rooms) {
    let core = phone(dir, "locker-lock-delay");
    let reader_path = core
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    let door = Away {
        reader_path,
        open: AtomicBool::new(open),
        now: AtomicI64::new(NOW),
        setting: Mutex::new(None),
        locks: AtomicUsize::new(0),
    };
    let mut rooms = Rooms::new(centraid_screens::room::locker::registry());
    rooms.open(&door, "locker", "home", true).expect("Locker");
    (door, rooms)
}

#[test]
fn immediately_is_the_default_and_locks_on_leaving() {
    let dir = tempfile::tempdir().unwrap();
    let (door, mut rooms) = away(dir.path(), true);
    rooms.background(&door, || door.lock());
    assert_eq!(door.locks.load(Ordering::SeqCst), 1);
    assert!(!door.locker_unlocked());
}

#[test]
fn after_one_minute_keeps_the_key_for_a_short_trip_and_locks_a_long_one() {
    let dir = tempfile::tempdir().unwrap();
    let (door, mut rooms) = away(dir.path(), true);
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
    let (door, mut rooms) = away(dir.path(), false);
    door.choose("minute");
    rooms.background(&door, || door.lock());
    assert_eq!(
        door.locks.load(Ordering::SeqCst),
        1,
        "nothing is left open to wait on"
    );
}

#[test]
fn a_failed_background_relock_wipes_the_prompt_and_forces_the_wall() {
    let dir = tempfile::tempdir().unwrap();
    let (door, mut rooms) = away(dir.path(), false);
    let opened = rooms.open(&door, "locker", "home", true).expect("wall");
    let unlock_selector = match opened.room.state.as_ref() {
        Some(wire::room::State::Ready(ready)) => ready.blocks.iter().find_map(|block| {
            let Some(wire::room_block::Kind::Wall(wall)) = block.kind.as_ref() else {
                return None;
            };
            wall.unlock
                .as_ref()
                .map(|unlock| unlock.selector_id.clone())
        }),
        _ => None,
    }
    .expect("the wall's unlock action");
    let tap = wire::RoomEvent {
        kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: unlock_selector,
            ..Default::default()
        })),
    };
    let _ = rooms
        .event(&door, opened.instance, &tap)
        .expect("unlock prompt");
    let prompt_id = rooms
        .take_effects()
        .iter()
        .find(|effect| {
            matches!(
                effect.kind.as_ref(),
                Some(wire::shell_effect::Kind::OwnerCheck(check)) if !check.cancel
            )
        })
        .expect("an owner check was requested")
        .effect_id;

    door.open.store(true, Ordering::SeqCst);
    let shown = rooms.background_lock_locker(&door, || Err::<(), _>("injected relock error"));
    assert!(
        door.locker_unlocked(),
        "the injected failure left the session open"
    );
    let wall = &shown[0].room;
    assert!(wall.secure);
    assert!(matches!(
        wall.state.as_ref(),
        Some(wire::room::State::Ready(ready))
            if ready.blocks.iter().any(|block| matches!(block.kind.as_ref(), Some(wire::room_block::Kind::Wall(_))))
    ));
    assert!(
        wall.status_line.as_ref().is_some_and(|line| line.refused),
        "the failure is said"
    );
    assert!(!snapshot::render(wall).contains("Bank login"));
    assert!(rooms.take_effects().iter().any(|effect| {
        effect.effect_id != prompt_id
            && matches!(
                effect.kind.as_ref(),
                Some(wire::shell_effect::Kind::OwnerCheck(check)) if check.cancel
            )
    }));
}
