use std::sync::{Arc, Mutex};

use centraid_api_proto::core_v1 as wire;
use centraid_core::{Core, CoreConfig, Handle};
use centraid_domain::read::Reader;
use centraid_screens::room::selector::Act;
use centraid_screens::room::{Done, Door, Refused, Rooms, photos, snapshot};
use centraid_vault::clock::{FixedClock, SeededIds};
use serde_json::json;

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon art";
const ALBUM: &str = "01900000-0000-7000-8000-000000009401";

struct PhotoDoor {
    items: Vec<wire::Releasable>,
    released: Mutex<Vec<wire::ReleasedLocator>>,
    handle: Handle,
    _dir: tempfile::TempDir,
}

impl PhotoDoor {
    fn new(items: Vec<wire::Releasable>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let seed = centraid_identity::RecoveryPhrase::parse(WORDS)
            .expect("the vector parses")
            .seed();
        let handle = Core::open(
            CoreConfig::new(dir.path().join("vault.db"))
                .with_seed(seed, 0)
                .with_clock(
                    Arc::new(FixedClock::at(1_795_687_200_000)),
                    Arc::new(SeededIds::new("free-space")),
                ),
        )
        .expect("the core opens");
        handle
            .with_vault(|vault| Ok(vault.found("Household", "Ada")?))
            .unwrap();
        Self {
            items,
            released: Mutex::new(Vec::new()),
            handle,
            _dir: dir,
        }
    }
}

impl Door for PhotoDoor {
    fn undo_generation(&self) -> u64 {
        0
    }

    fn photo_delete_supported(&self) -> bool {
        true
    }

    fn act(&self, _act: &Act) -> Result<Done, Refused> {
        Err(Refused("unused".to_owned()))
    }

    fn undo(&self) -> Result<Done, Refused> {
        Err(Refused("unused".to_owned()))
    }

    fn now_ms(&self) -> i64 {
        0
    }

    fn reader(&self) -> Result<Reader, Refused> {
        let path = self
            .handle
            .with_vault(|vault| Ok(vault.path().to_owned()))
            .map_err(|e| Refused(e.to_string()))?;
        Reader::open(&path).map_err(|e| Refused(e.to_string()))
    }

    fn call(&self, request: &wire::Request) -> Result<wire::Response, Refused> {
        let kind = match request.kind.as_ref() {
            Some(wire::request::Kind::Releasable(_)) => {
                wire::response::Kind::Releasable(wire::ReleasableResponse {
                    items: self.items.clone(),
                    total_bytes: u64::MAX,
                })
            }
            Some(wire::request::Kind::Released(released)) => {
                *self.released.lock().unwrap() = released.locators.clone();
                wire::response::Kind::Released(wire::ReleasedResponse {
                    recorded: u32::try_from(released.locators.len()).unwrap_or(u32::MAX),
                })
            }
            Some(wire::request::Kind::Originals(_)) => {
                return self
                    .handle
                    .call(request)
                    .map_err(|e| Refused(format!("{e:?}")));
            }
            _ => return Err(Refused("unexpected request".to_owned())),
        };
        Ok(wire::Response { kind: Some(kind) })
    }
}

