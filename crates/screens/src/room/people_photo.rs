//! A person's picture: chosen from Photos or taken for it, then cut to a circle.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{people as reads, photos};
use centraid_domain::read::Args;
use serde_json::{Value, json};

use super::attachments;
use super::blocks::{self, glyph};
use super::door::{Door, Refused};
use super::form::{self, Explicit, Save};
use super::frame::room;
use super::photos::{choices, gallery};
use super::screen::{Build, Event, Input, LastPage, Nav, Outcome, RoomScreen};
use super::selector::{Act, Handler};
use crate::strings::{Locale, fill, people as words, photos as photo_words, shared};

const EN: Locale = Locale::En;
/// The side of the picture kept, in pixels.
const SIDE: u32 = 512;
const LEAST: u32 = 200;
const PAGE: usize = 50;
const SHOT: &str = "photo:shot";
const CUT: &str = "photo:cut";

fn library(person: &str) -> String {
    format!("person/{person}/photo")
}

/// What the picture is cut from.
#[derive(Clone, PartialEq, Eq)]
enum Source {
    Kept(String),
    /// A shot by its hash, held by the phone and kept nowhere in the vault.
    Shot(String),
}

pub(super) struct PersonPhoto {
    person: String,
    linked: bool,
    loaded: usize,
    source: Option<Source>,
    /// Left, top, width and height in thousandths, once the photo has shown.
    cut: Option<(u32, u32, u32, u32)>,
    drawing: bool,
}

/// The sheet a route under a person's page names.
pub(super) fn resolve(rest: &str) -> Option<PersonPhoto> {
    let (person, from) = rest.split_once("/photo")?;
    let (linked, source) = match from {
        "" => (false, None),
        "/linked" => (true, None),
        _ => (
            false,
            Some(Source::Shot(from.strip_prefix("/taken/")?.to_owned())),
        ),
    };
    Some(PersonPhoto {
        person: person.to_owned(),
        linked,
        loaded: PAGE,
        source,
        cut: None,
        drawing: false,
    })
}

fn first_name(name: &str) -> String {
    name.split_whitespace()
        .next()
        .unwrap_or_default()
        .to_owned()
}

fn set(person: &str, blob: Value) -> Act {
    Act::new("person.set_avatar", json!({ "id": person, "blob": blob }))
}

pub(super) fn menu(b: &mut Build<'_>, person: &reads::PersonDetail) -> wire::RoomMenu {
    let route = library(&person.id);
    let linked = b
        .run(
            &reads::PICTURES_COUNT,
            &Args::new().text("person", &person.id),
        )
        .ok()
        .and_then(|count| count.rows.into_iter().next())
        .and_then(|count| u64::try_from(count.0).ok())
        .unwrap_or_default();
    let mut item = |id: &str, label: &str, icon: &str, handler| {
        blocks::iconed_item(
            blocks::menu_item(&mut b.sel, &format!("photo/{id}"), label, handler),
            icon,
        )
    };
    let mut items = vec![item(
        "library",
        &words::photo_from_photos(EN),
        "Image",
        Handler::Open(route.clone()),
    )];
    if linked > 0 {
        let label = fill(
            &words::photo_linked(EN),
            &[("name", &first_name(&person.title))],
        );
        items.push(wire::RoomMenuItem {
            secondary: photo_words::photos_count(EN, linked),
            ..item(
                "linked",
                &label,
                "User",
                Handler::Open(format!("{route}/linked")),
            )
        });
    }
    if b.door.has_camera() {
        items.push(item(
            "take",
            &words::photo_take(EN),
            "Camera",
            Handler::Tag("photo:take".to_owned()),
        ));
    }
    if person.avatar.is_some() {
        items.push(wire::RoomMenuItem {
            destructive: true,
            ..item(
                "remove",
                &words::photo_remove(EN),
                "Trash",
                Handler::Tag("photo:remove".to_owned()),
            )
        });
    }
    let sections = vec![blocks::menu_section("", items)];
    blocks::menu("photo/menu", sections, &mut b.sel)
}

/// The page's own answers to the menu that need no sheet, and to the camera.
pub(super) fn on(e: &Event<'_>, tag: &str, input: &Input, person: &str) -> Option<Outcome> {
    Some(match tag {
        "photo:take" => Outcome::effect(
            SHOT,
            wire::shell_effect::Kind::PickPhoto(wire::ShellPickPhoto {
                camera: true,
                ..Default::default()
            }),
        ),
        SHOT => match attachments::picked("camera", input) {
            Ok(Some(shot)) if shot.media_type.starts_with("image/") => {
                Outcome::push(&format!("{}/taken/{}", library(person), shot.blob))
            }
            Ok(None) => Outcome::default(),
            Ok(Some(_)) => Outcome::refuse(&shared::attachment_unavailable(EN)),
            Err(refused) => Outcome::refuse(&refused),
        },
        "photo:remove" => match e.door.act(&set(person, Value::Null)) {
            Ok(done) => Outcome::done(&words::photo_removed(EN), done.undo),
            Err(refused) => Outcome::refuse(&refused.0),
        },
        _ => return None,
    })
}

