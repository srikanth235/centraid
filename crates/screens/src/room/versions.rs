use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::entity::{self as entity_reads, EarlierVersionRow};
use centraid_domain::apps::money as money_reads;
use centraid_domain::read::Args;
use serde_json::{Value, json};

use super::blocks::{self, glyph};
use super::changes;
use super::frame::room;
use super::screen::{Build, Event, Input, Nav, Outcome, RoomScreen, Status};
use super::selector::{Act, Handler};
use crate::strings::{Locale, fill, shared};

const EN: Locale = Locale::En;

const CURRENT: &str = "current";

pub(super) const SHOWN: usize = 50;

pub fn page(key: &str, id: &str, parent_title: &str) -> Box<dyn RoomScreen> {
    Box::new(VersionPage {
        key: key.to_owned(),
        id: id.to_owned(),
        parent_title: parent_title.to_owned(),
    })
}

/// `<prefix>/<id>/versions` is the list, `<prefix>/<id>/versions/<seq>` one version's preview.
pub fn resolve(prefix: &str, rest: &str, parent_title: &str) -> Option<Box<dyn RoomScreen>> {
    if let Some(id) = rest.strip_suffix("/versions") {
        return Some(page(&format!("{prefix}/{id}/versions"), id, parent_title));
    }
    let (id, tail) = rest.split_once("/versions/")?;
    let seq = if tail == CURRENT {
        None
    } else {
        Some(tail.parse::<i64>().ok()?)
    };
    Some(Box::new(VersionPreview {
        list_key: format!("{prefix}/{id}/versions"),
        id: id.to_owned(),
        seq,
    }))
}

struct VersionPage {
    key: String,
    id: String,
    parent_title: String,
}

fn noun(key: &str) -> String {
    if key.starts_with("calendar/") {
        shared::history_noun_event(EN)
    } else if key.starts_with("reminders/") {
        shared::history_noun_reminder(EN)
    } else if key.starts_with("person/") {
        shared::history_noun_person(EN)
    } else if key.starts_with("money/") {
        shared::history_noun_transaction(EN)
    } else if key.starts_with("health/") {
        shared::history_noun_workout(EN)
    } else {
        shared::history_noun_photo(EN)
    }
}

/// When the state `at` places back from the live one (0) began.
pub(super) fn began_at(versions: &[EarlierVersionRow], at: usize, created: Option<&str>) -> String {
    versions.get(at).map_or_else(
        || created.unwrap_or_default().to_owned(),
        |older| older.touched_at.clone().unwrap_or_else(|| older.at.clone()),
    )
}

/// The state of each version, the live one first, and when each began.
struct Kept {
    states: Vec<Value>,
    seqs: Vec<Option<i64>>,
    since: Vec<String>,
    /// Whether the first state is among them: a long history is read only so far back.
    whole: bool,
}

fn kept(b: &mut Build<'_>, id: &str) -> Result<Kept, String> {
    let (versions, created) = read_versions(b, id)?;
    let live = b.door.live_state(id).map_err(|error| error.0)?;
    Ok(Kept {
        since: (0..=versions.len().min(SHOWN))
            .map(|at| began_at(&versions, at, created.as_deref()))
            .collect(),
        seqs: std::iter::once(None)
            .chain(versions.iter().take(SHOWN).map(|version| Some(version.seq)))
            .collect(),
        whole: versions.len() <= SHOWN,
        states: std::iter::once(live)
            .chain(
                versions
                    .iter()
                    .take(SHOWN)
                    .map(|version| serde_json::from_str(&version.state).unwrap_or_default()),
            )
            .collect(),
    })
}

fn currency_of(b: &mut Build<'_>, id: &str, state: &Value) -> String {
    if state.get("txn").is_none() {
        return String::new();
    }
    b.run(&money_reads::TXN_BY_ID, &Args::new().text("id", id))
        .ok()
        .and_then(|answer| answer.rows.into_iter().next())
        .map(|row| row.currency)
        .unwrap_or_default()
}

fn tail(seq: Option<i64>) -> String {
    seq.map_or_else(|| CURRENT.to_owned(), |seq| seq.to_string())
}