fn part(reference: &str, hash: u8, size: u64) -> wire::Releasable {
    wire::Releasable {
        os_ref: reference.to_owned(),
        content_hash: vec![hash; 32],
        size,
        media_type: "image/jpeg".to_owned(),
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
fn free_space_releases_only_the_exact_os_confirmed_live_photo_part() {
    let door = PhotoDoor::new(vec![
        part("asset-1#still", 1, 20),
        part("asset-1#motion", 2, 30),
    ]);
    let mut rooms = Rooms::new(photos::registry());
    let shown = rooms
        .open(&door, "photos/free-space", "home", true)
        .expect("review room");
    let summary = snapshot::render(&shown.room);
    assert!(
        summary.contains("1 photo, 50 bytes in this review batch"),
        "{summary}"
    );
    assert!(!summary.contains("exabyte"), "{summary}");
    let _ = rooms
        .event(&door, shown.instance, &tap("free-space/delete"))
        .expect("delete tap");
    let effect = rooms
        .take_effects()
        .into_iter()
        .find(|effect| matches!(effect.kind, Some(wire::shell_effect::Kind::PhotoDelete(_))))
        .expect("OS deletion effect");
    let Some(wire::shell_effect::Kind::PhotoDelete(request)) = effect.kind else {
        unreachable!()
    };
    assert_eq!(effect.effect_id >> 32, shown.instance);
    assert_eq!(rooms.top(&shown.tab).unwrap().instance, shown.instance);
    assert_eq!(request.items.len(), 2);
    assert_eq!(request.items[0].byte_size, 20);
    assert_eq!(request.items[1].byte_size, 30);

    let resolved = rooms
        .event(
            &door,
            shown.instance,
            &wire::RoomEvent {
                kind: Some(wire::room_event::Kind::EffectResult(
                    wire::ShellEffectResult {
                        effect_id: effect.effect_id,
                        outcome: Some(wire::shell_effect_result::Outcome::PhotoDeleted(
                            wire::ShellPhotoDeleted {
                                os_refs: vec!["asset-1#still".to_owned()],
                            },
                        )),
                    },
                )),
            },
        )
        .expect("receipt handled");
    let status = resolved
        .and_then(|shown| shown.room.status_line)
        .expect("confirmed deletion reports its result");
    assert!(!status.refused, "{}", status.sentence);
    assert!(status.sentence.starts_with("Freed "), "{}", status.sentence);
    assert_eq!(
        *door.released.lock().unwrap(),
        vec![wire::ReleasedLocator {
            content_hash: vec![1; 32],
            os_ref: "asset-1#still".to_owned()
        }]
    );
}

#[test]
fn free_space_cancel_does_not_release_any_hash() {
    let door = PhotoDoor::new(vec![part("asset-1", 1, 20)]);
    let mut rooms = Rooms::new(photos::registry());
    let shown = rooms
        .open(&door, "photos/free-space", "home", true)
        .expect("review room");
    let _ = rooms
        .event(&door, shown.instance, &tap("free-space/delete"))
        .expect("delete tap");
    let effect = rooms
        .take_effects()
        .into_iter()
        .find(|effect| matches!(effect.kind, Some(wire::shell_effect::Kind::PhotoDelete(_))))
        .expect("OS deletion effect");
    rooms
        .event(
            &door,
            shown.instance,
            &wire::RoomEvent {
                kind: Some(wire::room_event::Kind::EffectResult(
                    wire::ShellEffectResult {
                        effect_id: effect.effect_id,
                        outcome: Some(wire::shell_effect_result::Outcome::Failed(
                            wire::ShellFailed {
                                cancelled: true,
                                ..Default::default()
                            },
                        )),
                    },
                )),
            },
        )
        .expect("cancel receipt handled");
    assert!(door.released.lock().unwrap().is_empty());
}

fn kept(door: &PhotoDoor) -> Vec<String> {
    let answer = door
        .handle
        .call(&wire::Request {
            kind: Some(wire::request::Kind::Originals(wire::OriginalsRequest {
                op: Some(wire::originals_request::Op::Kept(wire::KeptAlbumsRead {})),
            })),
        })
        .expect("kept read");
    match answer.kind {
        Some(wire::response::Kind::Originals(answer)) => answer.kept_album_ids,
        other => panic!("not an originals answer: {other:?}"),
    }
}

#[test]
fn free_space_lists_albums_to_keep_and_a_switch_sets_the_kept_flag() {
    let door = PhotoDoor::new(vec![part("asset-1", 1, 20)]);
    door.handle
        .command(
            "container.create",
            &json!({ "id": ALBUM, "kind": "album", "title": "Coorg trip" }),
            "album",
        )
        .expect("album");
    let mut rooms = Rooms::new(photos::registry());
    let shown = rooms
        .open(&door, "photos/free-space", "home", true)
        .expect("review room");
    let page = snapshot::render(&shown.room);
    assert!(
        page.contains("Always keep on this phone")
            && page.contains("Coorg trip")
            && page.contains("Photos in these albums stay on this phone."),
        "{page}"
    );
    let foot = shown
        .room
        .foot
        .as_ref()
        .expect("the verb is pinned at the foot");
    assert_eq!(foot.label, "Free up space");
    assert!(kept(&door).is_empty());

    let _ = rooms
        .event(
            &door,
            shown.instance,
            &tap(&format!("free-space/keep/{ALBUM}")),
        )
        .expect("switch handled");
    assert_eq!(kept(&door), [ALBUM]);
    let _ = rooms
        .event(
            &door,
            shown.instance,
            &tap(&format!("free-space/keep/{ALBUM}")),
        )
        .expect("switch handled");
    assert!(kept(&door).is_empty(), "a second flip lets the album go");
}
