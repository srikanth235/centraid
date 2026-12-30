use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{CommandCondition, CommandCtx, CommandDefinition, Idempotency, entity};
use crate::{Result, VaultError, id, model::Kind};

macro_rules! choices {
    ($ty:ident, $($name:ident),+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all="snake_case")]
        pub enum $ty { $($name),+ }
    };
}

choices!(Size, Small, Medium, Large);
choices!(Layout, Single, MyDay, Week, Mix);
choices!(
    Source, List, Filter, Note, Person, Goal, Album, Photo, Event, Document, Water, Medicines, Events,
    Birthdays, Payments, Reminders, Spending, Sleep, Touch, Memories
);
choices!(
    Look, Own, Terracotta, Blue, Green, Purple, Yellow, Quiet, Photo, Phone
);
choices!(Order, Date, Priority, Name);

impl Source {
    #[must_use]
    pub const fn kind(self) -> Option<Kind> {
        match self {
            Self::List => Some(Kind::TaskList),
            Self::Filter => Some(Kind::TaskFilter),
            Self::Note => Some(Kind::Note),
            Self::Person => Some(Kind::Person),
            Self::Goal => Some(Kind::Goal),
            Self::Album => Some(Kind::Album),
            Self::Photo => Some(Kind::Photo),
            Self::Event => Some(Kind::Event),
            Self::Document => Some(Kind::Document),
            _ => None,
        }
    }

    #[must_use]
    pub const fn has_button(self) -> bool {
        matches!(
            self,
            Self::List
                | Self::Reminders
                | Self::Water
                | Self::Medicines
                | Self::Events
                | Self::Touch
        )
    }

    #[must_use]
    pub const fn has_tasks(self) -> bool {
        matches!(self, Self::List | Self::Filter | Self::Reminders)
    }

    #[must_use]
    pub const fn mixes(self) -> bool {
        !matches!(
            self,
            Self::Album | Self::Photo | Self::Document | Self::Memories
        )
    }
}

