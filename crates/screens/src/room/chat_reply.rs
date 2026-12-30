//! AN ANSWER AS THE CONVERSATION DRAWS IT: the sentence the core says from what it read, then at
//! most one thing under it and at most three buttons. The room is built again on every key press
//! and every streamed word, so what an answer read is kept until the vault changes.

use std::collections::{BTreeMap, BTreeSet};

use centraid_api_proto::core_v1 as wire;
use centraid_core::assist::reply::{
    self, Body, Context, Graph, Ground, Item, Page, Piece, Reads, Reply, Span, Tap, Told, View,
};
use centraid_domain::apps::{calendar, cards, entity, people, photos};
use centraid_domain::read::{Args, Read, ReadContext, Reader};

use super::blocks;
use super::chat::{app_of_kind, app_words};
use super::door::{Door, Refused};
use super::health::{Units, member_units};
use super::item_row::Cards;
use super::screen::{Build, Event, Outcome};
use super::selector::{Act, Handler, Sel};
use crate::kit::civil::HourCycle;
use crate::strings::{Locale, chat as words, fill};

const EN: Locale = Locale::En;
const ROWS: usize = 6;
const TILES: usize = 6;
const DAY_BEFORE_MIN: i64 = 1440;

impl Reads for Build<'_> {
    fn page<R: 'static>(&mut self, read: &Read<R>, args: &Args) -> (Vec<R>, Option<String>) {
        self.run(read, args)
            .map_or_else(|_| (Vec::new(), None), |found| (found.rows, found.next))
    }
}

struct Through(Reader);

impl Reads for Through {
    fn page<R: 'static>(&mut self, read: &Read<R>, args: &Args) -> (Vec<R>, Option<String>) {
        self.0
            .run(read, args)
            .map_or_else(|_| (Vec::new(), None), |found| (found.rows, found.next))
    }
}

pub(super) fn context(door: &dyn Door) -> Option<Context> {
    Context::new(
        &super::chat_live::tz(door),
        door.now_ms(),
        door.hour_cycle() == HourCycle::H12,
        member_units(door) == Units::Imperial,
    )
}

/// What a message says, before anything is read for it.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Said {
    /// Said again from what it is about. `kept` is the sentence saved with it, for when its figures
    /// can no longer be read.
    Answer {
        reply: Reply,
        items: Vec<Item>,
        kept: String,
    },
    /// How a change ended, over the items it touched.
    Did { line: String, items: Vec<Item> },
}

impl Said {
    pub(super) fn line(line: &str) -> Self {
        Self::Did {
            line: line.to_owned(),
            items: Vec::new(),
        }
    }

