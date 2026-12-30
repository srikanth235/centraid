use base64::{Engine as _, engine::general_purpose::STANDARD};
use centraid_api_proto::core_v1 as wire;
use centraid_domain::{
    apps::widgets::{
        self, Action, Clock, Dose, DoseState, Drawing, Picture, Ribbon, Row, Sky, Target, Tone,
        Widget,
    },
    handoff,
    read::{Args, door::run_on},
};
use centraid_vault::{
    commands::widget::{Size, Source},
    id,
    rusqlite::Connection,
    time::FireZone,
};
use prost::Message;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

use super::{Checked, DirStore};
use crate::{
    error::{CoreError, Result},
    handle::HandleState,
};

pub(crate) const KEY: &str = "widget.member";
type Store = Checked<DirStore>;
type Snapshot = wire::MemberWidgetSnapshot;

#[must_use]
pub fn size(value: Size) -> wire::MemberWidgetSize {
    match value {
        Size::Small => wire::MemberWidgetSize::Small,
        Size::Medium => wire::MemberWidgetSize::Medium,
        Size::Large => wire::MemberWidgetSize::Large,
    }
}

fn drawing(value: Drawing) -> wire::MemberWidgetDrawing {
    use wire::MemberWidgetDrawing as D;
    match value {
        Drawing::Say => D::Say,
        Drawing::Next => D::Next,
        Drawing::Count => D::Count,
        Drawing::Face => D::Face,
        Drawing::List => D::List,
        Drawing::Level => D::Level,
        Drawing::Doses => D::Doses,
        Drawing::Ring => D::Ring,
        Drawing::Bars => D::Bars,
        Drawing::Touch => D::Touch,
        Drawing::Photo => D::Photo,
        Drawing::Paper => D::Paper,
        Drawing::Page => D::Page,
        Drawing::Day => D::Day,
        Drawing::Rows => D::Rows,
    }
}

fn picture(value: &Picture) -> wire::MemberWidgetPicture {
    wire::MemberWidgetPicture {
        photo_id: value.photo.clone(),
        hash: value.hash.clone(),
        media_type: value.media_type.clone(),
        initials: value.initials.clone(),
    }
}

fn ribbon(value: &Ribbon) -> wire::MemberWidgetRibbon {
    wire::MemberWidgetRibbon {
        events: value
            .events
            .iter()
            .map(|&(start, end)| wire::MemberWidgetSpan { start, end })
            .collect(),
        now: value.now,
        hours: value.hours.clone(),
    }
}

fn dose(value: &Dose) -> wire::MemberWidgetDose {
    use wire::MemberWidgetDoseState as D;
    wire::MemberWidgetDose {
        label: value.label.clone(),
        state: match value.state {
            DoseState::Taken => D::Taken,
            DoseState::Now => D::Now,
            DoseState::Later => D::Later,
            DoseState::Skipped => D::Skipped,
        }
        .into(),
    }
}

fn stable_id(seed: &str) -> String {
    id::format_id_bytes(&id::derive_id_bytes(seed)).unwrap_or_default()
}

#[derive(Default)]
struct Targets {
    owner: String,
    by_token: BTreeMap<String, (String, Target)>,
}

impl Targets {
    fn token(&mut self, id: &str, rev: i64, version: i64, target: &Target) -> String {
        if self.owner.is_empty() {
            return String::new();
        }
        let version = if matches!(target, Target::Glass(..)) {
            version
        } else {
            0
        };
        let token = stable_id(&format!(
            "widget/{}/{id}/{rev}/{version}/{target:?}",
            self.owner
        ));
        self.by_token
            .insert(token.clone(), (id.to_owned(), target.clone()));
        token
    }
    fn button(
        &mut self,
        id: &str,
        rev: i64,
        version: i64,
        action: &Action,
    ) -> wire::MemberWidgetButton {
        wire::MemberWidgetButton {
            opens_app: matches!(
                action.target,
                Target::Add(_) | Target::Directions(..) | Target::Call(..)
            ),
            text: action.text.to_owned(),
            icon: action.icon.to_owned(),
            spoken: action.spoken.clone(),
            token: self.token(id, rev, version, &action.target),
        }
    }

    fn row(&mut self, id: &str, rev: i64, version: i64, row: &Row) -> wire::MemberWidgetRow {
        wire::MemberWidgetRow {
            text: row.text.clone(),
            detail: row.detail.clone(),
            icon: row.icon.to_owned(),
            picture: row.picture.as_ref().map(picture),
            main: row.main,
            spoken: row.spoken.clone(),
            open_token: row
                .open
                .as_ref()
                .map(|open| self.token(id, rev, version, open))
                .unwrap_or_default(),
            button: row
                .button
                .as_ref()
                .map(|a| self.button(id, rev, version, a)),
        }
    }

