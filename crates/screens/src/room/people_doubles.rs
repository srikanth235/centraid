//! What the phone's contacts brought, said above the roster until the member has seen it: how many
//! people came in, and who may be in People twice. Two people may share a name, so a pair can be
//! said to be two people and is then never offered again on this phone.

use std::collections::BTreeSet;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::people as reads;
use centraid_domain::read::Args;
use serde_json::{Value, json};

use super::blocks;
use super::door::Door;
use super::frame::room;
use super::person_picker::picks_of;
use super::screen::{Build, Event, Input, Outcome, RoomScreen};
use super::selector::Handler;
use crate::strings::{Locale, fill, people as words, shared};

const EN: Locale = Locale::En;
pub(super) const DOUBLES: &str = "people/doubles";
const KEY: &str = "view.people.arrived";

#[derive(Default)]
struct Seen {
    arrived: i64,
    apart: BTreeSet<String>,
}

fn pair(held: &str, twin: &str) -> String {
    format!("{held}/{twin}")
}

fn seen(door: &dyn Door) -> Seen {
    let Some(kept) = door
        .device_get(KEY)
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
    else {
        return Seen::default();
    };
    Seen {
        arrived: kept["arrived"].as_i64().unwrap_or_default(),
        apart: kept["apart"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
    }
}

fn keep(door: &dyn Door, seen: &Seen) -> Outcome {
    let kept = json!({ "v": 1, "arrived": seen.arrived, "apart": seen.apart });
    match door.device_put(KEY, &kept.to_string()) {
        Ok(()) => Outcome::default(),
        Err(refused) => Outcome::refuse(&refused.0),
    }
}

/// Each person who may be someone already here, once, with who that is.
fn doubles(b: &mut Build<'_>, seen: &Seen) -> Result<Vec<reads::Double>, String> {
    let mut twins = BTreeSet::new();
    let mut found = Vec::new();
    let mut args = Args::new();
    loop {
        let page = b.run(&reads::DOUBLES, &args).map_err(|refused| refused.0)?;
        for double in page.rows {
            if !seen.apart.contains(&pair(&double.held, &double.twin))
                && twins.insert(double.twin.clone())
            {
                found.push(double);
                if found.len() == reads::DOUBLES.decl.bound {
                    return Ok(found);
                }
            }
        }
        let Some(next) = page.next else {
            return Ok(found);
        };
        args = Args::new().after(next);
    }
}

fn merge(double: &reads::Double) -> Handler {
    Handler::Open(format!("person/{}/merge/{}", double.twin, double.held))
}

/// The card over the roster, while there is something to say.
pub(super) fn card(b: &mut Build<'_>, recent: &str) -> Option<wire::RoomBlock> {
    let seen = seen(b.door);
    let held = super::follow::held_count(b, "contacts", "person").unwrap_or_default();
    let arrived = held.saturating_sub(seen.arrived);
    let doubles = doubles(b, &seen).unwrap_or_default();
    let mut rows = Vec::new();
    if let Some(n) = u64::try_from(arrived).ok().filter(|n| *n > 0) {
        rows.push(
            blocks::row(
                &mut b.sel,
                "arrived",
                &words::came_in(EN, n),
                Handler::Lens(recent.to_owned()),
            )
            .mark(blocks::glyph_mark("User", "people"))
            .remove_key(
                &mut b.sel,
                "arrived/seen",
                &shared::kit_dismiss(EN),
                Handler::Tag(format!("arrived:{held}")),
            )
            .into_block(),
        );
    }
    if let [double] = doubles.as_slice() {
        rows.push(
            blocks::row(
                &mut b.sel,
                "double",
                &words::may_be_double(EN, 1),
                merge(double),
            )
            .meta(&double.title)
            .mark(blocks::glyph_mark("Users", "people"))
            .remove_key(
                &mut b.sel,
                "double/apart",
                &words::not_a_double(EN),
                Handler::Tag(format!("apart:{}", pair(&double.held, &double.twin))),
            )
            .into_block(),
        );
    } else if !doubles.is_empty() {
        rows.push(
            blocks::row(
                &mut b.sel,
                "double",
                &words::may_be_double(EN, doubles.len() as u64),
                Handler::Open(DOUBLES.to_owned()),
            )
            .mark(blocks::glyph_mark("Users", "people"))
            .into_block(),
        );
    }
    (!rows.is_empty()).then(|| {
        blocks::section(&mut b.sel, "section/arrived", "")
            .blocks(rows)
            .into_block()
    })
}

pub(super) fn handle(e: &Event<'_>, tag: &str) -> Option<Outcome> {
    let mut seen = seen(e.door);
    if let Some(pair) = tag.strip_prefix("apart:") {
        seen.apart.insert(pair.to_owned());
    } else {
        seen.arrived = tag.strip_prefix("arrived:")?.parse().ok()?;
    }
    Some(keep(e.door, &seen))
}

/// Who may be in People twice, a pair to a row: a tap merges them, and the X says they are two.
pub(super) struct DoublesPage;

impl RoomScreen for DoublesPage {
    fn key(&self) -> String {
        DOUBLES.to_owned()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let page = room(wire::RoomKind::PushedPage, DOUBLES)
            .title(&words::doubles_title(EN))
            .back(&mut b.sel, &words::title(EN));
        let seen = seen(b.door);
        let found = doubles(b, &seen).and_then(|doubles| {
            let ids: Vec<String> = doubles
                .iter()
                .flat_map(|double| [double.twin.clone(), double.held.clone()])
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            Ok((doubles, picks_of(b, &ids)?))
        });
        let (doubles, picks) = match found {
            Ok(found) => found,
            Err(sentence) => {
                return page
                    .failed(&mut b.sel, &sentence, &shared::kit_retry(EN))
                    .build();
            }
        };
        if doubles.is_empty() {
            return page
                .ready(vec![blocks::empty(
                    blocks::glyph("Users", ""),
                    &words::doubles_none(EN),
                    None,
                )])
                .build();
        }
        let rows = doubles
            .iter()
            .map(|double| {
                blocks::row(
                    &mut b.sel,
                    &format!("double/{}", double.twin),
                    &double.title,
                    merge(double),
                )
                .meta(
                    &both(&picks, &double.held, &double.twin)
                        .or_else(|| reach(&picks, &double.held).map(str::to_owned))
                        .or_else(|| reach(&picks, &double.twin).map(str::to_owned))
                        .unwrap_or_default(),
                )
                .mark(super::people::avatar(&double.title, &double.held))
                .remove_key(
                    &mut b.sel,
                    &format!("double/{}/apart", double.twin),
                    &words::not_a_double(EN),
                    Handler::Tag(format!("apart:{}", pair(&double.held, &double.twin))),
                )
                .into_block()
            })
            .collect::<Vec<_>>();
        page.ready(vec![
            blocks::section(&mut b.sel, "section/doubles", "")
                .blocks(rows)
                .into_block(),
            blocks::footnote(&words::doubles_note(EN)),
        ])
        .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        handle(e, tag).unwrap_or_default()
    }
}

/// "07700 900 123 and ada@example.com": what tells two of one name apart, when both have something.
pub(super) fn both(picks: &[reads::Pick], one: &str, other: &str) -> Option<String> {
    match (reach(picks, one), reach(picks, other)) {
        (Some(one), Some(other)) if one != other => Some(fill(
            &words::both_reached(EN),
            &[("one", one), ("other", other)],
        )),
        _ => None,
    }
}

fn reach<'a>(picks: &'a [reads::Pick], id: &str) -> Option<&'a str> {
    picks.iter().find(|pick| pick.id == id)?.reach.as_deref()
}