    fn items(&self) -> &[Item] {
        match self {
            Self::Answer { items, .. } | Self::Did { items, .. } => items,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Look {
    view: View,
    all: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Now {
    today: String,
    twelve: bool,
    imperial: bool,
    hidden: BTreeSet<String>,
}

struct Face {
    id: String,
    name: String,
    detail: String,
}

/// Everything one message shows, as it was read.
struct Held {
    said: Said,
    look: Look,
    now: Now,
    told: Told,
    cards: Cards,
    named: BTreeMap<String, (String, String)>,
    unavailable: usize,
    tiles: Vec<photos::PhotoTile>,
    faces: Vec<Face>,
    directions: Option<String>,
    birthday: Option<String>,
    reads: ReadContext,
}

#[derive(Clone, Debug)]
pub(super) enum Press {
    View(View),
    Keep(Reply),
    More,
}

#[derive(Default)]
pub(super) struct Replies {
    looks: BTreeMap<String, Look>,
    held: BTreeMap<String, Held>,
    presses: Vec<(String, Press)>,
}

fn rows_of(told: &Told, all: bool) -> &[Item] {
    match &told.body {
        Body::Rows { items, .. } => {
            &items[..if all {
                items.len()
            } else {
                items.len().min(ROWS)
            }]
        }
        _ => &[],
    }
}

fn names(b: &mut Build<'_>, ids: &[String]) -> BTreeMap<String, entity::EntityMeta> {
    let mut found = BTreeMap::new();
    for batch in ids.chunks(cards::BATCH) {
        let metas = b.rows(&entity::METAS, &cards::args(batch));
        found.extend(metas.into_iter().map(|meta| (meta.id.clone(), meta)));
    }
    found
}

/// The items without the events of calendars hidden on this phone, and how many those are.
fn on_view(b: &mut Build<'_>, now: &Now, items: &[Item]) -> (Vec<Item>, usize) {
    if now.hidden.is_empty() || items.iter().all(|item| item.kind != "event") {
        return (items.to_vec(), 0);
    }
    let events: Vec<String> = items
        .iter()
        .filter(|item| item.kind == "event")
        .map(|item| item.id.clone())
        .collect();
    let metas = names(b, &events);
    let shown: Vec<Item> = items
        .iter()
        .filter(|item| {
            metas
                .get(&item.id)
                .and_then(|meta| meta.parent_id.as_ref())
                .is_none_or(|calendar| !now.hidden.contains(calendar))
        })
        .cloned()
        .collect();
    let gone = items.len() - shown.len();
    (shown, gone)
}

/// `line` with the first mention of each name as its link.
fn linked(line: &str, names: &[(String, String, String)]) -> Vec<Piece> {
    let named = names
        .iter()
        .filter(|(name, ..)| !name.is_empty())
        .filter_map(|(name, kind, id)| Some((line.find(name.as_str())?, name, kind, id)))
        .min_by_key(|(at, name, ..)| (*at, std::cmp::Reverse(name.len())));
    let plain = |text: &str| Piece {
        text: text.to_owned(),
        link: None,
    };
    let Some((at, name, kind, id)) = named else {
        return vec![plain(line)];
    };
    [
        plain(&line[..at]),
        Piece {
            text: name.clone(),
            link: Some((kind.clone(), id.clone())),
        },
        plain(&line[at + name.len()..]),
    ]
    .into_iter()
    .filter(|piece| !piece.text.is_empty())
    .collect()
}

/// Whether the one item an answer is about has left the vault: only its marker stays.
fn left(b: &mut Build<'_>, reply: &Reply, items: &[Item]) -> bool {
    match (reply, items) {
        (Reply::Items { .. } | Reply::Spending { .. }, [only]) => {
            names(b, std::slice::from_ref(&only.id)).is_empty()
        }
        _ => false,
    }
}

fn read(b: &mut Build<'_>, said: &Said, look: Look, now: Now) -> Held {
    let (items, unavailable) = on_view(b, &now, said.items());
    let told = match said {
        Said::Answer { .. } if items.is_empty() && unavailable > 0 => {
            plain(&words::event_unavailable(EN), Vec::new())
        }
        Said::Answer { reply, .. } if left(b, reply, &items) => {
            plain(&words::deleted_card(EN), Vec::new())
        }
        Said::Answer { reply, kept, .. } => context(b.door)
            .and_then(|cx| reply::tell(b, &cx, reply, &items, &look.view))
            .unwrap_or_else(|| {
                let kept = if kept.is_empty() {
                    words::deleted_card(EN)
                } else {
                    kept.clone()
                };
                plain(&kept, Vec::new())
            }),
        Said::Did { line, .. } => plain(line, items.clone()),
    };
    let mut held = Held {
        said: said.clone(),
        look,
        now,
        told,
        cards: Cards::default(),
        named: BTreeMap::new(),
        unavailable,
        tiles: Vec::new(),
        faces: Vec::new(),
        directions: None,
        birthday: None,
        reads: ReadContext::new(),
    };
    held.rows(b);
    held.pictures(b);
    held.buttons(b);
    held
}

fn plain(line: &str, items: Vec<Item>) -> Told {
    Told {
        lead: vec![Piece {
            text: line.to_owned(),
            link: None,
        }],
        body: if items.is_empty() {
            Body::None
        } else {
            Body::Rows {
                items,
                add_to: None,
                at: BTreeMap::new(),
            }
        },
        source: None,
        buttons: Vec::new(),
    }
}

impl Held {
    fn rows(&mut self, b: &mut Build<'_>) {
        let shown = rows_of(&self.told, self.look.all).to_vec();
        if shown.is_empty() {
            return;
        }
        self.cards = Cards::of(
            b,
            shown
                .iter()
                .map(|item| (item.kind.as_str(), item.id.as_str())),
        );
        if let Body::Rows { add_to, at, .. } = &self.told.body {
            self.cards.held_on(at);
            if add_to.is_some() {
                self.cards.unfiled();
            }
        }
        let rest: Vec<String> = shown
            .iter()
            .filter(|item| !self.cards.holds(&item.id) && !item.id.is_empty())
            .map(|item| item.id.clone())
            .collect();
        self.named = names(b, &rest)
            .into_iter()
            .map(|(id, meta)| (id, (meta.kind, meta.title)))
            .collect();
        if let Said::Did { line, .. } = &self.said {
            let mut said: Vec<(String, String, String)> = shown
                .iter()
                .filter_map(|item| {
                    let title = match self.cards.title(&item.id) {
                        Some(title) => title.to_owned(),
                        None => self.named.get(&item.id)?.1.clone(),
                    };
                    Some((title, item.kind.clone(), item.id.clone()))
                })
                .collect();
            said.extend(
                self.cards
                    .lists()
                    .map(|(title, id)| (title, "task_list".to_owned(), id)),
            );
            self.told.lead = linked(line, &said);
        }
    }

    fn pictures(&mut self, b: &mut Build<'_>) {
        match &self.told.body {
            Body::Photos { photos, .. } => {
                let ids: Vec<String> = photos.iter().take(TILES).cloned().collect();
                let mut tiles: BTreeMap<String, photos::PhotoTile> = b
                    .rows(&photos::TILES, &photos::tiles_of(&ids))
                    .into_iter()
                    .map(|tile| (tile.id.clone(), tile))
                    .collect();
                self.tiles = ids.iter().filter_map(|id| tiles.remove(id)).collect();
            }
            Body::Faces(items) => {
                let ids: Vec<String> = items.iter().map(|item| item.id.clone()).collect();
                self.faces = faces(b, &ids);
            }
            Body::None => {
                let about = match &self.said {
                    Said::Answer {
                        reply: Reply::Which { picked, .. },
                        items,
                        ..
                    } => picked.and_then(|at| items.get(at)),
                    Said::Answer { items, .. } => match items.as_slice() {
                        [only] => Some(only),
                        _ => None,
                    },
                    Said::Did { .. } => None,
                };
                if let Some(person) = about.filter(|item| item.kind == "person") {
                    self.faces = faces(b, std::slice::from_ref(&person.id));
                }
            }
            Body::Graph(_) | Body::Rows { .. } => {}
        }
    }

    fn buttons(&mut self, b: &mut Build<'_>) {
        for button in &self.told.buttons {
            match &button.tap {
                Tap::Directions { event } => {
                    let platform = b.door.platform();
                    self.directions = b
                        .rows(&calendar::BY_ID, &Args::new().text("id", event))
                        .into_iter()
                        .next()
                        .and_then(|event| {
                            super::calendar::directions_url(
                                &platform,
                                event.location.as_deref(),
                                event.lat.zip(event.lon),
                            )
                        });
                }
                Tap::BirthdayAlert { person } => self.birthday = unreminded(b, person),
                _ => {}
            }
        }
    }
}

fn faces(b: &mut Build<'_>, ids: &[String]) -> Vec<Face> {
    let mut found = BTreeMap::new();
    for batch in ids.chunks(cards::BATCH) {
        let people = b.rows(&cards::PEOPLE, &cards::args(batch));
        found.extend(people.into_iter().map(|person| (person.id.clone(), person)));
    }
    ids.iter()
        .filter_map(|id| found.remove(id))
        .map(|person| Face {
            detail: [person.role, person.org]
                .into_iter()
                .flatten()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · "),
            id: person.id,
            name: person.title,
        })
        .collect()
}

/// The person's birthday, when nothing reminds the member of it yet.
fn unreminded(b: &mut Build<'_>, person: &str) -> Option<String> {
    if super::people_birthdays::covers(b, person).ok().flatten() == Some(true) {
        return None;
    }
    let args = Args::new().text("person", person);
    let birthday = b
        .rows(&people::DATES, &args)
        .into_iter()
        .find(|date| date.kind == "birthday")?
        .id;
    b.rows(&people::DATE_REMINDERS, &args)
        .iter()
        .all(|reminder| reminder.date_id != birthday)
        .then_some(birthday)
}

fn open(kind: &str, id: &str) -> Option<Handler> {
    if kind == "event" {
        return Some(Handler::Tag(format!("chat:event:{id}")));
    }
    super::chat::entity_route(kind, id).map(Handler::Open)
}

fn page_of(page: &Page) -> Option<Handler> {
    Some(Handler::Open(match page {
        Page::Item { kind, id } => return open(kind, id),
        Page::Health { metric, days } => {
            super::health::metric_between(metric, &days.from, &days.to)
        }
        Page::Spending {
            category,
            title,
            currency,
            days,
        } => super::money::report::payments(
            category.as_deref(),
            currency,
            &days.from,
            &days.to,
            title.as_deref(),
        ),
        Page::App(app) => app.clone(),
        Page::Budgets => super::money::BUDGETS.to_owned(),
        Page::Goals => super::money::GOALS_PAGE.to_owned(),
    }))
}

struct Pen<'a> {
    key: &'a str,
    sel: &'a mut Sel,
    presses: &'a mut Vec<(String, Press)>,
}

impl Pen<'_> {
    fn action(&mut self, id: &str, label: &str, handler: Handler) -> wire::RoomAction {
        wire::RoomAction {
            selector_id: self.sel.on(format!("{}/{id}", self.key), handler),
            label: label.to_owned(),
            enabled: true,
            ..Default::default()
        }
    }

    fn pressing(&mut self, press: Press) -> Handler {
        self.presses.push((self.key.to_owned(), press));
        Handler::Tag(format!("chat:press:{}", self.presses.len() - 1))
    }

    fn press(&mut self, id: &str, label: &str, press: Press) -> wire::RoomAction {
        let handler = self.pressing(press);
        self.action(id, label, handler)
    }

    fn step(&mut self, id: &str, label: &str, icon: &str, view: Option<View>) -> wire::RoomAction {
        let mut action = match view {
            Some(view) => self.press(id, label, Press::View(view)),
            None => wire::RoomAction {
                label: label.to_owned(),
                ..Default::default()
            },
        };
        action.icon = icon.to_owned();
        action
    }
}

fn graph(pen: &mut Pen<'_>, graph: &Graph, only: Option<&String>) -> wire::RoomChatGraph {
    let at = |days: &reply::Days| View {
        days: Some(days.clone()),
        only: only.cloned(),
    };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "a share of the tallest bar"
    )]
    let milli = |share: f32| (share.clamp(0.0, 1.0) * 1000.0).round() as u32;
    wire::RoomChatGraph {
        ground: match graph.ground {
            Ground::Night => "night",
            Ground::Rose => "rose",
            Ground::Navy => "navy",
        }
        .to_owned(),
        figure: graph.figure.clone(),
        caption: graph.caption.clone(),
        bars: graph
            .bars
            .iter()
            .map(|bar| wire::RoomChatBar {
                label: bar.label.clone(),
                height_milli: bar.height.map(milli).unwrap_or_default(),
                absent: bar.height.is_none(),
                bright: bar.bright,
            })
            .collect(),
        average_milli: graph.average.map(milli).unwrap_or_default(),
        earlier: Some(pen.step(
            "earlier",
            &words::graph_earlier(EN),
            "ChevronLeft",
            graph.earlier.as_ref().map(at),
        )),
        later: Some(pen.step(
            "later",
            &words::graph_later(EN),
            "ChevronRight",
            graph.later.as_ref().map(at),
        )),
        spans: graph
            .spans
            .iter()
            .map(|(span, days)| {
                let (id, label) = match span {
                    Span::Week => ("week", words::graph_week(EN)),
                    Span::Month => ("month", words::graph_month(EN)),
                    Span::Year => ("year", words::graph_year(EN)),
                };
                let mut action = pen.press(&format!("span/{id}"), &label, Press::View(at(days)));
                action.primary = graph.span == Some(*span);
                action
            })
            .collect(),
        a11y_label: graph.spoken.clone(),
    }
}

