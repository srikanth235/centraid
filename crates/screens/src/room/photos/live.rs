//! The moving part of a Live Photo in the viewer (PhotoLive).

use centraid_api_proto::core_v1 as wire;

use super::super::blocks;
use super::super::door::Door;
use super::super::screen::{Event, Outcome};
use super::super::selector::{Handler, Sel};
use super::{Away, EN, away, held_whole, located, stored};
use crate::strings::photo_live as words;

#[derive(Default)]
pub(super) struct Live {
    met: bool,
    plays: u32,
    sound: bool,
    error: Option<String>,
}

fn on_this_phone(door: &dyn Door, clip: &str) -> bool {
    let asked = wire::ContentRef {
        content_id: clip.to_owned(),
        ..Default::default()
    };
    located(door, vec![asked]).iter().any(held_whole)
}

/// Until the phone has said whether it reduces motion, nothing plays by itself.
fn may_play_by_itself(door: &dyn Door) -> bool {
    door.device_facts()
        .is_some_and(|facts| !facts.reduce_motion)
}

fn key(sel: &mut Sel, id: &str, label: &str, icon: &str) -> wire::RoomAction {
    blocks::action(
        sel,
        &format!("viewer/live/{id}"),
        label,
        icon,
        Handler::Tag(format!("live:{id}")),
    )
}

impl Live {
    /// `still_away` is set while the photo's own note already says that it is not here.
    pub(super) fn show(
        &mut self,
        sel: &mut Sel,
        door: &dyn Door,
        clip: Option<&str>,
        still_away: bool,
    ) -> Option<wire::RoomLivePhoto> {
        let clip = clip?;
        let mut live = wire::RoomLivePhoto {
            badge: words::live(EN),
            badge_icon: "LivePhoto".to_owned(),
            ..Default::default()
        };
        if on_this_phone(door, clip) {
            if !std::mem::replace(&mut self.met, true) && may_play_by_itself(door) {
                self.plays += 1;
            }
            clip.clone_into(&mut live.motion_ref);
            live.plays = self.plays;
            live.hold_hint = words::live_hold(EN);
            live.play = Some(key(sel, "play", &words::live_play(EN), "Play"));
            live.sound = Some(if self.sound {
                key(sel, "sound", &words::live_sound_off(EN), "Volume")
            } else {
                key(sel, "sound", &words::live_sound_on(EN), "VolumeOff")
            });
            live.sound_on = self.sound;
        } else if !still_away {
            if away(door, clip) == Some(Away::Absent) {
                live.note = words::live_absent(EN);
            } else {
                live.note = words::live_away(EN);
                live.get = Some(key(sel, "get", &words::live_get(EN), ""));
                live.error = self.error.clone().unwrap_or_default();
            }
        }
        Some(live)
    }

    pub(super) fn on(&mut self, e: &mut Event<'_>, id: &str, tag: &str) -> Option<Outcome> {
        match tag.strip_prefix("live:")? {
            "play" => self.plays += 1,
            "sound" => self.sound = !self.sound,
            "get" => {
                let photo = match stored(e.door, id) {
                    Ok(photo) => photo,
                    Err(why) => return Some(Outcome::refuse(&why)),
                };
                let clip = photo.motion_blob.as_deref()?;
                self.error = super::super::export::fetch_original(e, clip).err();
                if self.error.is_none() {
                    return Some(Outcome::say(&words::live_here(EN)));
                }
            }
            _ => return None,
        }
        Some(Outcome::default())
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::door::{Done, Refused};
    use super::super::super::selector::Act;
    use super::*;

    struct NotHere {
        absent: bool,
    }

    impl Door for NotHere {
        fn undo_generation(&self) -> u64 {
            0
        }

        fn act(&self, _: &Act) -> Result<Done, Refused> {
            unreachable!("showing a photo does not act")
        }

        fn undo(&self) -> Result<Done, Refused> {
            unreachable!("showing a photo does not undo")
        }

        fn now_ms(&self) -> i64 {
            0
        }

        fn call(&self, request: &wire::Request) -> Result<wire::Response, Refused> {
            let kind = match &request.kind {
                Some(wire::request::Kind::ContentUrls(_)) => {
                    wire::response::Kind::ContentUrls(wire::ContentUrls {
                        urls: vec![wire::ContentUrl {
                            source: wire::ContentSource::None as i32,
                            ..Default::default()
                        }],
                    })
                }
                Some(wire::request::Kind::RestoreState(asked)) => {
                    wire::response::Kind::RestoreState(wire::RestoreStateResponse {
                        absent: if self.absent {
                            asked.content_hashes.clone()
                        } else {
                            Vec::new()
                        },
                        ..Default::default()
                    })
                }
                _ => unreachable!("only where the clip is"),
            };
            Ok(wire::Response { kind: Some(kind) })
        }
    }

    #[test]
    fn a_clip_that_is_not_here_offers_to_get_it_only_when_a_backup_may_have_it() {
        let clip = "11".repeat(32);
        let shown = |absent: bool, still_away: bool| {
            Live::default()
                .show(
                    &mut Sel::default(),
                    &NotHere { absent },
                    Some(&clip),
                    still_away,
                )
                .expect("a Live Photo")
        };
        let away = shown(false, false);
        assert_eq!(away.badge, "Live");
        assert_eq!(away.note, "The moving part isn’t on this phone yet.");
        assert!(away.get.is_some() && away.play.is_none() && away.sound.is_none());
        assert_eq!((away.plays, &*away.motion_ref), (0, ""));

        let absent = shown(true, false);
        assert_eq!(absent.note, "The moving part wasn’t in the backup.");
        assert!(absent.get.is_none());

        let with_the_still = shown(false, true);
        assert_eq!(with_the_still.note, "");
        assert!(with_the_still.get.is_none());
    }
}