pub(super) fn read_versions(
    b: &mut Build<'_>,
    id: &str,
) -> Result<(Vec<EarlierVersionRow>, Option<String>), String> {
    let versions = b
        .reload(
            &entity_reads::EARLIER_VERSIONS,
            &Args::new().text("id", id),
            SHOWN + 1,
        )
        .map_err(|error| error.0)?
        .rows;
    let created = b
        .run(&entity_reads::META_BY_ID, &Args::new().text("id", id))
        .map_err(|error| error.0)?
        .rows
        .into_iter()
        .next()
        .map(|meta| meta.created_at);
    Ok((versions, created))
}

impl RoomScreen for VersionPage {
    fn key(&self) -> String {
        self.key.clone()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let kept = match kept(b, &self.id) {
            Ok(read) => read,
            Err(error) => {
                return room(wire::RoomKind::PushedPage, &self.key)
                    .title(&shared::history_title(EN))
                    .back(&mut b.sel, &self.parent_title)
                    .failed(&mut b.sel, &error, &shared::kit_retry(EN))
                    .build();
            }
        };
        let content = if kept.states.len() == 1 {
            vec![blocks::empty(
                glyph("History", ""),
                &shared::empty_versions_body(EN),
                None,
            )]
        } else {
            let mut days: Vec<(String, Vec<wire::RoomBlock>)> = Vec::new();
            let noun = noun(&self.key);
            for (at, before) in changes::sittings(&kept.since) {
                let line = match before {
                    Some(before) => changes::line(
                        &noun,
                        &changes::between(b.door, &kept.states[at], &kept.states[before]),
                    ),
                    None if kept.whole => fill(&shared::history_added(EN), &[("noun", &noun)]),
                    None => fill(&shared::history_edited(EN), &[("noun", &noun)]),
                };
                let heading = super::timeline::day_heading(b.door, &kept.since[at]);
                let tail = tail(kept.seqs[at]);
                let mut row = blocks::row(
                    &mut b.sel,
                    &format!("version/{tail}"),
                    &line,
                    Handler::Open(format!("{}/{tail}", self.key)),
                )
                .trailing(
                    &super::timeline::clock(b.door, &kept.since[at]),
                    wire::RoomTone::Neutral,
                )
                .strong_title()
                .chevron();
                if at == 0 {
                    row = row.meta(&shared::history_current(EN));
                }
                let row = row.into_block();
                match days.last_mut() {
                    Some((day, rows)) if *day == heading => rows.push(row),
                    _ => days.push((heading, vec![row])),
                }
            }
            days.into_iter()
                .enumerate()
                .map(|(at, (heading, rows))| {
                    blocks::section(&mut b.sel, &format!("section/day/{at}"), &heading)
                        .style(wire::RoomSectionStyle::Eyebrow)
                        .blocks(rows)
                        .into_block()
                })
                .collect()
        };
        // Opened from the item's own page, so the back key names the item.
        let parent = if self.key.starts_with("health/workout/") {
            super::health::name_of(b.door, &self.id)
        } else {
            b.run(&entity_reads::META_BY_ID, &Args::new().text("id", &self.id))
                .ok()
                .and_then(|read| read.rows.into_iter().next())
                .map(|meta| meta.title)
        }
        .filter(|title| !title.is_empty())
        .unwrap_or_else(|| self.parent_title.clone());
        room(wire::RoomKind::PushedPage, &self.key)
            .title(&shared::history_title(EN))
            .back(&mut b.sel, &parent)
            .ready(content)
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, _: &str, _: &Input) -> Outcome {
        Outcome::default()
    }
}

/// One version, read only, its differences from today marked.
struct VersionPreview {
    list_key: String,
    id: String,
    seq: Option<i64>,
}

