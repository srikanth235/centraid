//! A Live Photo in the grid, the viewer and the editor.

use centraid_api_proto::core_v1 as wire;
use centraid_core::Handle;
use centraid_domain::apps::photos as reads;
use centraid_domain::read::Args;
use serde_json::{Value, json};
use wire::shell_effect_result::Outcome as Answer;

use super::promise_support::{
    call, command, last, open, phone, push, read, rendered, send, stage_bytes, tap,
};

struct Phone {
    handle: Handle,
    live: String,
    clip: String,
    still: String,
    _dir: tempfile::TempDir,
}

fn add(handle: &Handle, title: &str, clip: Option<&wire::StageHandle>) -> String {
    let still = stage_bytes(handle, "image/jpeg", title.as_bytes());
    let mut input = json!({
        "title": title, "width": 4000, "height": 3000,
        "blob": still.content_hash, "size": still.byte_size, "media_type": "image/jpeg",
    });
    if let Some(clip) = clip {
        input["motion_blob"] = json!(clip.content_hash);
        input["motion_size"] = json!(clip.byte_size);
        input["motion_duration_s"] = json!(2.5);
    }
    let added: Value = command(handle, "photo.add", input, title);
    added["id"].as_str().expect("an id").to_owned()
}

impl Phone {
    fn new(name: &str) -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = phone(dir.path(), name);
        let clip = stage_bytes(&handle, "video/quicktime", b"the waves move");
        let live = add(&handle, "Waves", Some(&clip));
        let still = add(&handle, "Lake", None);
        Self {
            handle,
            live,
            clip: clip.content_hash,
            still,
            _dir: dir,
        }
    }

    fn says(self, reduce_motion: bool) -> Self {
        call(
            &self.handle,
            wire::room_request::Kind::Facts(wire::RoomDeviceFacts {
                reduce_motion,
                ..Default::default()
            }),
        );
        self
    }

    fn open(&self, id: &str) -> wire::RoomShown {
        open(&self.handle, "photos");
        push(&self.handle, &format!("photos/photo/{id}"))
    }

    fn tap(&self, shown: &wire::RoomShown, selector: &str) -> wire::RoomShown {
        last(send(&self.handle, shown, tap(selector)))
    }

    fn clip_file(&self) -> String {
        let answer = self
            .handle
            .call(&wire::Request {
                kind: Some(wire::request::Kind::ContentUrls(wire::ContentUrlRequest {
                    refs: vec![wire::ContentRef {
                        content_id: self.clip.clone(),
                        ..Default::default()
                    }],
                })),
            })
            .expect("the lookup answers");
        let Some(wire::response::Kind::ContentUrls(urls)) = answer.kind else {
            panic!("not a lookup answer");
        };
        urls.urls[0].path.clone().expect("the clip is here")
    }
}

fn grid(shown: &wire::RoomShown) -> wire::RoomPhotoGrid {
    let room = shown.room.as_ref().expect("a room");
    let Some(wire::room::State::Ready(ready)) = &room.state else {
        panic!("not ready: {}", rendered(shown));
    };
    ready
        .blocks
        .iter()
        .find_map(|block| match &block.kind {
            Some(wire::room_block::Kind::PhotoGrid(grid)) => Some((**grid).clone()),
            _ => None,
        })
        .expect("a grid")
}

fn live(shown: &wire::RoomShown) -> wire::RoomLivePhoto {
    grid(shown)
        .viewer
        .expect("a viewer")
        .live
        .expect("a Live Photo")
}

#[test]
fn the_grid_marks_a_live_photo_and_no_other() {
    let phone = Phone::new("live-grid");
    let tiles: Vec<_> = grid(&open(&phone.handle, "photos"))
        .sections
        .into_iter()
        .flat_map(|section| section.tiles)
        .map(|tile| {
            let id = tile.thumb.expect("a picture").r#ref;
            (id, tile.badge, tile.a11y_label)
        })
        .collect();
    let of = |id: &str| tiles.iter().find(|tile| tile.0 == id).expect("a tile");
    assert_eq!(of(&phone.live).1, "Live");
    assert_eq!(of(&phone.live).2, "Waves. Live Photo");
    assert_eq!(of(&phone.still).1, "");
    assert_eq!(of(&phone.still).2, "Lake");
    let viewer = grid(&phone.open(&phone.still)).viewer.expect("a viewer");
    assert!(viewer.live.is_none());
}