pub const MY_DAY: [Source; 6] = [
    Source::Events,
    Source::Medicines,
    Source::Birthdays,
    Source::Payments,
    Source::Reminders,
    Source::Water,
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Countdown {
    pub dots: bool,
    pub date: bool,
    #[serde(default)]
    pub list_id: Option<String>,
}

impl Default for Countdown {
    fn default() -> Self {
        Self {
            dots: true,
            date: true,
            list_id: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub source: Source,
    #[serde(default)]
    pub item_id: Option<String>,
    #[serde(default)]
    pub button: bool,
    #[serde(default)]
    pub order: Option<Order>,
    #[serde(default)]
    pub countdown: Option<Countdown>,
    #[serde(default)]
    pub off: bool,
}

impl Part {
    #[must_use]
    pub fn new(source: Source, item_id: Option<String>) -> Self {
        Self {
            source,
            item_id,
            button: source.has_button(),
            order: None,
            countdown: (source == Source::Event).then(Countdown::default),
            off: false,
        }
    }

    fn valid(&self) -> bool {
        let id = |id: &String| id::try_parse_id_bytes(id).is_some();
        let item = match (&self.item_id, self.source.kind()) {
            (Some(item), Some(_)) => id(item),
            (None, None) => true,
            _ => false,
        };
        let countdown = match (&self.countdown, self.source) {
            (Some(shown), Source::Event | Source::Person | Source::Goal) => {
                shown.list_id.as_ref().is_none_or(id)
            }
            (None, source) => source != Source::Event,
            _ => false,
        };
        item && countdown
            && (!self.button || self.source.has_button())
            && (self.order.is_none() || self.source.has_tasks())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub size: Size,
    pub layout: Layout,
    pub look: Look,
    pub parts: Vec<Part>,
    #[serde(default)]
    pub show_amounts: bool,
}

impl Recipe {
    #[must_use]
    pub fn single(part: Part) -> Self {
        let mut recipe = Self {
            size: Size::Small,
            layout: Layout::Single,
            look: Look::Own,
            parts: vec![part],
            show_amounts: false,
        };
        recipe.size = recipe.sizes()[0];
        recipe
    }

    #[must_use]
    pub fn sizes(&self) -> &'static [Size] {
        use Size::{Large, Medium, Small};
        match self.layout {
            Layout::MyDay => &[Large],
            Layout::Week | Layout::Mix => &[Medium, Large],
            Layout::Single => {
                let Some(part) = self.parts.first() else {
                    return &[Small];
                };
                match part.source {
                    Source::Spending => &[Medium],
                    Source::Album | Source::Photo | Source::Memories => &[Small, Medium, Large],
                    Source::Note | Source::Events => &[Small, Medium],
                    source if source.has_tasks() || part.countdown.is_some() => &[Small, Medium],
                    _ => &[Small],
                }
            }
        }
    }

    #[must_use]
    pub fn takes(&self, look: Look) -> bool {
        let single = (self.layout == Layout::Single)
            .then(|| self.parts.first())
            .flatten();
        match single.map(|part| part.source) {
            Some(Source::Album | Source::Photo | Source::Memories) => look == Look::Own,
            Some(Source::Person) if look == Look::Photo => {
                single.is_some_and(|part| part.countdown.is_none())
            }
            _ => look != Look::Photo,
        }
    }

    #[must_use]
    pub fn valid(&self) -> bool {
        let len = self.parts.len();
        let has = |source| self.parts.iter().any(|p| p.source == source);
        if !(1..=6).contains(&len)
            || self.parts.iter().all(|p| p.off)
            || !self.sizes().contains(&self.size)
            || !self.takes(self.look)
            || self.parts.iter().enumerate().any(|(i, p)| {
                !p.valid()
                    || self.parts[..i].iter().any(|q| {
                        q.source == p.source
                            && (q.item_id == p.item_id
                                || matches!(p.source, Source::List | Source::Filter))
                    })
            })
        {
            return false;
        }
        match self.layout {
            Layout::Single => len == 1 && self.parts[0].source != Source::Payments,
            Layout::MyDay => len == 6 && MY_DAY.into_iter().all(has),
            Layout::Week => len == 2 && has(Source::Events) && has(Source::Birthdays),
            Layout::Mix => self.parts.iter().all(|p| p.source.mixes()),
        }
    }
}

fn live(ctx: &CommandCtx<'_, '_>, id: &str, kind: Kind) -> Result<bool> {
    Ok(ctx.connection().query_row(
        "SELECT EXISTS(SELECT 1 FROM entity WHERE id=?1 AND kind=?2 AND deleted_at IS NULL)",
        rusqlite::params![id::parse_id_bytes(id)?, kind.as_str()],
        |r| r.get(0),
    )?)
}

fn validate(ctx: &CommandCtx<'_, '_>) -> Result<Option<String>> {
    let title = ctx.required_str("title")?.trim();
    if title.is_empty() || title.chars().any(char::is_control) {
        return Ok(Some("Give this widget a name.".into()));
    }
    let Ok(recipe) = serde_json::from_value::<Recipe>(ctx.input["recipe"].clone()) else {
        return Ok(Some("Choose a supported widget and parts.".into()));
    };
    if !recipe.valid() {
        return Ok(Some(
            "Choose at least one part that fits this widget.".into(),
        ));
    }
    if ctx.input.get("expected_rev").is_some() && !live(ctx, ctx.required_str("id")?, Kind::Widget)?
    {
        return Ok(Some("Choose a widget you still have.".into()));
    }
    for part in recipe.parts {
        let list = part.countdown.and_then(|shown| shown.list_id);
        for (item, kind) in [
            (part.item_id, part.source.kind()),
            (list, Some(Kind::TaskList)),
        ] {
            if let (Some(item), Some(kind)) = (item, kind)
                && !live(ctx, &item, kind)?
            {
                return Ok(Some("This item is unavailable. Choose another.".into()));
            }
        }
    }
    Ok(None)
}

fn save(ctx: &CommandCtx<'_, '_>) -> Result<Value> {
    let title = ctx.required_str("title")?.trim();
    let data = ctx.input["recipe"].to_string();
    if ctx.input.get("expected_rev").is_some() {
        let id = ctx.required_str("id")?;
        let renamed = entity::rename(ctx, id, title)?;
        let changed = ctx.connection().execute(
            "UPDATE widget SET recipe=?2 WHERE id=?1 AND recipe<>?2",
            rusqlite::params![id::parse_id_bytes(id)?, data],
        )? > 0;
        if changed {
            ctx.touch(id)?;
        }
        entity::with_rev(ctx, id, json!({"id":id,"changed":changed||renamed}))
    } else {
        let id = match ctx.optional_str("id") {
            Some(id) => {
                ctx.insert_entity_in(id, Kind::Widget, title, None)?;
                id.to_owned()
            }
            None => ctx.insert_entity_under(Kind::Widget, title, None)?,
        };
        ctx.connection().execute(
            "INSERT INTO widget(id,recipe) VALUES(?1,?2)",
            rusqlite::params![id::parse_id_bytes(&id)?, data],
        )?;
        Ok(json!({"id":id}))
    }
}

pub(super) fn export(db: &rusqlite::Connection) -> Result<Option<Vec<u8>>> {
    let mut stmt=db.prepare("SELECT e.id,e.title,w.recipe FROM entity e JOIN widget w ON w.id=e.id WHERE e.kind='widget' AND e.deleted_at IS NULL ORDER BY e.id")?;
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    let error = |source| VaultError::Json {
        context: "Widgets.jsonl".into(),
        source,
    };
    while let Some(row) = rows.next()? {
        let recipe: Recipe = serde_json::from_str(&row.get::<_, String>(2)?).map_err(error)?;
        let record =
            json!({"id":id::get_id(row,0)?,"title":row.get::<_,String>(1)?,"recipe":recipe});
        serde_json::to_writer(&mut out, &record).map_err(error)?;
        out.push(b'\n');
    }
    Ok((!out.is_empty()).then_some(out))
}

macro_rules! input {
    ($required:literal,$guard:literal) => {
        concat!(r#"{"type":"object","additionalProperties":false,"required":["title","recipe""#,$required,
        r#"],"properties":{"id":{"type":"string","minLength":1},"title":{"type":"string","minLength":1,"maxLength":64},"recipe":{"type":"object","maxProperties":5}"#,$guard,"}}")
    }
}

#[must_use]
pub fn definitions() -> Vec<CommandDefinition> {
    const VALID: CommandCondition = CommandCondition {
        predicate: "widget_can_be_drawn",
        check: validate,
    };
    vec![
        CommandDefinition::plain(
            "vault.add_item",
            "vault",
            input!("", ""),
            Idempotency::Once,
            &[VALID],
            save,
        ),
        CommandDefinition::plain(
            "vault.edit_item",
            "vault",
            input!(
                r#","id","expected_rev""#,
                r#","expected_rev":{"type":"integer","minimum":0}"#
            ),
            Idempotency::Idempotent,
            &[entity::STALE_GUARD[0], entity::STALE_GUARD[1], VALID],
            save,
        ),
    ]
}