/// Where the phone finds the photo to cut: the picture kept of it when the original is only in the
/// phone's library, which holds many times what the circle needs.
fn found(door: &dyn Door, source: &Source) -> Option<(String, String)> {
    match source {
        Source::Kept(id) => {
            let answer = door.call(&wire::Request {
                kind: Some(wire::request::Kind::ContentUrls(wire::ContentUrlRequest {
                    refs: vec![wire::ContentRef {
                        content_id: id.clone(),
                        owner_type: "photo".to_owned(),
                        owner_id: id.clone(),
                        picture: true,
                        tile: false,
                    }],
                })),
            });
            let Ok(wire::Response {
                kind: Some(wire::response::Kind::ContentUrls(answer)),
            }) = answer
            else {
                return None;
            };
            let url = answer.urls.into_iter().next()?;
            let path = url.path.or(url.kept_path).filter(|path| !path.is_empty());
            match path {
                Some(path) => Some((path, String::new())),
                None => (!url.os_ref.is_empty()).then(|| (String::new(), url.os_ref)),
            }
        }
        Source::Shot(hash) => {
            let answer = door.call(&wire::Request {
                kind: Some(wire::request::Kind::FetchOriginal(
                    wire::FetchOriginalRequest {
                        content_hash: super::export::decode_hash(hash)?,
                        paint_marks: false,
                    },
                )),
            });
            match answer.ok()?.kind? {
                wire::response::Kind::FetchOriginal(fetched) if !fetched.path.is_empty() => {
                    Some((fetched.path, String::new()))
                }
                _ => None,
            }
        }
    }
}

impl PersonPhoto {
    fn name(&self, b: &mut Build<'_>) -> Result<String, Refused> {
        let found = b.run(
            &reads::BY_ID,
            &Args::new()
                .text("id", &self.person)
                .int("now", b.door.now_ms()),
        )?;
        found
            .rows
            .into_iter()
            .next()
            .map(|person| person.title)
            .ok_or_else(|| Refused(words::not_found(EN)))
    }

    fn grid(&self, b: &mut Build<'_>, name: &str) -> Result<wire::Room, Refused> {
        let (title, tiles, more) = if self.linked {
            let person = Args::new().text("person", &self.person);
            let found = b.pages(&reads::PICTURES, &person, self.loaded, LastPage::Keep)?;
            let ids: Vec<String> = found.rows.into_iter().map(|row| row.0).collect();
            let title = fill(&words::photo_linked(EN), &[("name", &first_name(name))]);
            (title, gallery::tiles(b, &ids)?, found.next.is_some())
        } else {
            let mut found = b.pages(
                &photos::LIBRARY_GRID,
                &Args::new(),
                self.loaded,
                LastPage::Keep,
            )?;
            found.rows.reverse();
            (
                words::photo_from_photos(EN),
                found.rows,
                found.next.is_some(),
            )
        };
        let named: Vec<(String, String)> = tiles
            .into_iter()
            .filter(|tile| tile.form == "photo")
            .map(|tile| {
                let alt = if tile.title.is_empty() {
                    photo_words::kind_photo(EN)
                } else {
                    tile.title
                };
                (tile.id, alt)
            })
            .collect();
        let content = if named.is_empty() && !more {
            blocks::empty(
                glyph("Image", "photos"),
                &photo_words::empty_library_title(EN),
                None,
            )
        } else {
            let next = if more {
                b.sel.next_page("photo/more", "photo-grid")
            } else {
                String::new()
            };
            choices(b, &named, next, !self.linked, |id| {
                Handler::Tag(format!("photo:choose:{id}"))
            })
        };
        Ok(room(wire::RoomKind::Sheet, &self.key())
            .title(&title)
            .back(&mut b.sel, &shared::kit_dismiss(EN))
            .ready(vec![content])
            .build())
    }