    fn card(&mut self, id: &str, rev: i64, from: i64, view: &Widget) -> wire::MemberWidgetCard {
        let version = view.version;
        wire::MemberWidgetCard {
            id: id.to_owned(),
            size: size(view.size).into(),
            drawing: drawing(view.drawing).into(),
            ground: view.ground.to_owned(),
            tone: match view.tone {
                Tone::Color => wire::MemberWidgetTone::Color,
                Tone::Quiet => wire::MemberWidgetTone::Quiet,
                Tone::Phone => wire::MemberWidgetTone::Phone,
            }
            .into(),
            sky: match view.sky {
                Sky::None => wire::MemberWidgetSky::None,
                Sky::Sun => wire::MemberWidgetSky::Sun,
                Sky::Moon => wire::MemberWidgetSky::Moon,
            }
            .into(),
            label: view.label.clone(),
            answer: view.answer.clone(),
            note: view.note.clone(),
            label_until_ms: view.label_until,
            answer_until_ms: view.answer_until,
            heading: view.heading.clone().unwrap_or_default(),
            picture: view.picture.as_ref().map(picture),
            percent: view.percent,
            dots: view
                .dots
                .map(|(lit, total)| wire::MemberWidgetDots { lit, total }),
            bars: view
                .bars
                .iter()
                .map(|bar| wire::MemberWidgetBar {
                    value: bar.value,
                    label: bar.label.clone(),
                    now: bar.now,
                })
                .collect(),
            doses: view.doses.iter().map(dose).collect(),
            ribbon: view.ribbon.as_ref().map(ribbon),
            rows: view
                .rows
                .iter()
                .map(|row| self.row(id, rev, version, row))
                .collect(),
            more: view.more.clone(),
            spoken: view.spoken.clone(),
            open_token: self.token(id, rev, version, &view.open),
            button: view
                .button
                .as_ref()
                .map(|a| self.button(id, rev, version, a)),
            refresh_at_ms: view.refresh.clone(),
            from_ms: from,
        }
    }
}

#[must_use]
pub fn preview(view: &Widget) -> wire::MemberWidgetCard {
    Targets::default().card("", 0, 0, view)
}

fn invalid(detail: &str) -> CoreError {
    CoreError::InvalidRequest {
        detail: detail.into(),
    }
}

fn load(store: &Store) -> Result<Option<Snapshot>> {
    let Some(raw) = store.get(KEY)? else {
        return Ok(None);
    };
    let parsed = serde_json::from_str::<serde_json::Value>(&raw)
        .ok()
        .and_then(|v| STANDARD.decode(v["snapshot"].as_str()?).ok())
        .and_then(|b| Snapshot::decode(b.as_slice()).ok());
    if parsed.is_none() {
        store.delete_core_owned(KEY)?;
    }
    Ok(parsed)
}

fn replace(store: &Store, snapshot: &Snapshot) -> Result<bool> {
    if snapshot.cards.is_empty() {
        let had = store.get(KEY)?.is_some();
        if had {
            store.delete_core_owned(KEY)?;
        }
        return Ok(had);
    }
    super::widget::refresh_value(
        store,
        KEY,
        Ok(
            json!({"v":1,"owner_vault_id":snapshot.owner_vault_id,"snapshot":STANDARD.encode(snapshot.encode_to_vec())}),
        ),
    )
}

struct Batch {
    snapshot: Snapshot,
    targets: Targets,
}

fn build(
    db: &Connection,
    owner: &str,
    clock: &Clock<'_>,
    ids: &[String],
    ahead: bool,
) -> Result<Batch> {
    let error = |_: centraid_domain::read::ReadError| invalid("Couldn’t refresh widgets.");
    let mut targets = Targets {
        owner: owner.to_owned(),
        ..Targets::default()
    };
    let mut placed = ids
        .iter()
        .filter_map(|id| widgets::shipped(id))
        .collect::<Vec<_>>();
    let saved = ids
        .iter()
        .filter(|id| widgets::shipped(id).is_none())
        .cloned()
        .collect::<Vec<_>>();
    if !saved.is_empty() {
        let rows = run_on(db, &widgets::PLACED, &Args::new().ids("ids", &saved))
            .map_err(error)?
            .rows;
        placed.extend(rows.into_iter().filter(|row| saved.contains(&row.id)));
    }
    let drawn = widgets::render_on(db, clock, &placed, ahead).map_err(error)?;
    let cards = placed
        .iter()
        .zip(&drawn)
        .flat_map(|(saved, cards)| cards.iter().map(move |(from, view)| (saved, from, view)))
        .map(|(saved, from, view)| targets.card(&saved.id, saved.rev, *from, view))
        .collect();
    Ok(Batch {
        snapshot: Snapshot {
            owner_vault_id: owner.to_owned(),
            cards,
            ahead,
        },
        targets,
    })
}

