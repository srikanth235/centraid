//! THE PLACE SHEET: where a reminder rings, chosen from the places the vault already knows or from
//! where the phone is now. Nothing here looks an address up or draws a map.

use centraid_api_proto::core_v1::{self as wire, shell_effect_result::Outcome as Answer};
use centraid_domain::apps::known_places::{self, KnownPlace, NAMED, OF_EVENTS, OF_REMINDERS};
use centraid_domain::apps::reminders::TaskDetail;
use centraid_vault::alerts::places::{DEFAULT_RADIUS_M, Turn};
use serde_json::{Map, Value, json};

use super::blocks;
use super::form::{self, Explicit, Save};
use super::frame::room;
use super::screen::{Build, Event, Input, Outcome};
use super::selector::Handler;
use crate::strings::{Locale, fill, reminder_place as words, shared};

const EN: Locale = Locale::En;
const SEARCH: &str = "place_search";
const NAME: &str = "place_name";
const LOCATED: &str = "place:located";
const NEAR: [i64; 4] = [100, 150, 300, 1000];
/// A fix no better than this names a neighbourhood, not a place.
const ROUGH_M: f64 = 1000.0;
/// Two known places under one name and this close, in degrees, are one place.
const SAME: f64 = 0.002;

type Point = (f64, f64);

/// Where a reminder is, and whether it rings there.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Place {
    name: String,
    point: Option<Point>,
    radius_m: Option<f64>,
    /// `enter` or `leave`; empty for a place that rings nothing.
    proximity: String,
}

impl Place {
    pub(super) fn of(task: &TaskDetail) -> Self {
        Self {
            name: task.location_name.clone().unwrap_or_default(),
            point: task.location_lat.zip(task.location_lon),
            radius_m: task.location_radius_m,
            proximity: task.location_proximity.clone().unwrap_or_default(),
        }
    }

    pub(super) fn is_none(&self) -> bool {
        self.name.is_empty() && self.point.is_none()
    }

    pub(super) fn rings(&self) -> bool {
        !self.proximity.is_empty()
    }

    fn radius(&self) -> i64 {
        self.radius_m.unwrap_or(DEFAULT_RADIUS_M).round() as i64
    }

    fn title(&self) -> String {
        match (self.name.is_empty(), self.point) {
            (true, Some((lat, lon))) => format!("{lat:.4}, {lon:.4}"),
            _ => self.name.clone(),
        }
    }

    /// "Corner Market · When I arrive · 150 metres", or the name alone when it rings nothing.
    pub(super) fn says(&self) -> String {
        let mut said = vec![self.title()];
        if self.rings() {
            said.push(if self.proximity == "leave" {
                words::leave(EN)
            } else {
                words::arrive(EN)
            });
            said.push(distance(self.radius()));
        }
        said.join(" · ")
    }

    pub(super) fn draft(&self) -> Value {
        json!({
            "name": self.name, "lat": self.point.map(|point| point.0),
            "lon": self.point.map(|point| point.1), "radius_m": self.radius_m,
            "proximity": self.proximity,
        })
    }

    pub(super) fn of_draft(held: &Value) -> Self {
        let text = |name: &str| held[name].as_str().unwrap_or_default().to_owned();
        Self {
            name: text("name"),
            point: held["lat"].as_f64().zip(held["lon"].as_f64()),
            radius_m: held["radius_m"].as_f64(),
            proximity: text("proximity"),
        }
    }

    /// The five inputs of `task.add` and `task.edit`, whole: what this place does not say is cleared.
    pub(super) fn send(&self, payload: &mut Map<String, Value>) {
        let word = |text: &str| (!text.is_empty()).then(|| text.to_owned());
        for (name, value) in [
            ("location_name", json!(word(&self.name))),
            ("location_lat", json!(self.point.map(|point| point.0))),
            ("location_lon", json!(self.point.map(|point| point.1))),
            ("location_radius_m", json!(self.radius_m)),
            ("location_proximity", json!(word(&self.proximity))),
        ] {
            payload.insert(name.to_owned(), value);
        }
    }
}

fn distance(metres: i64) -> String {
    if metres == 1000 {
        words::one_kilometre(EN)
    } else {
        words::metres(EN, metres.unsigned_abs())
    }
}

/// A place offered on the sheet, and where the vault knows it from.
struct Offer {
    name: String,
    point: Point,
    from: String,
}

pub(super) struct PlaceSheet {
    leave: bool,
    radius: i64,
    chosen: Option<(String, Point)>,
    /// Where the phone said it is and to within how many metres, once it has.
    here: Option<(Point, f64)>,
    finding: bool,
    /// Why the phone could not say.
    lost: Option<String>,
    had_one: bool,
    offers: Vec<Offer>,
}

