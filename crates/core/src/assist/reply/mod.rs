//! AN ANSWER, AND HOW IT IS SAID. The model picks a command; what came back picks the kind of
//! answer ([`plan`]), never the member's words. The kind and the days asked for are kept with the
//! message, the items as its cards, and the answer is said again from both each time it is shown,
//! so an item reads as it is now and a figure stays about the days it was asked for.

mod cannot;
pub(super) mod card;
pub mod change;
mod facts;
mod graph;
mod lists;
pub(super) mod plan;
mod repeats;
mod say;

use std::collections::BTreeMap;

use centraid_domain::read::{Args, Read, door::run_on};
use centraid_vault::rusqlite::Connection;
use serde::{Deserialize, Serialize};

pub use cannot::Cannot;
pub use graph::{Bar, Graph, Ground, Span};
pub(super) use say::opening;
pub use say::{Context, Days};

use crate::words;

pub const ITEMS: usize = 50;
pub const BUTTONS: usize = 3;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asked {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub days: Option<Days>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<State>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Open,
    Due,
    Overdue,
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Reply {
    Talk,
    Attached,
    Items {
        of: String,
        total: u64,
        #[serde(flatten)]
        asked: Asked,
    },
    Which {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        picked: Option<usize>,
    },
    Count {
        of: String,
        total: u64,
        #[serde(flatten)]
        asked: Asked,
    },
    Figure {
        metric: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        day: Option<String>,
    },
    Totals {
        days: Days,
    },
    Health {
        metric: String,
        days: Days,
    },
    Spending {
        days: Days,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
    },
    Nothing {
        of: String,
        #[serde(flatten)]
        asked: Asked,
        apps: Vec<String>,
    },
    Cannot {
        what: Cannot,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        metric: Option<String>,
    },
}

impl Reply {
    #[must_use]
    pub fn read(stored: &str) -> Option<Self> {
        serde_json::from_str(stored).ok()
    }

    #[must_use]
    pub fn write(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: String,
    pub id: String,
    pub qualifier: String,
}

pub const HOME: &str = "home";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub text: String,
    pub link: Option<(String, String)>,
}

impl Piece {
    pub(super) fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            link: None,
        }
    }

    pub(super) fn link(text: &str, kind: &str, id: &str) -> Self {
        Self {
            text: text.to_owned(),
            link: Some((kind.to_owned(), id.to_owned())),
        }
    }

    pub(super) fn next() -> Self {
        Self::text(" ")
    }
}

