use super::Saved;
use centraid_vault::commands::widget::{Size, Source};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Open(Source, String),
    Choose,
    Add(Option<String>),
    Tick(String, i64),
    Taken(String, i64, String, String),
    Glass(String, i64),
    Directions(String, String),
    Call(String, String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    pub text: &'static str,
    pub icon: &'static str,
    pub spoken: String,
    pub target: Target,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drawing {
    Count,
    List,
    Level,
    Doses,
    Face,
    Ring,
    Paper,
    Photo,
    Page,
    Bars,
    Next,
    Touch,
    Day,
    Rows,
    Say,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Color,
    Quiet,
    Phone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sky {
    None,
    Sun,
    Moon,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picture {
    pub photo: String,
    pub hash: String,
    pub media_type: String,
    pub initials: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub text: String,
    pub detail: String,
    pub icon: &'static str,
    pub picture: Option<Picture>,
    pub main: bool,
    pub spoken: String,
    pub open: Option<Target>,
    pub button: Option<Action>,
}

impl Row {
    pub(super) fn new(text: &str, detail: &str, icon: &'static str) -> Self {
        Self {
            text: clipped(text, 80),
            detail: clipped(detail, 96),
            icon,
            picture: None,
            main: false,
            spoken: sentence([text, detail]),
            open: None,
            button: None,
        }
    }

    pub(super) fn open(mut self, source: Source, id: &str) -> Self {
        self.open = Some(Target::Open(source, id.to_owned()));
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DoseState {
    Taken,
    /// The one the button marks.
    Now,
    /// Past its time as well, and still to take.
    Due,
    Later,
    Skipped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dose {
    pub label: String,
    pub state: DoseState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bar {
    pub value: u32,
    pub label: String,
    pub now: bool,
}

/// The day from 06:00 to 22:00, in thousandths.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ribbon {
    pub events: Vec<(u32, u32)>,
    pub now: Option<u32>,
    pub hours: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Widget {
    pub size: Size,
    pub drawing: Drawing,
    pub ground: &'static str,
    pub tone: Tone,
    pub sky: Sky,
    pub label: String,
    /// The words after a name, which stay when the name is cut.
    pub label_tail: String,
    pub answer: String,
    pub note: String,
    pub label_until: i64,
    pub answer_until: i64,
    pub heading: Option<String>,
    pub picture: Option<Picture>,
    pub percent: u32,
    pub dots: Option<(u32, u32)>,
    pub bars: Vec<Bar>,
    pub doses: Vec<Dose>,
    pub ribbon: Option<Ribbon>,
    pub rows: Vec<Row>,
    pub more: String,
    pub button: Option<Action>,
    pub open: Target,
    pub spoken: String,
    pub refresh: Vec<i64>,
    pub version: i64,
    /// Nothing to show: the page of ready widgets leaves it out.
    pub empty: bool,
}

impl Widget {
    pub(super) fn blank(size: Size) -> Self {
        Self {
            size,
            drawing: Drawing::Say,
            ground: "terracotta",
            tone: Tone::Color,
            sky: Sky::None,
            label: String::new(),
            label_tail: String::new(),
            answer: String::new(),
            note: String::new(),
            label_until: 0,
            answer_until: 0,
            heading: None,
            picture: None,
            percent: 0,
            dots: None,
            bars: Vec::new(),
            doses: Vec::new(),
            ribbon: None,
            rows: Vec::new(),
            more: String::new(),
            button: None,
            open: Target::Choose,
            spoken: String::new(),
            refresh: Vec::new(),
            version: 0,
            empty: false,
        }
    }

    pub(super) fn gone(&mut self) {
        let refresh = std::mem::take(&mut self.refresh);
        *self = Self {
            tone: Tone::Quiet,
            label: "Your widget".into(),
            answer: "Deleted. Choose another".into(),
            spoken: "This widget was deleted. Choose another.".into(),
            version: self.version,
            refresh,
            empty: true,
            ..Self::blank(self.size)
        };
    }

    pub(super) fn missing(saved: &Saved) -> Self {
        let mut view = Self::blank(saved.recipe.size);
        view.gone();
        view
    }

    pub(super) fn same(&self, other: &Self) -> bool {
        let mut other = other.clone();
        other.refresh.clone_from(&self.refresh);
        *self == other
    }
}

pub(super) fn clipped(s: &str, max: usize) -> String {
    let mut text = s.chars().take(max).collect::<String>();
    if text.len() < s.len() {
        text.pop();
        text.push('…');
    }
    text
}

pub(super) fn sentence<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
    parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(". ")
}

pub(super) fn number(count: i64, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

pub(super) fn initials(name: &str) -> String {
    let letters = name
        .split_whitespace()
        .filter_map(|word| word.chars().find(|c| c.is_alphanumeric()))
        .take(2)
        .flat_map(char::to_uppercase)
        .collect::<String>();
    if letters.is_empty() {
        "?".into()
    } else {
        letters
    }
}

pub(super) fn face(name: &str, hash: Option<&String>) -> Picture {
    Picture {
        hash: hash.cloned().unwrap_or_default(),
        media_type: hash.map(|_| "image/".to_owned()).unwrap_or_default(),
        initials: initials(name),
        ..Picture::default()
    }
}