    fn circle(&self, b: &mut Build<'_>, name: &str, source: &Source) -> wire::Room {
        let (photo, note) = match source {
            Source::Kept(id) => (
                wire::RoomThumb {
                    r#ref: id.clone(),
                    ..Default::default()
                },
                words::photo_stays(EN),
            ),
            Source::Shot(hash) => (
                wire::RoomThumb {
                    content_hash: hash.clone(),
                    media_type: "image/jpeg".to_owned(),
                    ..Default::default()
                },
                fill(&words::photo_only_here(EN), &[("name", &first_name(name))]),
            ),
        };
        let (x, y, w, h) = self.cut.unwrap_or_default();
        let leave = if matches!(source, Source::Kept(_)) {
            Handler::Tag("photo:other".to_owned())
        } else {
            Handler::Back
        };
        let done = form::done(
            &mut b.sel,
            Explicit {
                save_label: &words::photo_use(EN),
                save: Handler::Tag("photo:use".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: leave,
                save_enabled: self.cut.is_some() && !self.drawing,
                dirty: false,
                drafted: false,
            },
        );
        let circle = wire::RoomPhotoCircle {
            selector_id: blocks::canvas(&mut b.sel, "photo/circle", "photo:circle"),
            photo: Some(wire::RoomThumb {
                alt: name.to_owned(),
                hue_key: "people".to_owned(),
                ..photo
            }),
            crop_x_milli: x,
            crop_y_milli: y,
            crop_w_milli: w,
            crop_h_milli: h,
            least_milli: LEAST,
            hint: words::photo_hint(EN),
            size_label: words::photo_size(EN),
        };
        room(wire::RoomKind::Sheet, &self.key())
            .title(&words::photo_title(EN))
            .ready(vec![
                form::form(Vec::new(), Vec::new(), Save::Explicit(done)),
                blocks::photo_circle(circle),
                blocks::footer(&note),
            ])
            .build()
    }

    fn keep(&mut self, cropped: &wire::RoomPhotoCropped) {
        let (w, h) = (
            cropped.crop_w_milli.min(1000),
            cropped.crop_h_milli.min(1000),
        );
        if w == 0 || h == 0 || w.max(h) + 1 < LEAST {
            return;
        }
        let (x, y) = (
            cropped.crop_x_milli.min(1000 - w),
            cropped.crop_y_milli.min(1000 - h),
        );
        self.cut = Some((x, y, w, h));
    }

    fn draw(&mut self, e: &Event<'_>) -> Outcome {
        let (Some(source), Some((x, y, w, h))) = (&self.source, self.cut) else {
            return Outcome::default();
        };
        let Some((path, os_ref)) = found(e.door, source) else {
            return Outcome::refuse(&shared::original_unavailable(EN));
        };
        self.drawing = true;
        Outcome::effect(
            CUT,
            wire::shell_effect::Kind::RenderEdit(Box::new(wire::ShellRenderEdit {
                path,
                os_ref,
                name: "person.jpg".to_owned(),
                crop_x_milli: x,
                crop_y_milli: y,
                crop_w_milli: w,
                crop_h_milli: h,
                out_width: SIDE,
                out_height: SIDE,
                ..Default::default()
            })),
        )
    }

    fn wear(&mut self, e: &Event<'_>, input: &Input) -> Outcome {
        self.drawing = false;
        let blob = match attachments::picked("edited", input) {
            Ok(Some(drawn)) => drawn.blob,
            Ok(None) => return Outcome::default(),
            Err(refused) => return Outcome::refuse(&refused),
        };
        match e.door.act(&set(&self.person, Value::String(blob))) {
            Ok(done) => Outcome {
                nav: Nav::Pop,
                ..Outcome::done(&words::photo_changed(EN), done.undo)
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

impl RoomScreen for PersonPhoto {
    fn key(&self) -> String {
        let route = library(&self.person);
        match &self.source {
            Some(Source::Shot(hash)) => format!("{route}/taken/{hash}"),
            _ if self.linked => format!("{route}/linked"),
            _ => route,
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let drawn = self.name(b).and_then(|name| match self.source.clone() {
            Some(source) => Ok(self.circle(b, &name, &source)),
            None => self.grid(b, &name),
        });
        drawn.unwrap_or_else(|refused| {
            room(wire::RoomKind::Sheet, &self.key())
                .title(&words::photo_title(EN))
                .back(&mut b.sel, &shared::kit_dismiss(EN))
                .failed(&mut b.sel, &refused.0, &shared::kit_retry(EN))
                .build()
        })
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        match (tag, input) {
            ("photo:circle", Input::Canvas(wire::room_canvas_event::Kind::PhotoCrop(cropped))) => {
                self.keep(cropped);
            }
            ("photo:other", _) => {
                self.source = None;
                self.cut = None;
            }
            ("photo:use", _) if !self.drawing => return self.draw(e),
            (CUT, _) => return self.wear(e, input),
            ("next:photo-grid", _) => self.loaded += PAGE,
            _ => {
                if let Some(id) = tag.strip_prefix("photo:choose:") {
                    self.source = Some(Source::Kept(id.to_owned()));
                }
            }
        }
        Outcome::default()
    }
}