/// What a tag did to the open sheet.
pub(super) enum Heard {
    Open(Box<Outcome>),
    Closed,
    /// Done or Remove, with the place to keep.
    Place(Place),
}

impl PlaceSheet {
    pub(super) fn open(place: &Place, fields: &mut super::field::Fields) -> Self {
        fields.reset(SEARCH, "");
        fields.reset(NAME, "");
        Self {
            leave: place.proximity == "leave",
            radius: place.radius(),
            chosen: place.point.map(|point| (place.title(), point)),
            here: None,
            finding: false,
            lost: None,
            had_one: !place.is_none(),
            offers: Vec::new(),
        }
    }

    fn offered(&self, b: &mut Build<'_>) -> Result<Vec<Offer>, String> {
        let args = known_places::args(b.ui.fields.value(SEARCH).unwrap_or(""));
        let mut read = |source: &centraid_domain::read::Read<KnownPlace>| {
            b.run(source, &args)
                .map(|answer| answer.rows)
                .map_err(|refused| refused.0)
        };
        let mut offers: Vec<Offer> = Vec::new();
        let mut offer = |known: KnownPlace, from: String| {
            let point = (known.lat, known.lon);
            let same = |held: &Offer| {
                held.name.eq_ignore_ascii_case(&known.name)
                    && (held.point.0 - point.0).abs() < SAME
                    && (held.point.1 - point.1).abs() < SAME
            };
            if !offers.iter().any(same) {
                offers.push(Offer {
                    name: known.name,
                    point,
                    from,
                });
            }
        };
        for known in read(&OF_REMINDERS)? {
            let from = match u64::try_from(known.held) {
                Ok(open) if open > 0 => words::reminders_here(EN, open),
                _ => words::from_reminder(EN),
            };
            offer(known, from);
        }
        for known in read(&OF_EVENTS)? {
            offer(known, words::from_event(EN));
        }
        for known in read(&NAMED)? {
            let from = if known.held > 0 {
                words::from_photos(EN)
            } else {
                words::named(EN)
            };
            offer(known, from);
        }
        Ok(offers)
    }

    pub(super) fn room(&mut self, b: &mut Build<'_>, key: &str) -> wire::Room {
        let frame = room(wire::RoomKind::Sheet, key).title(&words::title(EN));
        let offers = match self.offered(b) {
            Ok(offers) => offers,
            Err(sentence) => {
                return frame
                    .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                    .build();
            }
        };
        let when = form::choice(
            &mut b.sel,
            "place_when",
            &words::when(EN),
            wire::RoomChoiceStyle::Segmented,
            vec![
                blocks::option("enter", &words::arrive(EN), !self.leave),
                blocks::option("leave", &words::leave(EN), self.leave),
            ],
        )
        .label_hidden();
        let search = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            SEARCH,
            "",
            wire::RoomTextKind::Search,
            "",
            80,
        )
        .hint(&words::search(EN));
        let save = form::done(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_done(EN),
                save: Handler::Tag("place:done".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Tag("place:cancel".to_owned()),
                save_enabled: self.chosen.is_some() || self.here.is_some(),
                dirty: false,
                drafted: false,
            },
        );
        let mut content = vec![form::form(
            vec![when.build(), search.build()],
            Vec::new(),
            Save::Explicit(save),
        )];