/// A sentence that names nothing, as an answer's first line.
pub(super) fn sentence(line: &str) -> wire::RoomRichLine {
    wire::RoomRichLine {
        kind: wire::RoomRichLineKind::Paragraph as i32,
        spans: vec![wire::RoomRichSpan {
            kind: wire::RoomRichSpanKind::Text as i32,
            text: line.to_owned(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

pub(super) fn saying(line: &str) -> wire::RoomChatReply {
    wire::RoomChatReply {
        lead: Some(sentence(line)),
        ..Default::default()
    }
}

fn gone(title: String) -> wire::RoomRow {
    wire::RoomRow {
        title,
        dimmed: true,
        ..Default::default()
    }
}

impl Replies {
    /// Before the messages of one build are drawn.
    pub(super) fn begin(&mut self) {
        self.presses.clear();
    }

    pub(super) fn forget_reads(&mut self) {
        self.held.clear();
    }

    /// The answer as it is drawn, and its sentence for Copy.
    pub(super) fn draw(
        &mut self,
        b: &mut Build<'_>,
        key: &str,
        said: &Said,
    ) -> (wire::RoomChatReply, String) {
        let look = self.looks.get(key).cloned().unwrap_or_default();
        let now = Now {
            today: b.door.today(),
            twelve: b.door.hour_cycle() == HourCycle::H12,
            imperial: member_units(b.door) == Units::Imperial,
            hidden: if said.items().iter().any(|item| item.kind == "event") {
                super::calendar::hidden_calendars(b.door)
                    .iter()
                    .cloned()
                    .collect()
            } else {
                BTreeSet::new()
            },
        };
        let known = self
            .held
            .get(key)
            .is_some_and(|held| held.said == *said && held.look == look && held.now == now);
        if !known {
            let (mut held, reads) = b.noting(|b| read(b, said, look, now));
            held.reads = reads;
            self.held.insert(key.to_owned(), held);
        }
        let held = &self.held[key];
        b.again(&held.reads);
        if held.birthday.is_some() || !held.faces.is_empty() {
            b.watch(&["birthday_alert", "birthday_alert_off"]);
        }
        (drawn(b, key, held, &mut self.presses), held.told.words())
    }

    pub(super) fn pressed(&self, index: usize) -> Option<(String, Press)> {
        self.presses.get(index).cloned()
    }

    pub(super) fn look_at(&mut self, key: &str, view: View) {
        self.looks.entry(key.to_owned()).or_default().view = view;
    }

    pub(super) fn show_all(&mut self, key: &str) {
        self.looks.entry(key.to_owned()).or_default().all = true;
    }

    /// What a message keeps once `reply` is chosen in it: its sentence, and the item it is about
    /// now, for the question that comes next.
    pub(super) fn kept(
        &mut self,
        door: &dyn Door,
        key: &str,
        reply: &Reply,
    ) -> Option<(String, Option<String>)> {
        let Said::Answer { items, .. } = &self.held.get(key)?.said else {
            return None;
        };
        let about = match reply {
            Reply::Which { picked, .. } => picked.and_then(|at| items.get(at)),
            _ => None,
        };
        let cx = context(door)?;
        let mut reads = Through(door.reader().ok()?);
        let told = reply::tell(&mut reads, &cx, reply, items, &View::default())?;
        self.looks.remove(key);
        Some((reply::kept(reply, &told), about.map(|item| item.id.clone())))
    }
}

fn drawn(
    b: &mut Build<'_>,
    key: &str,
    held: &Held,
    presses: &mut Vec<(String, Press)>,
) -> wire::RoomChatReply {
    let told = &held.told;
    let mut out = wire::RoomChatReply {
        lead: Some(lead(&mut b.sel, key, &told.lead)),
        ..Default::default()
    };
    match &told.body {
        Body::None => {
            out.face = held.faces.first().and_then(initials);
        }
        Body::Graph(figures) => {
            let mut pen = Pen {
                key,
                sel: &mut b.sel,
                presses,
            };
            out.graph = Some(graph(&mut pen, figures, held.look.view.only.as_ref()));
        }
        Body::Rows { items, add_to, .. } => {
            let shown = rows_of(told, held.look.all);
            for (at, item) in shown.iter().enumerate() {
                let tap = match &held.said {
                    Said::Answer {
                        reply: Reply::Which { name, .. },
                        ..
                    } => Some(
                        Pen {
                            key,
                            sel: &mut b.sel,
                            presses,
                        }
                        .pressing(pick(name, at)),
                    ),
                    _ => open(&item.kind, &item.id),
                };
                out.rows.push(row(b, key, held, item, tap));
            }
            out.rows.extend(
                std::iter::repeat_with(|| gone(words::event_unavailable(EN)))
                    .take(held.unavailable),
            );
            let mut pen = Pen {
                key,
                sel: &mut b.sel,
                presses,
            };
            if items.len() > shown.len() {
                out.more = Some(pen.press("more", &words::show_more(EN), Press::More));
            }
            if let Some(list) = add_to {
                let mut add = pen.action(
                    "add",
                    &words::add_something(EN),
                    Handler::Open(format!("reminders/list/{list}/new")),
                );
                add.icon = "Plus".to_owned();
                out.add = Some(add);
            }
        }
        Body::Photos {
            photos,
            total,
            album,
        } => {
            let tiles = super::photos::answer_tiles(
                b,
                &format!("{key}/photo"),
                &held.tiles,
                album.as_deref(),
            );
            let shown = photos.len().min(TILES) as u64;
            out.photos = Some(wire::RoomChatPhotos {
                more: (*total > shown && !tiles.is_empty()).then(|| {
                    let page = match album {
                        Some(album) => super::home::route_for_entity("album", album),
                        None => "photos".to_owned(),
                    };
                    Pen {
                        key,
                        sel: &mut b.sel,
                        presses,
                    }
                    .action(
                        "photos",
                        &fill(
                            &words::more_photos(EN),
                            &[("n", &(total - shown).to_string())],
                        ),
                        Handler::Open(page),
                    )
                }),
                tiles,
            });
        }
        Body::Faces(_) => {
            let name = match &held.said {
                Said::Answer {
                    reply: Reply::Which { name, .. },
                    ..
                } => name.as_str(),
                _ => "",
            };
            let mut pen = Pen {
                key,
                sel: &mut b.sel,
                presses,
            };
            for (at, item) in held.said.items().iter().enumerate() {
                let Some(face) = held.faces.iter().find(|face| face.id == item.id) else {
                    continue;
                };
                let handler = pen.pressing(pick(name, at));
                out.faces.push(wire::RoomChatFace {
                    selector_id: pen.sel.on(format!("{key}/face/{}", face.id), handler),
                    initials: initials(face),
                    name: face.name.clone(),
                    detail: face.detail.clone(),
                });
            }
        }
    }
    let mut pen = Pen {
        key,
        sel: &mut b.sel,
        presses,
    };
    if let Some((app, said, page)) = &told.source {
        let looked = matches!(
            &held.said,
            Said::Answer {
                reply: Reply::Nothing { .. },
                ..
            }
        );
        out.source = Some(wire::RoomChatSource {
            app_key: app.clone(),
            text: if said.is_empty() {
                fill(&words::open_app(EN), &[("app", &app_words(app))])
            } else {
                said.clone()
            },
            selector_id: page_of(page)
                .filter(|_| !looked)
                .map(|handler| pen.sel.on(format!("{key}/source"), handler))
                .unwrap_or_default(),
        });
    }
    out.buttons = told
        .buttons
        .iter()
        .enumerate()
        .filter_map(|(at, button)| key_of(&mut pen, b.door, held, at, button))
        .collect();
    if let Some(page) = widget(&told.body) {
        let mut add = pen.action(
            "widget",
            &crate::strings::widgets::place(EN),
            Handler::Open(page),
        );
        add.icon = "Grid".to_owned();
        out.buttons.push(add);
    }
    out.buttons.truncate(reply::BUTTONS);
    out
}

/// The page that puts what the answer shows on the Home Screen, where a widget draws it.
fn widget(body: &Body) -> Option<String> {
    let widgets = super::member_widgets::ROOT;
    Some(match body {
        Body::Graph(graph) => match graph.ground {
            Ground::Night => format!("{widgets}/start/sleep"),
            Ground::Navy => format!("{widgets}/start/spending"),
            Ground::Rose => return None,
        },
        Body::Photos { photos, album, .. } => {
            format!("{widgets}/new/{}", album.as_ref().or(photos.first())?)
        }
        _ => return None,
    })
}

fn pick(name: &str, at: usize) -> Press {
    Press::Keep(Reply::Which {
        name: name.to_owned(),
        picked: Some(at),
    })
}

fn initials(face: &Face) -> Option<wire::RoomInitials> {
    match super::people::avatar(&face.name, &face.id).kind {
        Some(wire::room_mark::Kind::Initials(initials)) => Some(wire::RoomInitials {
            hue_key: "people".to_owned(),
            ..initials
        }),
        _ => None,
    }
}

fn row(
    b: &mut Build<'_>,
    key: &str,
    held: &Held,
    item: &Item,
    tap: Option<Handler>,
) -> wire::RoomRow {
    let at = format!("{key}/row/{}", item.id);
    if let Some(tap) = &tap
        && let Some(row) = held.cards.row(b, &item.id, &at, tap.clone())
    {
        return row.build();
    }
    let Some((kind, title)) = held.named.get(&item.id) else {
        return gone(words::deleted_card(EN));
    };
    let mark = blocks::glyph_mark(super::search_view::kind_icon(kind), app_of_kind(kind).0);
    match tap {
        Some(tap) => blocks::row(&mut b.sel, &at, title, tap),
        None => blocks::still_row(&mut b.sel, &at, title),
    }
    .mark(mark)
    .build()
}

fn lead(sel: &mut Sel, key: &str, pieces: &[Piece]) -> wire::RoomRichLine {
    wire::RoomRichLine {
        kind: wire::RoomRichLineKind::Paragraph as i32,
        spans: pieces
            .iter()
            .enumerate()
            .map(|(at, piece)| {
                let link = piece
                    .link
                    .as_ref()
                    .and_then(|(kind, id)| Some((app_of_kind(kind).0, open(kind, id)?)));
                match link {
                    Some((app, handler)) => wire::RoomRichSpan {
                        kind: wire::RoomRichSpanKind::Link as i32,
                        text: piece.text.clone(),
                        hue_key: app.to_owned(),
                        selector_id: sel.on(format!("{key}/lead/{at}"), handler),
                        ..Default::default()
                    },
                    None => wire::RoomRichSpan {
                        kind: wire::RoomRichSpanKind::Text as i32,
                        text: piece.text.clone(),
                        ..Default::default()
                    },
                }
            })
            .collect(),
        ..Default::default()
    }
}

fn key_of(
    pen: &mut Pen<'_>,
    door: &dyn Door,
    held: &Held,
    at: usize,
    button: &reply::Button,
) -> Option<wire::RoomAction> {
    let id = format!("button/{at}");
    let said = button.label.as_str();
    Some(match &button.tap {
        Tap::View(view) => {
            let view = View {
                days: view.days.clone().or_else(|| held.look.view.days.clone()),
                only: view.only.clone(),
            };
            let mut action = pen.press(&id, said, Press::View(view));
            if button.on {
                action.primary = true;
                action.icon = "X".to_owned();
            }
            action
        }
        Tap::Keep(reply) => pen.press(&id, said, Press::Keep(reply.clone())),
        Tap::Open(page) => pen.action(&id, said, page_of(page)?),
        Tap::Call { number, .. } => {
            let dialled: String = number
                .chars()
                .filter(|c| c.is_ascii_digit() || *c == '+')
                .collect();
            if dialled.is_empty() || !door.can_open("tel") {
                return None;
            }
            let label = fill(&words::call_number(EN), &[("number", said)]);
            let mut action =
                pen.action(&id, &label, Handler::Tag(format!("chat:go:tel:{dialled}")));
            action.icon = "Phone".to_owned();
            action
        }
        Tap::Directions { .. } => {
            let url = held.directions.as_ref()?;
            let mut action = pen.action(
                &id,
                &words::directions(EN),
                Handler::Tag(format!("chat:go:{url}")),
            );
            action.icon = "MapPin".to_owned();
            action
        }
        Tap::BirthdayAlert { person } => {
            let date = held.birthday.as_ref()?;
            let mut action = pen.action(
                &id,
                &words::remind_day_before(EN),
                Handler::Tag(format!("chat:remind:{person}:{date}")),
            );
            action.icon = "Bell".to_owned();
            action
        }
    })
}

/// "Remind me the day before", as People's own reminder on the date.
pub(super) fn remind(e: &Event<'_>, person: &str, date: &str) -> Outcome {
    let act = Act::new(
        "reminder.add",
        serde_json::json!({
            "entity_id": person, "date_id": date, "offset_min": DAY_BEFORE_MIN
        }),
    );
    match e.door.act(&act) {
        Ok(done) => {
            e.door.want_alerts();
            Outcome::done(&crate::strings::people::reminder_added(EN), done.undo)
        }
        Err(Refused(sentence)) => Outcome::refuse(&sentence),
    }
}
