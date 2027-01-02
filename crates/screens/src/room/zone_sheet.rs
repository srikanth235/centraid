use std::collections::HashMap;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::calendar as reads;
use centraid_domain::read::Args;
use centraid_vault::time::FireZone;
use centraid_vault::time::recurrence::parse_instant_ms;

use super::blocks;
use super::door::Refused;
use super::form::{self, Explicit, Save};
use super::frame::room;
use super::screen::{Build, Event, Input, Outcome};
use super::selector::Handler;
use crate::kit::{civil, zones};
use crate::strings::{Locale, fill, room as words, shared};

const EN: Locale = Locale::En;
const SEARCH: &str = "zone_search";
const MAX_TERM: usize = 80;
const PAGE: usize = 30;
const MAX_USED: usize = 12;
const MAX_WALK: usize = 60;
const CITIES: &str = "section/zone-cities";

/// Every time zone by city, kept apart from the form it was opened from until one is chosen.
pub(super) struct ZoneSheet {
    zone: String,
    /// The city the item says its zone by, which is the only one marked as chosen.
    city: String,
    /// The item's own moment, which each place's time and difference are worked out for.
    at_ms: Option<i64>,
    used: Vec<String>,
    found: Vec<usize>,
    shown: usize,
    offsets: HashMap<String, i64>,
}

pub(super) enum Heard {
    Open,
    Closed,
    /// The zone, and the city it was chosen by, which need not be the zone's own.
    Chosen(String, &'static str),
}

fn offset(offsets: &mut HashMap<String, i64>, zone: &str, at_ms: i64) -> Option<i64> {
    if let Some(minutes) = offsets.get(zone) {
        return Some(*minutes);
    }
    let minutes = i64::from(FireZone::named(zone).ok()?.offset_minutes(at_ms));
    offsets.insert(zone.to_owned(), minutes);
    Some(minutes)
}

fn wall(at_ms: i64, offset_min: i64) -> String {
    centraid_vault::clock::format_iso_ms(at_ms + offset_min * 60_000)[..16].to_owned()
}

/// "9 hours 30 minutes behind you", from the phone's own clock.
fn difference(minutes: i64) -> String {
    if minutes == 0 {
        return words::zone_same_time(EN);
    }
    let size = minutes.unsigned_abs();
    let span = [
        (size / 60 > 0).then(|| words::span_hours(EN, size / 60)),
        (!size.is_multiple_of(60)).then(|| words::span_minutes(EN, size % 60)),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" ");
    let say = if minutes > 0 {
        words::zone_ahead(EN)
    } else {
        words::zone_behind(EN)
    };
    fill(&say, &[("span", &span)])
}

/// The zones of the member's events, the one of the latest event first.
fn used_by_events(e: &Event<'_>) -> Result<Vec<String>, Refused> {
    let reader = e.door.reader()?;
    let mut held: Vec<(String, String)> = Vec::new();
    while held.len() < MAX_WALK {
        let after = held.last().map_or("", |(zone, _)| zone.as_str());
        let next = reader
            .run(&reads::ZONE_AFTER, &Args::new().text("after", after))
            .map_err(Refused::unread)?;
        let Some(zone) = next.rows.into_iter().next().flatten() else {
            break;
        };
        held.push(zone);
    }
    held.sort_by(|one, other| other.1.cmp(&one.1));
    held.truncate(MAX_USED);
    Ok(held.into_iter().map(|(zone, _)| zone).collect())
}

impl ZoneSheet {
    /// `at` is the item's instant; without one the times are for now.
    fn open(
        e: &mut Event<'_>,
        zone: &str,
        city: Option<&str>,
        at: Option<&str>,
    ) -> Result<Self, Refused> {
        let mut used = vec![zone.to_owned()];
        used.extend(e.door.time_zone().map(|phone| phone.name().to_owned()));
        used.extend(used_by_events(e)?);
        let mut seen = std::collections::HashSet::new();
        used.retain(|name| seen.insert(name.clone()));
        e.ui.fields.reset(SEARCH, "");
        Ok(Self {
            zone: zone.to_owned(),
            city: city.map_or_else(|| zones::city(zone), str::to_owned),
            at_ms: at.and_then(parse_instant_ms),
            used,
            found: zones::matching(""),
            shown: PAGE,
            offsets: HashMap::new(),
        })
    }

    fn row(
        &mut self,
        b: &mut Build<'_>,
        id: &str,
        tag: String,
        (city, country, zone): (&str, &str, &str),
        at_ms: i64,
    ) -> Option<wire::RoomBlock> {
        let phone = b.door.time_zone();
        let phone = phone.as_ref().map(FireZone::name);
        let here = offset(&mut self.offsets, phone?, at_ms)?;
        let there = offset(&mut self.offsets, zone, at_ms)?;
        let away = if Some(zone) == phone && city == zones::city(zone) {
            words::zone_this_phone(EN)
        } else {
            difference(there - here)
        };
        let meta = [country, &away]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let (local, home) = (wall(at_ms, there), wall(at_ms, here));
        let mut time = b.door.time_at(&local[11..16]);
        if local[..10] != home[..10] {
            time = format!(
                "{time} · {}",
                civil::calendar_date(EN, &local[..10], &home[..10])
            );
        }
        Some(
            blocks::row(&mut b.sel, id, city, Handler::Tag(tag))
                .meta(&meta)
                .trailing(&time, wire::RoomTone::Unspecified)
                .selected(zone == self.zone && city == self.city)
                .into_block(),
        )
    }