#[test]
fn it_plays_once_on_opening_and_the_sound_is_off_each_time() {
    let phone = Phone::new("live-opens").says(false);
    let shown = phone.open(&phone.live);
    let first = live(&shown);
    assert_eq!((first.plays, first.sound_on), (1, false));
    assert_eq!(first.motion_ref, phone.clip);
    assert_eq!(first.hold_hint, "Hold the photo to play it again");
    assert_eq!((&*first.note, first.get.is_some()), ("", false));

    let shown = phone.tap(&shown, "viewer/live/sound");
    let loud = live(&shown);
    assert_eq!((loud.plays, loud.sound_on), (1, true));
    assert_eq!(loud.sound.expect("a button").label, "Turn sound off");
    let shown = phone.tap(&shown, "viewer/live/play");
    assert_eq!((live(&shown).plays, live(&shown).sound_on), (2, true));
    let shown = phone.tap(&shown, "viewer/verb/info");
    assert_eq!(live(&shown).plays, 2, "another key plays nothing");

    let again = live(&phone.open(&phone.live));
    assert_eq!((again.plays, again.sound_on), (1, false));
}

#[test]
fn with_reduced_motion_it_plays_only_when_asked() {
    let phone = Phone::new("live-reduced");
    assert_eq!(live(&phone.open(&phone.live)).plays, 0, "nothing said yet");
    let phone = phone.says(true);
    let shown = phone.open(&phone.live);
    let still = live(&shown);
    assert_eq!(still.plays, 0);
    assert!(still.play.is_some() && !still.hold_hint.is_empty());
    assert_eq!(live(&phone.tap(&shown, "viewer/live/play")).plays, 1);
}

#[test]
fn a_clip_that_is_not_here_says_so_and_a_failed_fetch_says_why() {
    let phone = Phone::new("live-away").says(false);
    std::fs::remove_file(phone.clip_file()).expect("the clip goes");
    let shown = phone.open(&phone.live);
    let away = live(&shown);
    assert_eq!(away.note, "The moving part isn’t on this phone yet.");
    assert_eq!((away.plays, &*away.motion_ref), (0, ""));
    assert!(away.play.is_none() && away.sound.is_none() && away.error.is_empty());
    assert_eq!(away.get.expect("an offer").label, "Get it");

    let shown = phone.tap(&shown, "viewer/live/get");
    assert!(!live(&shown).error.is_empty(), "{}", rendered(&shown));

    stage_bytes(&phone.handle, "video/quicktime", b"the waves move");
    let here = live(&phone.tap(&shown, "viewer/verb/info"));
    assert_eq!((here.plays, &*here.note, &*here.error), (1, "", ""));
    assert_eq!(here.motion_ref, phone.clip);
}

#[test]
fn editing_one_makes_a_still_and_says_so_first() {
    let phone = Phone::new("live-edit").says(false);
    open(&phone.handle, "photos");
    let editor = |id: &str| push(&phone.handle, &format!("photos/photo/{id}/edit"));
    let says = "Saves a new still photo. The Live Photo stays as it is.";
    assert!(!rendered(&editor(&phone.still)).contains(says));
    let shown = editor(&phone.live);
    assert!(rendered(&shown).contains(says), "{}", rendered(&shown));

    let shown = phone.tap(&shown, "edit/flip");
    let asked = send(&phone.handle, &shown, tap("header/save"));
    let effect = asked.effects.first().expect("the phone draws it");
    let drawn = stage_bytes(&phone.handle, "image/jpeg", b"the still copy");
    send(
        &phone.handle,
        &shown,
        wire::room_event::Kind::EffectResult(wire::ShellEffectResult {
            effect_id: effect.effect_id,
            outcome: Some(Answer::Picked(wire::ShellPicked {
                items: vec![wire::ShellPickedItem {
                    name: "Waves.jpg".to_owned(),
                    media_type: "image/jpeg".to_owned(),
                    size: drawn.byte_size,
                    stage_handle: Some(drawn),
                    ..Default::default()
                }],
            })),
        }),
    );
    let photos = read(&phone.handle, &reads::LIBRARY_GRID, &Args::new());
    assert_eq!(photos.len(), 3);
    let live_ones: Vec<_> = photos.iter().filter(|photo| photo.live).collect();
    assert_eq!(live_ones.len(), 1);
    assert_eq!(live_ones[0].id, phone.live);
}