impl RoomScreen for VersionPreview {
    fn key(&self) -> String {
        format!("{}/{}", self.list_key, tail(self.seq))
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let read = kept(b, &self.id).and_then(|kept| {
            let at = kept
                .seqs
                .iter()
                .position(|seq| *seq == self.seq)
                .ok_or_else(|| shared::read_failed(EN))?;
            Ok((kept, at))
        });
        let (kept, at) = match read {
            Ok(read) => read,
            Err(error) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&shared::history_title(EN))
                    .back(&mut b.sel, &shared::history_title(EN))
                    .failed(&mut b.sel, &error, &shared::kit_retry(EN))
                    .build();
            }
        };
        let state = &kept.states[at];
        let title = changes::title_of(state);
        let currency = currency_of(b, &self.id, state);
        let holds = changes::facts(b, state, &currency);
        let holds_now = if at == 0 {
            holds.clone()
        } else {
            changes::facts(b, &kept.states[0], &currency)
        };
        let mut content = Vec::new();
        if self.list_key.starts_with("photos/photo/") {
            content.push(blocks::media_block(blocks::media(
                &mut b.sel,
                "version/photo",
                wire::RoomMediaKind::Image,
                wire::RoomThumb {
                    r#ref: self.id.clone(),
                    alt: title.to_owned(),
                    ..Default::default()
                },
                Handler::Tag("photo".to_owned()),
            )));
        }
        let facts: Vec<wire::RoomFact> = holds
            .iter()
            .map(|(label, value)| {
                let mut fact = blocks::fact(label, value, wire::RoomFactKind::Text);
                let now = holds_now
                    .iter()
                    .find(|(known, _)| known == label)
                    .map(|(_, now)| now);
                if now != Some(value) {
                    fact.changed = true;
                    fact.note = now.map_or_else(
                        || shared::history_gone(EN),
                        |now| fill(&shared::history_now(EN), &[("value", now)]),
                    );
                }
                fact
            })
            .collect();
        let name = if title.is_empty() && self.list_key.starts_with("photos/") {
            shared::version_no_caption(EN)
        } else {
            title.to_owned()
        };
        let mut section = blocks::section(&mut b.sel, "section/version", &name);
        if !facts.is_empty() {
            section = section.block(blocks::facts(facts));
        }
        content.push(section.into_block());
        if self.seq.is_some() {
            let mut restore = blocks::action(
                &mut b.sel,
                "version/restore",
                &shared::restore_version(EN),
                "",
                Handler::Tag("restore".to_owned()),
            );
            restore.primary = true;
            content.push(
                blocks::section(&mut b.sel, "section/version-foot", "")
                    .pinned()
                    .ruled()
                    .block(blocks::footer(&shared::history_restore_line(EN)))
                    .block(blocks::action_pills(vec![restore]))
                    .into_block(),
            );
        }
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&super::said::titled(EN, b.door, &kept.since[at]))
            .subtitle(&shared::history_read_only(EN))
            .back(&mut b.sel, &shared::history_title(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        let Some(seq) = self.seq.filter(|_| tag == "restore") else {
            return Outcome::default();
        };
        let act = Act::new(
            "history.restore_version",
            json!({ "id": self.id, "seq": seq }),
        );
        match e.door.act(&act) {
            Ok(done) => Outcome {
                nav: Nav::Pop,
                status: Some(Status {
                    sentence: shared::version_restored(EN),
                    undo: done.undo,
                    refused: false,
                    seq: 0,
                }),
                ..Outcome::default()
            },
            Err(refused) => Outcome::refuse(&refused.0),
        }
    }
}

pub fn key(app: &str, kind: &str, id: &str) -> String {
    format!("{app}/{kind}/{id}/versions")
}

#[cfg(test)]
mod tests {
    #[test]
    fn promised_app_routes_resolve_to_the_shared_versions_page() {
        let routes = [
            (super::super::money::registry(), "money/txn/id/versions"),
            (super::super::people::registry(), "person/id/versions"),
            (
                super::super::calendar::registry(),
                "calendar/event/id/versions",
            ),
            (
                super::super::reminders::registry(),
                "reminders/task/id/versions",
            ),
            (
                super::super::health::registry(),
                "health/workout/id/versions",
            ),
            (super::super::photos::registry(), "photos/photo/id/versions"),
        ];
        for (registry, route) in routes {
            for route in [route.to_owned(), format!("{route}/3")] {
                let page = registry
                    .make(&route)
                    .unwrap_or_else(|| panic!("route {route}"));
                assert_eq!(page.key(), route);
            }
        }
    }
}