fn kept(snapshot: &Snapshot) -> Vec<String> {
    snapshot
        .cards
        .iter()
        .map(|card| card.id.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

pub(super) fn refresh(
    db: &Connection,
    store: &Store,
    now: i64,
    zone: &str,
    owner: &str,
    twelve: bool,
) -> Result<bool> {
    let Some(old) = load(store)? else {
        return Ok(false);
    };
    if old.owner_vault_id != owner || owner.is_empty() {
        store.delete_core_owned(KEY)?;
        return Ok(true);
    }
    let result = (|| {
        let zone = FireZone::named(zone).map_err(|_| invalid("Choose a time zone."))?;
        let hidden = super::CalendarVisibility::read(store)?
            .hidden
            .into_iter()
            .collect::<Vec<_>>();
        let next = build(
            db,
            owner,
            &Clock {
                now,
                zone: &zone,
                twelve,
                hidden: &hidden,
            },
            &kept(&old),
            old.ahead,
        )?;
        replace(store, &next.snapshot)
    })();
    if result.is_err() {
        store.delete_core_owned(KEY)?;
    }
    result
}

fn open(source: Source, id: &str) -> String {
    match source {
        Source::List => format!("reminders/list/{id}"),
        Source::Filter => format!("reminders/filter/{id}"),
        Source::Reminders if id.is_empty() => "reminders".into(),
        Source::Reminders => format!("reminders/task/{id}"),
        Source::Water => "health/water".into(),
        Source::Medicines => "health/medicines".into(),
        Source::Events if id.is_empty() => "calendar".into(),
        Source::Events | Source::Event => format!("calendar/event/{id}"),
        Source::Birthdays | Source::Touch if id.is_empty() => "people".into(),
        Source::Person | Source::Birthdays | Source::Touch => format!("person/{id}"),
        Source::Payments if id.is_empty() => "money".into(),
        Source::Payments => format!("money/repeat/{id}"),
        Source::Spending => "money".into(),
        Source::Goal => format!("money/goal/{id}"),
        Source::Note => format!("notes/note/{id}"),
        Source::Album if id.is_empty() => "photos".into(),
        Source::Album => format!("photos/album/{id}"),
        Source::Photo => format!("photos/photo/{id}"),
        Source::Memories => format!("photos/on-this-day/{id}"),
        Source::Document => format!("docs/doc/{id}"),
        Source::Sleep => "health/metric/sleep_min".into(),
    }
}

impl HandleState {
    fn write_widget(&self, target: &Target, key: &str, clock: &Clock<'_>) -> Result<bool> {
        let at = centraid_vault::clock::format_iso_ms(clock.now);
        let (name, input) = match target {
            Target::Tick(id, _) => ("task.complete", json!({"id":id})),
            Target::Taken(id, rev, day, slot) => (
                "medicine.record",
                json!({"id":id,"expected_rev":rev,"dose":{"day":day,"slot":slot,"status":"taken","at":at}}),
            ),
            Target::Glass(..) => (
                "reading.log",
                json!({"id":self.with_vault(|v|Ok(v.ids().next()))?,"at":at,"offset_min":clock.zone.offset_minutes(clock.now),"size":"glass"}),
            ),
            _ => return Err(invalid("Choose a widget button.")),
        };
        self.refuse_if_read_only()?;
        let call = crate::api::Invocation {
            name: name.into(),
            input: input.to_string().into_bytes(),
            invoke_key: key.to_owned(),
            quiet: false,
            actor: None,
        };
        let mark = centraid_vault::action_key::KeyMark { key, asked: key };
        let changes = crate::events::ChangeFeed::new(self.events());
        self.with_vault(|vault| {
            let result = crate::api::command(
                vault,
                self.registry(),
                &self.owner(),
                &call,
                &changes,
                Some(&mark),
            )?;
            Ok(result.status == centraid_vault::CommandStatus::Executed && !result.replayed)
        })
    }

    pub(crate) fn member_widget_request(
        &self,
        request: &wire::MemberWidgetRequest,
    ) -> Result<wire::MemberWidgetResult> {
        use wire::member_widget_request::Operation;
        if let Some(front) = self.foreground_if_shelved() {
            return front.member_widget_request(request);
        }
        let owner = self.device_vault_id();
        if owner.is_empty() || owner != request.owner_vault_id {
            return Err(invalid("This widget belongs to another vault."));
        }
        let store = self.device()?;
        let zone =
            FireZone::named(&request.time_zone).map_err(|_| invalid("Choose a time zone."))?;
        let hidden = super::CalendarVisibility::read(&store)?
            .hidden
            .into_iter()
            .collect::<Vec<_>>();
        let clock = Clock {
            now: self.room_now_ms(),
            zone: &zone,
            twelve: self.hour_cycle_12(),
            hidden: &hidden,
        };
        let operation = request
            .operation
            .as_ref()
            .ok_or_else(|| invalid("Choose a widget action."))?;
        let read = |placements: Option<&wire::MemberWidgetPlacements>| {
            self.with_vault(|vault| {
                if vault.self_id()?.is_none() {
                    store.delete_core_owned(KEY)?;
                    return Err(CoreError::Unpaired);
                }
                vault.read(|db| {
                    let result = (|| {
                        let (ids, ahead) = if let Some(places) = placements {
                            let ids = places.ids.iter().collect::<BTreeSet<_>>();
                            if ids.len() > 32
                                || ids.iter().any(|id| {
                                    id::try_parse_id_bytes(id).is_none()
                                        && widgets::shipped(id).is_none()
                                })
                            {
                                return Err(invalid("Choose up to 32 saved widgets."));
                            }
                            (ids.into_iter().cloned().collect(), places.ahead)
                        } else {
                            load(&store)?
                                .filter(|old| old.owner_vault_id == owner)
                                .map(|old| (kept(&old), old.ahead))
                                .unwrap_or_default()
                        };
                        let batch = build(db, &owner, &clock, &ids, ahead)?;
                        if replace(&store, &batch.snapshot)? {
                            self.events().invalidate("widget.snapshots");
                        }
                        Ok(batch)
                    })();
                    Ok(result)
                })?
            })
        };
        if let Operation::ChoicesAfter(after) = operation {
            let mut args = Args::new();
            if !after.is_empty() {
                args = args.after(after);
            }
            let page = self.with_vault(|vault| {
                if vault.self_id()?.is_none() {
                    store.delete_core_owned(KEY)?;
                    return Err(CoreError::Unpaired);
                }
                vault
                    .read(|db| Ok(run_on(db, &widgets::SAVED, &args)))?
                    .map_err(|_| invalid("Choose a fresh page of widgets."))
            })?;
            let items = page
                .rows
                .into_iter()
                .filter(|saved| !saved.deleted && saved.recipe.valid())
                .map(|saved| wire::MemberWidgetChoice {
                    title: widgets::display_title(&saved),
                    id: saved.id,
                    size: size(saved.recipe.size).into(),
                })
                .collect();
            return Ok(wire::MemberWidgetResult {
                choices: Some(wire::MemberWidgetChoices {
                    items,
                    next: page.next.unwrap_or_default(),
                }),
                ..Default::default()
            });
        }
        let mut batch = read(match operation {
            Operation::Replace(p) => Some(p),
            Operation::Refresh(true) | Operation::Tap(_) => None,
            Operation::ChoicesAfter(_) | Operation::Refresh(false) => {
                return Err(invalid("Choose a widget action."));
            }
        })?;
        let mut answer = wire::MemberWidgetResult::default();
        if let Operation::Tap(tap) = operation {
            let target = batch
                .targets
                .by_token
                .get(&tap.token)
                .filter(|(id, _)| id == &tap.id)
                .map(|(_, target)| target);
            match target {
                Some(Target::Choose) => {
                    answer.open_room = if widgets::shipped(&tap.id).is_some() {
                        "settings/widgets".into()
                    } else {
                        format!("settings/widgets/edit/{}", tap.id)
                    }
                }
                Some(Target::Directions(event, to)) => {
                    match handoff::directions_url(&request.platform, to) {
                        Some(url) => answer.open_url = url,
                        None => answer.open_room = open(Source::Event, event),
                    }
                }
                Some(Target::Call(_, phone)) => answer.open_url = format!("tel:{phone}"),
                Some(Target::Open(source, id)) => answer.open_room = open(*source, id),
                Some(Target::Add(list)) => {
                    answer.open_room = list.as_ref().map_or_else(
                        || "reminders/inbox/new".into(),
                        |id| format!("reminders/list/{id}/new"),
                    )
                }
                Some(target) => {
                    let key = format!("widget/{}", tap.token);
                    answer.committed = self.write_widget(target, &key, &clock).unwrap_or(false);
                    if !answer.committed {
                        answer.message =
                            "Couldn’t save that change. Check the widget and try again.".into();
                    }
                    batch = read(None)?;
                }
                None => answer.message = "This widget changed. Try again.".into(),
            }
        }
        answer.snapshot = Some(batch.snapshot);
        Ok(answer)
    }
}