        let pin = || blocks::glyph_mark("MapPin", "");
        let hint = match (&self.lost, self.here) {
            _ if self.finding => words::finding(EN),
            (Some(why), _) => why.clone(),
            (None, Some((_, within))) => words::found(EN, within.ceil().max(1.0) as u64),
            (None, None) => words::here_hint(EN),
        };
        let mut rows = vec![
            blocks::row(
                &mut b.sel,
                "place/here",
                &words::here(EN),
                Handler::Tag("place:here".to_owned()),
            )
            .meta(&hint)
            .mark(pin())
            .selected(self.here.is_some())
            .into_block(),
        ];
        let is_chosen = |name: &str, point: Point| {
            self.here.is_none()
                && self
                    .chosen
                    .as_ref()
                    .is_some_and(|(held, at)| held == name && *at == point)
        };
        if self.here.is_none()
            && let Some((name, point)) = &self.chosen
            && !offers
                .iter()
                .any(|offer| is_chosen(&offer.name, offer.point) && offer.point == *point)
        {
            rows.push(
                blocks::still_row(&mut b.sel, "place/chosen", name)
                    .mark(pin())
                    .selected(true)
                    .into_block(),
            );
        }
        for (at, offer) in offers.iter().enumerate() {
            rows.push(
                blocks::row(
                    &mut b.sel,
                    &format!("place/known/{at}"),
                    &offer.name,
                    Handler::Tag(format!("place:known:{at}")),
                )
                .meta(&offer.from)
                .mark(pin())
                .selected(is_chosen(&offer.name, offer.point))
                .into_block(),
            );
        }
        content.push(
            blocks::section(&mut b.sel, "section/places", "")
                .blocks(rows)
                .into_block(),
        );
        if self.here.is_some() {
            let name = form::text(
                &mut b.sel,
                &mut b.ui.fields,
                NAME,
                &words::name(EN),
                wire::RoomTextKind::Line,
                "",
                80,
            )
            .hint(&words::name_hint(EN));
            content.push(form::form(vec![name.build()], Vec::new(), Save::None));
        }
        if offers.is_empty() && !b.ui.fields.value(SEARCH).unwrap_or("").trim().is_empty() {
            content.push(blocks::footnote(&words::no_match(EN)));
        }
        let mut near: Vec<i64> = NEAR.to_vec();
        if !near.contains(&self.radius) {
            near.push(self.radius);
            near.sort_unstable();
        }
        let near = form::choice(
            &mut b.sel,
            "place_near",
            &words::near(EN),
            wire::RoomChoiceStyle::Menu,
            near.into_iter()
                .map(|metres| {
                    blocks::option(
                        &metres.to_string(),
                        &distance(metres),
                        metres == self.radius,
                    )
                })
                .collect(),
        );
        content.push(form::form(vec![near.build()], Vec::new(), Save::None));
        if self.chosen.is_some() || self.here.is_some() || self.lost.is_some() {
            content.extend(will_not_ring(b, None));
        }
        content.push(blocks::footnote(&words::about(EN)));
        if b.door.platform() == "android" {
            content.push(blocks::footnote(&words::android_late(EN)));
        }
        if self.had_one {
            let remove = blocks::destructive(
                &mut b.sel,
                "place/remove",
                &words::remove(EN),
                "",
                Handler::Tag("place:remove".to_owned()),
            );
            content.push(blocks::action_stack(vec![remove]));
        }
        self.offers = offers;
        frame.ready(content).build()
    }

    /// Answers the sheet's own tags; `None` for any other, which leaves the sheet as it was.
    pub(super) fn on(
        slot: &mut Option<Self>,
        e: &mut Event<'_>,
        tag: &str,
        input: &Input,
    ) -> Option<Heard> {
        if !tag.starts_with("place") {
            return None;
        }
        if let Some(outcome) = answer(tag) {
            return Some(Heard::Open(Box::new(outcome)));
        }
        let Some(sheet) = slot else {
            return Some(Heard::Closed);
        };
        match (tag, input) {
            ("place:cancel", _) => {
                *slot = None;
                return Some(Heard::Closed);
            }
            ("place:remove", _) => {
                *slot = None;
                return Some(Heard::Place(Place::default()));
            }
            ("place:done", _) => {
                let chosen = match sheet.here {
                    Some((point, _)) => {
                        let name = e.ui.fields.value(NAME).unwrap_or("").trim().to_owned();
                        if name.is_empty() {
                            return Some(Heard::Open(Box::new(Outcome::refuse(
                                &words::name_first(EN),
                            ))));
                        }
                        Some((name, point))
                    }
                    None => sheet.chosen.take(),
                };
                let Some((name, point)) = chosen else {
                    *slot = None;
                    return Some(Heard::Closed);
                };
                let place = Place {
                    name,
                    point: Some(point),
                    radius_m: Some(sheet.radius as f64),
                    proximity: if sheet.leave { "leave" } else { "enter" }.to_owned(),
                };
                *slot = None;
                return Some(Heard::Place(place));
            }
            ("place_when", Input::Option(way)) => sheet.leave = way == "leave",
            ("place_near", Input::Option(metres)) => {
                sheet.radius = metres.parse().unwrap_or(sheet.radius);
            }
            ("place:here", _) => {
                sheet.finding = true;
                sheet.lost = None;
                let read = matches!(
                    e.door.alert_facts().location,
                    Some(wire::LocationAccess::Granted | wire::LocationAccess::WhileOpen)
                );
                return Some(Heard::Open(Box::new(if read {
                    find()
                } else {
                    ask(false)
                })));
            }
            (LOCATED, Input::Effect(result)) => match &result.outcome {
                Some(Answer::Position(fix)) if std::mem::take(&mut sheet.finding) => {
                    if fix.accuracy_m > ROUGH_M {
                        sheet.lost = Some(words::rough(EN));
                    } else {
                        sheet.here = Some(((fix.latitude, fix.longitude), fix.accuracy_m));
                    }
                }
                Some(Answer::Grant(answer))
                    if sheet.finding && answer.grant() == wire::FollowGrant::Granted =>
                {
                    return Some(Heard::Open(Box::new(find())));
                }
                _ if std::mem::take(&mut sheet.finding) => sheet.lost = Some(words::not_found(EN)),
                _ => {}
            },
            _ => {
                if let Some(at) = tag.strip_prefix("place:known:")
                    && let Some(offer) = at.parse().ok().and_then(|at: usize| sheet.offers.get(at))
                {
                    sheet.chosen = Some((offer.name.clone(), offer.point));
                    sheet.here = None;
                    sheet.lost = None;
                    sheet.finding = false;
                    if matches!(
                        e.door.alert_facts().location,
                        None | Some(wire::LocationAccess::NotAsked)
                    ) {
                        return Some(Heard::Open(Box::new(ask(false))));
                    }
                }
            }
        }
        Some(Heard::Open(Box::default()))
    }
}

