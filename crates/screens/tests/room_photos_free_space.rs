use std::sync::Mutex;

use centraid_api_proto::core_v1 as wire;
use centraid_screens::room::selector::Act;
use centraid_screens::room::{Done, Door, Refused, Rooms, photos, snapshot};

struct PhotoDoor {
    items: Vec<wire::Releasable>,
    released: Mutex<Vec<wire::ReleasedLocator>>,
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

    fn call(&self, request: &wire::Request) -> Result<wire::Response, Refused> {
        let kind = match request.kind.as_ref() {
            Some(wire::request::Kind::Releasable(_)) => {
                wire::response::Kind::Releasable(wire::ReleasableResponse {
                    verified: false,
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
    let door = PhotoDoor {
        items: vec![part("asset-1#still", 1, 20), part("asset-1#motion", 2, 30)],
        released: Mutex::new(Vec::new()),
    };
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
        .find(|effect| {
            matches!(
                effect.kind,
                Some(wire::shell_effect::Kind::ReleasePhotos(_))
            )
        })
        .expect("verification effect");
    let Some(wire::shell_effect::Kind::ReleasePhotos(request)) = effect.kind else {
        unreachable!()
    };
    assert_eq!(effect.effect_id >> 32, shown.instance);
    assert_eq!(rooms.top(&shown.tab).unwrap().instance, shown.instance);
    assert_eq!(request.verify.len(), 2);
    assert_eq!(request.verify[0].size, 20);
    assert_eq!(request.verify[1].size, 30);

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
    let door = PhotoDoor {
        items: vec![part("asset-1", 1, 20)],
        released: Mutex::new(Vec::new()),
    };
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
        .find(|effect| {
            matches!(
                effect.kind,
                Some(wire::shell_effect::Kind::ReleasePhotos(_))
            )
        })
        .expect("verification effect");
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

#[test]
fn a_changed_review_batch_never_reaches_os_deletion() {
    let mut door = PhotoDoor {
        items: vec![part("shown", 1, 20)],
        released: Mutex::default(),
    };
    let mut rooms = Rooms::new(photos::registry());
    let shown = rooms
        .open(&door, "photos/free-space", "home", true)
        .expect("review");
    door.items = vec![part("replacement", 2, 20)];
    rooms
        .event(&door, shown.instance, &tap("free-space/delete"))
        .expect("tap");
    assert!(!rooms.take_effects().iter().any(|effect| matches!(
        effect.kind,
        Some(wire::shell_effect::Kind::ReleasePhotos(_))
    )));
}