pub(super) fn phrase(template: &str, values: &[(&str, Piece)]) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut rest = template;
    while let Some((before, after)) = rest.split_once('{') {
        if !before.is_empty() {
            out.push(Piece::text(before));
        }
        let (name, tail) = after.split_once('}').unwrap_or((after, ""));
        if let Some((_, piece)) = values.iter().find(|(key, _)| *key == name) {
            out.push(piece.clone());
        }
        rest = tail;
    }
    if !rest.is_empty() {
        out.push(Piece::text(rest));
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Page {
    Item {
        kind: String,
        id: String,
    },
    Health {
        metric: String,
        days: Days,
    },
    Spending {
        category: Option<String>,
        title: Option<String>,
        currency: String,
        days: Days,
    },
    App(String),
    Budgets,
    Goals,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Tap {
    View(View),
    Keep(Reply),
    Open(Page),
    Call { person: String, number: String },
    Directions { event: String },
    BirthdayAlert { person: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Button {
    pub label: String,
    pub tap: Tap,
    pub on: bool,
}

impl Button {
    pub(super) fn new(label: impl Into<String>, tap: Tap) -> Self {
        Self {
            label: label.into(),
            tap,
            on: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct View {
    pub days: Option<Days>,
    /// The category or person the answer is narrowed to; an empty one takes back the one asked for.
    pub only: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    None,
    Graph(Box<Graph>),
    Rows {
        items: Vec<Item>,
        add_to: Option<String>,
        at: BTreeMap<String, String>,
    },
    Photos {
        photos: Vec<String>,
        total: u64,
        album: Option<String>,
    },
    Faces(Vec<Item>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Told {
    pub lead: Vec<Piece>,
    pub body: Body,
    pub source: Option<(String, String, Page)>,
    pub buttons: Vec<Button>,
}

impl Told {
    pub(super) fn says(lead: Vec<Piece>) -> Self {
        Self {
            lead,
            body: Body::None,
            source: None,
            buttons: Vec::new(),
        }
    }

    #[must_use]
    pub fn words(&self) -> String {
        self.lead.iter().map(|piece| piece.text.as_str()).collect()
    }
}

pub trait Reads {
    fn page<R: 'static>(&mut self, read: &Read<R>, args: &Args) -> (Vec<R>, Option<String>);

    fn rows<R: 'static>(&mut self, read: &Read<R>, args: &Args) -> Vec<R> {
        self.page(read, args).0
    }

    fn every<R: 'static>(&mut self, read: &Read<R>, args: &Args) -> Vec<R> {
        let (mut rows, mut next) = self.page(read, args);
        for _ in 0..4 {
            let Some(after) = next.take() else { break };
            let (more, then) = self.page(read, &args.clone().after(after));
            rows.extend(more);
            next = then;
        }
        rows
    }
}

pub struct On<'a>(pub &'a Connection);

impl Reads for On<'_> {
    fn page<R: 'static>(&mut self, read: &Read<R>, args: &Args) -> (Vec<R>, Option<String>) {
        match run_on(self.0, read, args) {
            Ok(answer) => (answer.rows, answer.next),
            Err(error) => {
                tracing::warn!("an answer could not read {}: {error}", read.decl.name);
                (Vec::new(), None)
            }
        }
    }
}

pub fn tell(
    reads: &mut impl Reads,
    cx: &Context,
    reply: &Reply,
    items: &[Item],
    view: &View,
) -> Option<Told> {
    Some(match reply {
        Reply::Talk | Reply::Attached => return None,
        Reply::Items { of, total, asked } => {
            lists::items(reads, cx, of, *total, asked, items, view)
        }
        Reply::Which { name, picked } => facts::which(reads, cx, name, *picked, items),
        Reply::Count { of, total, asked } => lists::count(cx, of, *total, asked),
        Reply::Figure { metric, day } => facts::figure(reads, cx, metric, day.as_deref())?,
        Reply::Totals { days } => facts::totals(reads, cx, days)?,
        Reply::Health { metric, days } => {
            let days = view.days.as_ref().unwrap_or(days);
            let told = graph::health(reads, cx, metric, days)?;
            let page = Page::Health {
                metric: metric.clone(),
                days: days.clone(),
            };
            Told {
                lead: told.sentence,
                source: Some(("health".to_owned(), told.source, page)),
                body: Body::Graph(Box::new(told.graph)),
                buttons: Vec::new(),
            }
        }
        Reply::Spending { days, title } => {
            spending(reads, cx, days, title.as_deref(), items, view)?
        }
        Reply::Nothing { of, asked, apps } => lists::nothing(cx, of, asked, apps),
        Reply::Cannot { what, metric } => cannot::told(cx, *what, metric.as_deref()),
    })
}

fn spending(
    reads: &mut impl Reads,
    cx: &Context,
    days: &Days,
    title: Option<&str>,
    items: &[Item],
    view: &View,
) -> Option<Told> {
    let days = view.days.as_ref().unwrap_or(days);
    let asked = items
        .iter()
        .find(|item| item.qualifier == HOME)
        .map(|item| item.id.as_str());
    let only = view.only.as_deref().or(asked).filter(|id| !id.is_empty());
    let named = only.and_then(|id| facts::name_of(reads, id));
    let about = graph::About {
        category: only.zip(named.as_deref()),
        title,
    };
    let told = graph::spending(reads, cx, days, &about)?;
    let looking = |only: Option<&str>| {
        Tap::View(View {
            days: view.days.clone(),
            only: only.map(str::to_owned),
        })
    };
    let buttons = match (&named, told.top) {
        (Some(name), _) => vec![Button {
            label: name.clone(),
            tap: looking(asked.map(|_| "")),
            on: true,
        }],
        (None, Some((id, name))) if title.is_none() => vec![Button::new(
            words::fill(words::reply_only(), &[("what", &say::inside(&name))]),
            looking(Some(&id)),
        )],
        _ => Vec::new(),
    };
    let body = if days.from == days.to {
        Body::None
    } else {
        Body::Graph(Box::new(told.measured.graph))
    };
    Some(Told {
        lead: told.measured.sentence,
        source: Some((
            "money".to_owned(),
            told.measured.source,
            Page::Spending {
                category: only.map(str::to_owned),
                title: title.map(str::to_owned),
                currency: told.currency,
                days: days.clone(),
            },
        )),
        body,
        buttons,
    })
}

pub(super) use cannot::shape;

pub(super) fn amount(minor: i64, currency: &str) -> String {
    say::money(minor, currency)
}

pub(super) fn cannot_words(cx: &Context, what: Cannot, metric: Option<&str>) -> String {
    cannot::told(cx, what, metric).words()
}

pub(super) fn sentence(conn: &Connection, cx: &Context, reply: &Reply, items: &[Item]) -> String {
    tell(&mut On(conn), cx, reply, items, &View::default())
        .map(|told| kept(reply, &told))
        .unwrap_or_default()
}

/// The sentence kept with a message, for the model to read back: what an item is called leaves with
/// the item, so a figure's own sentence names no payment.
pub fn kept(reply: &Reply, told: &Told) -> String {
    let words = told.words();
    match reply {
        Reply::Spending { .. } => told
            .lead
            .first()
            .map_or(words, |piece| piece.text.trim_end().to_owned()),
        _ => words,
    }
}
