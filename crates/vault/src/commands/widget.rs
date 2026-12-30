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
choices!(Layout, Single, Morning, Week, Evening, Mix);
choices!(
    Source, List, Filter, Note, Person, Goal, Album, Water, Medicines, Events, Birthdays, Payments,
    Reminders
);
choices!(Style, List, Number, Progress, Countdown, Text, Photo, Row);
choices!(Button, Add, Glass, Taken, Tick);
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
            _ => None,
        }
    }

    #[must_use]
    pub const fn style(self) -> Style {
        match self {
            Self::List | Self::Filter => Style::List,
            Self::Note => Style::Text,
            Self::Person => Style::Countdown,
            Self::Goal => Style::Progress,
            Self::Album => Style::Photo,
            Self::Water => Style::Number,
            _ => Style::Row,
        }
    }
}

pub const MORNING: [Source; 6] = [
    Source::Events,
    Source::Medicines,
    Source::Birthdays,
    Source::Payments,
    Source::Reminders,
    Source::Water,
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub source: Source,
    pub style: Style,
    pub item_id: Option<String>,
    pub button: Option<Button>,
    pub order: Option<Order>,
    #[serde(default)]
    pub off: bool,
}

impl Part {
    #[must_use]
    pub fn new(source: Source, item_id: Option<String>) -> Self {
        let button = match source {
            Source::List => Some(Button::Add),
            Source::Medicines => Some(Button::Taken),
            Source::Water => Some(Button::Glass),
            _ => None,
        };
        Self {
            source,
            style: source.style(),
            item_id,
            button,
            order: None,
            off: false,
        }
    }

    fn valid(&self) -> bool {
        use Source::{Filter, List, Medicines, Reminders, Water};
        let style = self.style == self.source.style()
            || matches!(
                (self.source, self.style),
                (
                    List | Filter | Reminders,
                    Style::Number | Style::Row | Style::List
                ) | (Water, Style::Row)
            );
        let button = match self.button {
            None => true,
            Some(Button::Add) => matches!(self.source, List | Reminders),
            Some(Button::Taken) => self.source == Medicines,
            Some(Button::Glass) => self.source == Water,
            Some(Button::Tick) => {
                matches!(self.source, List | Filter | Reminders) && self.style != Style::Number
            }
        };
        let item = match (&self.item_id, self.source.kind()) {
            (Some(id), Some(_)) => id::try_parse_id_bytes(id).is_some(),
            (None, None) => true,
            _ => false,
        };
        style
            && button
            && item
            && (self.order.is_none() || matches!(self.source, List | Filter | Reminders))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub size: Size,
    pub layout: Layout,
    pub parts: Vec<Part>,
    #[serde(default)]
    pub show_amounts: bool,
}

impl Recipe {
    #[must_use]
    pub fn valid(&self) -> bool {
        let len = self.parts.len();
        let has = |source| self.parts.iter().any(|p| p.source == source);
        if !(1..=6).contains(&len)
            || self.parts.iter().all(|p| p.off)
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
            Layout::Single => len == 1,
            Layout::Morning => len == 6 && MORNING.into_iter().all(has),
            Layout::Week => len == 2 && has(Source::Events) && has(Source::Birthdays),
            Layout::Evening => len == 2 && has(Source::Events) && has(Source::Reminders),
            Layout::Mix => true,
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
        if let (Some(item), Some(kind)) = (part.item_id, part.source.kind())
            && !live(ctx, &item, kind)?
        {
            return Ok(Some("This item is unavailable. Choose another.".into()));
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
        r#"],"properties":{"id":{"type":"string","minLength":1},"title":{"type":"string","minLength":1,"maxLength":64},"recipe":{"type":"object","maxProperties":4}"#,$guard,"}}")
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
            "vault.widget_create",
            "vault",
            input!("", ""),
            Idempotency::Once,
            &[VALID],
            save,
        ),
        CommandDefinition::plain(
            "vault.widget_edit",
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