    fn cities(&mut self, b: &mut Build<'_>, term: &str, at_ms: i64) -> wire::RoomBlock {
        let found: Vec<usize> = self.found.iter().take(self.shown).copied().collect();
        let rows: Vec<_> = found
            .into_iter()
            .filter_map(|at| {
                let place = &zones::places()[at];
                let named = (place.city.as_str(), place.country, place.zone.as_str());
                let tag = format!("zones:place:{at}");
                self.row(b, &format!("zone/{at}"), tag, named, at_ms)
            })
            .collect();
        if rows.is_empty() {
            return blocks::prose(&fill(&shared::no_match_body(EN), &[("term", term)]));
        }
        let mut section = blocks::section(&mut b.sel, CITIES, &words::zone_cities(EN))
            .count_label(&self.moment(b, at_ms))
            .blocks(rows);
        if self.shown < self.found.len() {
            section = section.next_page(&mut b.sel, "zone-cities/next");
        }
        section.into_block()
    }

    /// "at 10:00 on 4 November": the item's own time as this phone says it.
    fn moment(&mut self, b: &Build<'_>, at_ms: i64) -> String {
        let Some(phone) = b.door.time_zone() else {
            return String::new();
        };
        let Some(minutes) = offset(&mut self.offsets, phone.name(), at_ms) else {
            return String::new();
        };
        let local = wall(at_ms, minutes);
        fill(
            &words::zone_moment(EN),
            &[
                ("time", &b.door.time_at(&local[11..16])),
                ("day", &civil::yearly(EN, &format!("-{}", &local[4..10]))),
            ],
        )
    }

    /// The item's own zone keeps the city it was chosen by.
    fn said_by(&self, zone: &str) -> (&'static str, &'static str) {
        zones::places()
            .iter()
            .find(|place| zone == self.zone && place.zone == zone && place.city == self.city)
            .map_or_else(|| zones::own(zone), |place| (&place.city, place.country))
    }

    fn used_before(&mut self, b: &mut Build<'_>, at_ms: i64) -> Option<wire::RoomBlock> {
        let rows: Vec<_> = self
            .used
            .clone()
            .iter()
            .filter_map(|zone| {
                let (city, country) = self.said_by(zone);
                let (id, tag) = (format!("zone-used/{zone}"), format!("zones:used:{zone}"));
                self.row(b, &id, tag, (city, country, zone), at_ms)
            })
            .collect();
        (!rows.is_empty()).then(|| {
            blocks::section(&mut b.sel, "section/zone-used", &words::zone_used(EN))
                .blocks(rows)
                .into_block()
        })
    }

    pub(super) fn room(&mut self, b: &mut Build<'_>, key: &str) -> wire::Room {
        let term = b.ui.fields.value(SEARCH).unwrap_or("").trim().to_owned();
        let at_ms = self.at_ms.unwrap_or_else(|| b.door.now_ms());
        let search = form::text(
            &mut b.sel,
            &mut b.ui.fields,
            SEARCH,
            "",
            wire::RoomTextKind::Search,
            "",
            MAX_TERM,
        )
        .hint(&words::zone_search(EN))
        .build();
        let done = form::done(
            &mut b.sel,
            Explicit {
                save_label: &shared::kit_done(EN),
                save: Handler::Tag("zones:done".to_owned()),
                cancel_label: "",
                cancel: Handler::Tag("zones:done".to_owned()),
                save_enabled: true,
                dirty: false,
                drafted: false,
            },
        );
        let mut content = vec![form::form(vec![search], Vec::new(), Save::Explicit(done))];
        let used = self.used_before(b, at_ms);
        let cities = self.cities(b, &term, at_ms);
        if term.is_empty() {
            content.extend(used);
            content.push(cities);
        } else {
            content.push(cities);
            content.extend(used);
        }
        room(wire::RoomKind::Sheet, key)
            .title(&words::zone_title(EN))
            .ready(content)
            .build()
    }

    /// Answers the sheet's own tags; `None` for any other tag, which leaves the sheet as it was.
    pub(super) fn on(
        slot: &mut Option<Self>,
        e: &Event<'_>,
        tag: &str,
        input: &Input,
    ) -> Option<Heard> {
        let own = tag.strip_prefix("zones:");
        if own.is_none() && tag != SEARCH && tag != format!("next:{CITIES}") {
            return None;
        }
        let Some(sheet) = slot else {
            return Some(Heard::Closed);
        };
        match own {
            Some("done") => {
                *slot = None;
                return Some(Heard::Closed);
            }
            Some(named) => {
                let heard = match named.split_once(':') {
                    Some(("used", zone)) => Heard::Chosen(zone.to_owned(), sheet.said_by(zone).0),
                    Some(("place", at)) => at
                        .parse::<usize>()
                        .ok()
                        .and_then(|at| zones::places().get(at))
                        .map_or(Heard::Closed, |place| {
                            Heard::Chosen(place.zone.clone(), &place.city)
                        }),
                    _ => Heard::Closed,
                };
                *slot = None;
                return Some(heard);
            }
            None if tag == SEARCH => {
                if matches!(input, Input::Text(_)) {
                    sheet.found = zones::matching(e.ui.fields.value(SEARCH).unwrap_or(""));
                    sheet.shown = PAGE;
                }
            }
            None => sheet.shown += PAGE,
        }
        Some(Heard::Open)
    }
}

/// Opens the sheet, or says why it cannot.
pub(super) fn show(
    slot: &mut Option<ZoneSheet>,
    e: &mut Event<'_>,
    zone: &str,
    city: Option<&str>,
    at: Option<&str>,
) -> Outcome {
    match ZoneSheet::open(e, zone, city, at) {
        Ok(sheet) => {
            *slot = Some(sheet);
            Outcome::default()
        }
        Err(refused) => Outcome::refuse(&refused.0),
    }
}