/// Ask to know where this phone is, precisely; `always` for a phone that only tells an open app.
fn ask(always: bool) -> Outcome {
    locate(wire::ShellCurrentLocation {
        ask_permission: true,
        precise: true,
        always,
    })
}

fn find() -> Outcome {
    locate(wire::ShellCurrentLocation {
        precise: true,
        ..Default::default()
    })
}

fn locate(request: wire::ShellCurrentLocation) -> Outcome {
    Outcome::effect(LOCATED, wire::shell_effect::Kind::CurrentLocation(request))
}

/// What stops a place alert from ringing on this phone, and the key that mends it. `id` names a
/// saved reminder, which may also be waiting for its turn.
pub(super) fn note(
    b: &mut Build<'_>,
    id: Option<&str>,
) -> Option<(String, Option<wire::RoomAction>)> {
    use wire::LocationAccess as A;
    b.watch(&["alerts"]);
    let turn = id.map_or(Turn::Ours, |id| b.door.place_turn(id));
    if turn == Turn::Phones {
        return None;
    }
    let (line, label, tag) = match b.door.alert_facts().location {
        Some(A::NotAsked) => (words::not_asked(EN), words::allow(EN), "place:allow"),
        Some(A::Denied) => (
            words::refused(EN),
            words::open_settings(EN),
            "place:settings",
        ),
        Some(A::Imprecise) => (
            words::imprecise(EN),
            words::open_settings(EN),
            "place:settings",
        ),
        Some(A::SwitchedOff) => (
            words::switched_off(EN),
            words::open_settings(EN),
            "place:switch",
        ),
        Some(A::WhileOpen) => (words::while_open(EN), words::always(EN), "place:always"),
        None | Some(A::Unspecified | A::Granted) => {
            let Turn::Waits(most) = turn else { return None };
            return Some((words::waits(EN, most as u64), None));
        }
    };
    let key = blocks::action(
        &mut b.sel,
        "place/access",
        &label,
        "",
        Handler::Tag(tag.to_owned()),
    );
    Some((line, Some(key)))
}

pub(super) fn will_not_ring(b: &mut Build<'_>, id: Option<&str>) -> Option<wire::RoomBlock> {
    note(b, id).map(|(line, key)| blocks::line(&line, key))
}

/// What the key beside [`will_not_ring`]'s sentence does, on any page that draws it.
pub(super) fn answer(tag: &str) -> Option<Outcome> {
    let settings = |system: &str| {
        Outcome::effect(
            "place:settled",
            wire::shell_effect::Kind::OpenSettings(wire::ShellOpenSettings {
                system: system.to_owned(),
                ..Default::default()
            }),
        )
    };
    Some(match tag {
        "place:allow" => ask(false),
        "place:always" => ask(true),
        "place:settings" => settings("location"),
        "place:switch" => settings("location_services"),
        _ => return None,
    })
}

/// The alert's own sentence, as it rings.
pub(super) fn rang(name: Option<&str>, leave: bool) -> String {
    match name.map(str::trim).filter(|name| !name.is_empty()) {
        Some(name) => fill(
            &if leave {
                words::left(EN)
            } else {
                words::arrived(EN)
            },
            &[("place", name)],
        ),
        None if leave => words::left_there(EN),
        None => words::arrived_there(EN),
    }
}
