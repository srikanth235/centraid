use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::read::Reader;
use centraid_identity::RecoveryPhrase;
use centraid_screens::room::{Done, Door, Refused, Rooms, snapshot};
use centraid_vault::clock::{FixedClock, SeededIds};

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";

struct DoorStillOpen {
    reader_path: std::path::PathBuf,
    unlocked: AtomicBool,
}

impl Door for DoorStillOpen {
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
        1_795_687_200_000
    }

    fn reader(&self) -> Result<Reader, Refused> {
        Reader::open(&self.reader_path).map_err(|_| Refused("unavailable".to_owned()))
    }

    fn locker_unlocked(&self) -> bool {
        self.unlocked.load(Ordering::SeqCst)
    }

    fn locker_failed_unlocks(&self) -> Result<(u32, Option<String>), Refused> {
        Ok((0, None))
    }
}

fn phone(path: &std::path::Path) -> Handle {
    let seed = RecoveryPhrase::parse(WORDS).expect("phrase").seed();
    let handle = Core::open(
        CoreConfig::new(path.join("vault.db"))
            .with_seed(seed, 0)
            .with_clock(
                Arc::new(FixedClock::at(1_795_687_200_000)),
                Arc::new(SeededIds::new("locker-background-failure")),
            ),
    )
    .expect("core");
    handle
        .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
        .expect("vault");
    handle
}

fn tap(selector: &str) -> wire::RoomEvent {
    wire::RoomEvent {
        kind: Some(wire::room_event::Kind::Tap(wire::RoomTap {
            selector_id: selector.to_owned(),
        })),
    }
}

#[test]
fn failed_background_relock_wipes_prompt_and_forces_real_locker_wall() {
    let temp = tempfile::tempdir().expect("tempdir");
    let core = phone(temp.path());
    let reader_path = core
        .with_vault(|vault| Ok(vault.path().to_owned()))
        .expect("vault path");
    let door = DoorStillOpen {
        reader_path,
        unlocked: AtomicBool::new(false),
    };
    let mut rooms = Rooms::new(centraid_screens::room::locker::registry());
    let opened = rooms
        .open(&door, "locker", "home", true)
        .expect("Locker wall");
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
    .expect("registered Locker unlock action");
    let _ = rooms
        .event(&door, opened.instance, &tap(&unlock_selector))
        .expect("unlock prompt");
    let prompt = rooms.take_effects();
    let prompt_id = prompt
        .iter()
        .find(|effect| {
            matches!(
                effect.kind.as_ref(),
                Some(wire::shell_effect::Kind::OwnerCheck(check)) if !check.cancel
            )
        })
        .expect("owner check was requested")
        .effect_id;

    door.unlocked.store(true, Ordering::SeqCst);
    let shown = rooms.background_lock_locker(&door, || Err::<(), _>("injected relock error"));
    assert!(door.locker_unlocked(), "injected Door remains unlocked");
    let wall = &shown[0].room;
    assert!(wall.secure);
    assert!(matches!(
        wall.state.as_ref(),
        Some(wire::room::State::Ready(ready))
            if matches!(ready.blocks[0].kind.as_ref(), Some(wire::room_block::Kind::Wall(_)))
    ));
    assert!(wall.status_line.as_ref().is_some_and(|line| line.refused));
    assert!(!snapshot::render(wall).contains("Bank login"));
    let cancellations = rooms.take_effects();
    assert!(cancellations.iter().any(|effect| {
        effect.effect_id != prompt_id
            && matches!(
                effect.kind.as_ref(),
                Some(wire::shell_effect::Kind::OwnerCheck(check)) if check.cancel
            )
    }));
}
