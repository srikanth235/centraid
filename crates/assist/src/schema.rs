use std::collections::{BTreeMap, BTreeSet};

use centraid_domain::chat::{ChatKind, KINDS};

use crate::manifest::{
    ActionCard, CatalogManifest, FieldCard, FieldType, GuideCard, is_tautological_action_gloss,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColType {
    Id,
    Text,
    Number,
    Money,
    Date,
    Bool,
    Enum(&'static [&'static str]),
    LinkRef(&'static str),
}

impl ColType {
    #[must_use]
    pub fn is_aggregatable(self) -> bool {
        matches!(self, Self::Number | Self::Money)
    }

    #[must_use]
    pub fn is_comparable(self) -> bool {
        matches!(self, Self::Number | Self::Money | Self::Date)
    }

    #[must_use]
    pub fn is_groupable(self) -> bool {
        matches!(self, Self::Enum(_) | Self::Bool | Self::Date | Self::Text)
    }

    #[must_use]
    pub fn is_sortable(self) -> bool {
        matches!(self, Self::Date | Self::Number | Self::Money | Self::Text)
    }
}

#[derive(Debug, Clone)]
pub struct ColumnDef {
    pub name: String,
    pub ty: ColType,
    pub unit: Option<&'static str>,
}

#[derive(Debug, Clone)]
pub struct TableDef {
    pub name: String,
    pub kind_id: String,
    pub app: &'static str,
    pub primary_date: Option<String>,
    pub searchable: bool,
    pub columns: Vec<ColumnDef>,
}

#[derive(Debug, Clone)]
pub struct AssistSchema {
    pub tables: Vec<TableDef>,
    pub actions: Vec<ActionCard>,
    pub guides: Vec<GuideCard>,
}

const FLOW_VALUES: &[&str] = &["spending", "income", "transfer"];
const VAULT_KIND_VALUES: &[&str] = &[
    "person",
    "event",
    "task",
    "note",
    "document",
    "photo",
    "album",
    "transaction",
    "workout",
    "account",
    "category",
];

impl AssistSchema {
    #[must_use]
    pub fn from_domain_and_catalog(base_catalog: &CatalogManifest) -> Self {
        let mut tables = Vec::new();
        for kind in KINDS {
            if kind.id == "locker_item" {
                continue;
            }
            tables.push(table_from_kind(kind));
        }
        tables.push(vault_search_table());

        let actions = curate_actions(&base_catalog.actions);
        let guides = base_catalog.guides.clone();

        Self {
            tables,
            actions,
            guides,
        }
    }

    #[must_use]
    pub fn compiled() -> &'static Self {
        static SCHEMA: std::sync::OnceLock<AssistSchema> = std::sync::OnceLock::new();
        SCHEMA.get_or_init(|| Self::from_domain_and_catalog(crate::manifest::compiled_manifest()))
    }

    #[must_use]
    pub fn with_extra_actions(&self, extras: &[ActionCard]) -> Self {
        let mut cloned = self.clone();
        for card in extras {
            if !cloned.actions.iter().any(|existing| existing.op == card.op) {
                let mut c = card.clone();
                canonicalize_action_fields(&mut c);
                cloned.actions.push(c);
            }
        }
        cloned
    }

    #[must_use]
    pub fn table(&self, name: &str) -> Option<&TableDef> {
        self.tables.iter().find(|t| t.name == name)
    }

    #[must_use]
    pub fn table_of_kind(&self, kind: &str) -> Option<&TableDef> {
        self.tables.iter().find(|t| t.kind_id == kind)
    }

    #[must_use]
    pub fn action(&self, op: &str) -> Option<&ActionCard> {
        self.actions.iter().find(|a| a.op == op)
    }

    #[must_use]
    pub fn render_static_prefix(&self) -> String {
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for t in &self.tables {
            for c in &t.columns {
                if let ColType::Enum(vals) = c.ty
                    && !vals.is_empty()
                {
                    let spec = vals.join("|");
                    *counts.entry(spec).or_insert(0) += 1;
                }
            }
        }
        for a in &self.actions {
            for f in &a.fields {
                if let FieldType::Enum(vals) = &f.field_type
                    && !vals.is_empty()
                {
                    let spec = vals.join("|");
                    *counts.entry(spec).or_insert(0) += 1;
                }
            }
        }

        let mut shared: BTreeMap<String, String> = BTreeMap::new();
        let mut enum_defs = Vec::new();
        for (spec, cnt) in &counts {
            if *cnt >= 2 {
                let tag = format!("E{}", enum_defs.len() + 1);
                enum_defs.push(format!("{tag}=[{spec}]"));
                shared.insert(spec.clone(), tag);
            }
        }

        let mut lines = vec![
            "<|im_start|>system".to_owned(),
            "Translate to one Centraid statement. Never invent columns, ops, or values. Emit CLARIFY() if ambiguous, missing target/date, or unsupported."
                .to_owned(),
            centraid_domain::chat_dialect::READS_SYNTAX_GUIDE.to_owned(),
            centraid_domain::chat_dialect::SCALAR_SYNTAX_GUIDE.to_owned(),
            "PREDICATES: during(t), about('text'|@mN), NOT about('text'|@mN), ref('name'|@mN|it), NOT ref('name'|@mN). Use fitting @mN; ignore unrelated MATCHES. Dates: 'last monday', 'day after tomorrow', 'this year', 'overdue'."
                .to_owned(),
            centraid_domain::chat_dialect::WRITES_SYNTAX_GUIDE.to_owned(),
            "OTHER: OPEN(\"id\") | MORE() | CHAT() | CLARIFY() | UNDO() | CANCEL()".to_owned(),
        ];
        if !enum_defs.is_empty() {
            lines.push(format!("ENUMS: {}", enum_defs.join("; ")));
        }
        lines.push("VIEWS:".to_owned());
        for t in &self.tables {
            lines.push(render_create_view(t, &shared));
        }
        lines.push("ACTIONS:".to_owned());
        for a in &self.actions {
            lines.push(render_action(a, &shared));
        }
        lines.push("GUIDES:".to_owned());
        for g in &self.guides {
            lines.push(format!("OPEN(\"{}\") // {}", g.id, g.gloss));
        }
        lines.push("<|im_end|>".to_owned());
        lines.join("\n")
    }
}

fn table_from_kind(kind: &ChatKind) -> TableDef {
    let table_name = kind.plural.replace(' ', "_");
    let mut columns = Vec::new();
    let mut seen = BTreeSet::new();

    let mut push_col = |name: String, ty: ColType, unit: Option<&'static str>| {
        if seen.insert(name.clone()) {
            columns.push(ColumnDef { name, ty, unit });
        }
    };

    if kind.id != "daily_figure" {
        push_col("id".to_owned(), ColType::Id, None);
    }

    if kind.name_source.0 == "entity" {
        let name_col = if matches!(
            kind.id,
            "person" | "account" | "category" | "album" | "notebook" | "folder" | "list"
        ) {
            "name"
        } else {
            "title"
        };
        push_col(name_col.to_owned(), ColType::Text, None);
    } else if kind.id == "budget" {
        push_col("category".to_owned(), ColType::Text, None);
    } else if kind.id == "rule" {
        push_col("match_text".to_owned(), ColType::Text, None);
    }

    let primary_date = kind.date.map(|(date_name, _)| {
        let col = date_name.replace(' ', "_");
        push_col(col.clone(), ColType::Date, None);
        col
    });

    if kind.id == "event" {
        push_col("day".to_owned(), ColType::Text, None);
    }
    if kind.id == "transaction" {
        push_col("flow".to_owned(), ColType::Enum(FLOW_VALUES), None);
        push_col("month".to_owned(), ColType::Text, None);
    }
    if kind.id == "person" {
        push_col("reconnect".to_owned(), ColType::Bool, None);
        push_col("birthday".to_owned(), ColType::Date, None);
        push_col("phone".to_owned(), ColType::Text, None);
        push_col("email".to_owned(), ColType::Text, None);
    }
    if matches!(kind.id, "event" | "task") {
        push_col("repeating".to_owned(), ColType::Bool, None);
    }
    if kind.id == "budget" {
        push_col("spent".to_owned(), ColType::Money, None);
        push_col("remaining".to_owned(), ColType::Money, None);
    }
    if kind.id == "account" {
        push_col("balance".to_owned(), ColType::Money, None);
    }

    for field in kind.fields {
        let col_name = match (kind.id, field.name) {
            ("event", "duration") => "duration_min",
            ("person", "cadence") => "cadence_days",
            (_, other) => other,
        };
        let ty = match field.kind {
            "number" => ColType::Number,
            "money" => ColType::Money,
            "bool" => ColType::Bool,
            "date" => ColType::Date,
            "enum" => ColType::Enum(enum_slice_for(kind.id, field.name)),
            _ => ColType::Text,
        };
        push_col(col_name.to_owned(), ty, field.unit);
    }

    for link in kind.links {
        if let Some(col_name) = executable_link_col_name(kind.id, link.via, link.kind) {
            push_col(col_name.to_owned(), ColType::LinkRef(link.kind), None);
        }
    }
    if matches!(kind.id, "photo" | "event") {
        push_col("at_place".to_owned(), ColType::LinkRef("place"), None);
    }

    let searchable = kind.id != "daily_figure";

    TableDef {
        name: table_name,
        kind_id: kind.id.to_owned(),
        app: kind.app,
        primary_date,
        searchable,
        columns,
    }
}

fn vault_search_table() -> TableDef {
    TableDef {
        name: "vault".to_owned(),
        kind_id: "vault".to_owned(),
        app: "vault",
        primary_date: Some("date".to_owned()),
        searchable: true,
        columns: vec![
            ColumnDef {
                name: "kind".to_owned(),
                ty: ColType::Enum(VAULT_KIND_VALUES),
                unit: None,
            },
            ColumnDef {
                name: "title".to_owned(),
                ty: ColType::Text,
                unit: None,
            },
            ColumnDef {
                name: "date".to_owned(),
                ty: ColType::Date,
                unit: None,
            },
            ColumnDef {
                name: "starred".to_owned(),
                ty: ColType::Bool,
                unit: None,
            },
        ],
    }
}

fn executable_link_col_name(kind_id: &str, via: &str, target_kind: &str) -> Option<&'static str> {
    match (kind_id, via, target_kind) {
        ("event", "attendee", "person") => Some("with_person"),
        ("task" | "note", "about", "person") => Some("about_person"),
        ("task", "subtask", "task") => Some("parent_task"),
        ("task", "list_column", "list") => Some("in_list"),
        ("document", "folder_column", "folder") => Some("in_folder"),
        ("note", "entry", "notebook") => Some("in_notebook"),
        ("photo", "entry", "album") => Some("in_album"),
        ("photo", "depicts", "person") => Some("with_person"),
        _ => None,
    }
}

fn enum_slice_for(kind_id: &str, field_name: &str) -> &'static [&'static str] {
    static CACHE: std::sync::OnceLock<
        BTreeMap<(&'static str, &'static str), &'static [&'static str]>,
    > = std::sync::OnceLock::new();
    let map = CACHE.get_or_init(|| {
        let mut m = BTreeMap::new();
        for kind in KINDS {
            for f in kind.fields {
                if f.kind == "enum" && !f.values.is_empty() {
                    let leaked_strs: Vec<&'static str> = f.values.iter().map(|(k, _)| *k).collect();
                    let slice: &'static [&'static str] = Box::leak(leaked_strs.into_boxed_slice());
                    m.insert((kind.id, f.name), slice);
                }
            }
        }
        m
    });
    map.get(&(kind_id, field_name)).copied().unwrap_or(&[])
}

fn curate_actions(base: &[ActionCard]) -> Vec<ActionCard> {
    let mut out = Vec::new();
    for card in base {
        if !is_curated_chat_action(&card.op) {
            continue;
        }
        let mut cloned = card.clone();
        if cloned.op == "note.edit" {
            cloned.fields.retain(|f| {
                !matches!(
                    f.name.as_str(),
                    "body" | "append" | "remove_item" | "toggle_item" | "format" | "properties"
                )
            });
        }
        if cloned.op == "note.create" {
            cloned
                .fields
                .retain(|f| !matches!(f.name.as_str(), "format" | "properties"));
        }
        if cloned.op == "entity.empty_trash" {
            cloned.fields.retain(|f| f.name == "kind");
            for f in &mut cloned.fields {
                if f.name == "kind" {
                    f.field_type = FieldType::Enum(
                        [
                            "task",
                            "note",
                            "document",
                            "photo",
                            "person",
                            "transaction",
                            "account",
                        ]
                        .into_iter()
                        .map(str::to_owned)
                        .collect(),
                    );
                }
            }
        }
        if matches!(cloned.op.as_str(), "person.add_date" | "person.edit_date") {
            for f in &mut cloned.fields {
                if f.name == "kind" {
                    f.field_type = FieldType::Enum(
                        ["birthday", "anniversary", "other"]
                            .into_iter()
                            .map(str::to_owned)
                            .collect(),
                    );
                }
            }
        }
        if cloned.op == "task.reopen" {
            cloned.fields.retain(|f| f.name == "id");
        }
        if matches!(cloned.op.as_str(), "person.add" | "person.edit") {
            cloned.fields.retain(|f| {
                !matches!(
                    f.name.as_str(),
                    "form" | "prefix" | "suffix" | "middle" | "list_id"
                )
            });
        }
        if cloned.op == "person.save_contact_point" {
            cloned.fields.retain(|f| f.name != "point_id");
        }
        if cloned.op == "event.add_guest" {
            cloned
                .fields
                .retain(|f| !matches!(f.name.as_str(), "role" | "status" | "organizer"));
        }
        if cloned.op == "person.add_note" {
            cloned
                .fields
                .retain(|f| !matches!(f.name.as_str(), "note_id" | "text"));
            for f in &mut cloned.fields {
                if f.name == "title" {
                    f.required = true;
                }
            }
        }
        if matches!(cloned.op.as_str(), "measurement.log" | "measurement.clear") {
            cloned
                .fields
                .retain(|f| !matches!(f.name.as_str(), "id" | "person_id"));
            if cloned.op == "measurement.clear" {
                for f in &mut cloned.fields {
                    if f.name == "metric" {
                        f.required = true;
                    }
                }
            }
        }
        if cloned.op == "rule.add" {
            cloned.fields.retain(|f| {
                !matches!(
                    f.name.as_str(),
                    "action_json" | "scope" | "enabled" | "min" | "max"
                )
            });
            for f in &mut cloned.fields {
                if f.name == "category_id" {
                    f.required = true;
                }
            }
        }
        if cloned.op == "rule.edit" {
            cloned
                .fields
                .retain(|f| !matches!(f.name.as_str(), "action_json" | "scope" | "min" | "max"));
        }
        if matches!(cloned.op.as_str(), "task.add" | "task.edit") {
            cloned
                .fields
                .retain(|f| !matches!(f.name.as_str(), "done_at" | "scheduled_on"));
        }
        if cloned.op == "transaction.add" {
            cloned
                .fields
                .retain(|f| !matches!(f.name.as_str(), "splits" | "status"));
            for f in &mut cloned.fields {
                if f.name == "title" {
                    f.required = true;
                } else if matches!(f.name.as_str(), "account_id" | "posted_on") {
                    f.required = false;
                }
            }
        }
        if cloned.op == "transaction.edit" {
            cloned
                .fields
                .retain(|f| !matches!(f.name.as_str(), "splits" | "status"));
        }
        if cloned.op == "transaction.split" {
            for f in &mut cloned.fields {
                if f.name == "parts" {
                    f.field_type = FieldType::Text;
                }
            }
        }
        if cloned.op == "category.delete" && cloned.gloss.trim().is_empty() {
            cloned.gloss = "delete category".to_owned();
        }
        if matches!(
            cloned.op.as_str(),
            "transaction.add" | "transaction.edit" | "budget.set"
        ) {
            for f in &mut cloned.fields {
                if f.name == "amount_minor" {
                    f.name = "amount".to_owned();
                    f.field_type = FieldType::Money;
                }
            }
        }
        if cloned.op == "account.set_opening" {
            for f in &mut cloned.fields {
                if f.name == "opening_minor" {
                    f.name = "amount".to_owned();
                    f.field_type = FieldType::Money;
                    f.required = true;
                }
            }
        }
        if cloned.op == "checkpoint.record" {
            for f in &mut cloned.fields {
                if f.name == "balance_minor" {
                    f.name = "amount".to_owned();
                    f.field_type = FieldType::Money;
                    f.required = true;
                } else if f.name == "day" {
                    f.required = false;
                }
            }
        }
        if cloned.op == "account.add" {
            for f in &mut cloned.fields {
                if f.name == "opening_minor" {
                    f.name = "opening".to_owned();
                    f.field_type = FieldType::Money;
                    f.required = false;
                }
            }
        }
        if matches!(cloned.op.as_str(), "task.edit" | "event.edit")
            && !cloned.fields.iter().any(|f| f.name == "shift")
        {
            cloned.fields.push(FieldCard {
                name: "shift".to_owned(),
                field_type: FieldType::Text,
                required: false,
                cue: Some("interval".to_owned()),
            });
        }
        canonicalize_action_fields(&mut cloned);
        out.push(cloned);
    }

    for mut custom in [
        (
            "note.append",
            "add item or line to note or checklist",
            vec![
                FieldCard {
                    name: "id".to_owned(),
                    field_type: FieldType::EntityRef,
                    required: true,
                    cue: None,
                },
                FieldCard {
                    name: "items".to_owned(),
                    field_type: FieldType::Set,
                    required: true,
                    cue: Some("list".to_owned()),
                },
            ],
        ),
        (
            "note.remove_item",
            "remove item from note or checklist",
            vec![
                FieldCard {
                    name: "id".to_owned(),
                    field_type: FieldType::EntityRef,
                    required: true,
                    cue: None,
                },
                FieldCard {
                    name: "items".to_owned(),
                    field_type: FieldType::Set,
                    required: true,
                    cue: Some("list".to_owned()),
                },
            ],
        ),
        (
            "note.toggle_item",
            "check or uncheck item on checklist",
            vec![
                FieldCard {
                    name: "id".to_owned(),
                    field_type: FieldType::EntityRef,
                    required: true,
                    cue: None,
                },
                FieldCard {
                    name: "items".to_owned(),
                    field_type: FieldType::Set,
                    required: true,
                    cue: Some("list".to_owned()),
                },
            ],
        ),
    ] {
        let mut card = ActionCard {
            op: custom.0.to_owned(),
            app: "notes".to_owned(),
            command: "note.edit".to_owned(),
            gloss: custom.1.to_owned(),
            destructive: false,
            fields: std::mem::take(&mut custom.2),
        };
        canonicalize_action_fields(&mut card);
        out.push(card);
    }

    out
}

pub fn canonicalize_action_fields(card: &mut ActionCard) {
    card.fields.sort_by(|a, b| {
        (!a.required, field_priority_rank(&a.name), &a.name).cmp(&(
            !b.required,
            field_priority_rank(&b.name),
            &b.name,
        ))
    });
}

fn field_priority_rank(name: &str) -> u8 {
    match name {
        "id" | "device_id" | "sub_id" | "vehicle_id" | "pet_id" | "plant_id" | "book_id"
        | "category_id" | "date_id" | "point_id" | "from" | "people" => 0,
        "into" | "person_id" | "account_id" | "other_id" | "photo_id" | "ids" => 1,
        "title" | "kind" | "service" | "med" | "care" | "mode" | "cycle" | "metric" | "type"
        | "name" | "label" | "match" | "scope" => 2,
        "amount" | "amount_minor" | "opening" | "opening_minor" | "value" | "cost" | "pages"
        | "distance_m" | "moving_s" | "mileage" | "fee" | "percent" | "energy_kcal" | "climb_m"
        | "heart_bpm" => 3,
        "starts" | "due" | "posted_on" | "day" | "month" | "on" | "given_on" | "date"
        | "taken_at" | "expires_on" | "journal_on" | "opening_on" | "ends" => 4,
        "body" | "body_text" | "items" | "text" | "shift" | "rule" | "priority" | "status"
        | "duration_min" | "description" | "notes" | "memo" | "preferred" | "role" => 5,
        _ => 6,
    }
}

fn is_curated_chat_action(op: &str) -> bool {
    matches!(
        op,
        "account.add"
            | "account.edit"
            | "account.set_opening"
            | "budget.set"
            | "budget.set_carry"
            | "category.add"
            | "category.delete"
            | "checkpoint.record"
            | "rule.add"
            | "rule.edit"
            | "rule.delete"
            | "transaction.add"
            | "transaction.edit"
            | "transaction.categorize"
            | "transaction.split"
            | "transaction.link_transfer"
            | "transaction.unlink_transfer"
            | "container.create"
            | "album.set_cover"
            | "entity.trash"
            | "entity.restore"
            | "entity.move"
            | "entity.purge"
            | "entity.empty_trash"
            | "flag.set/starred"
            | "flag.set/archived"
            | "flag.clear/starred"
            | "flag.clear/archived"
            | "tag.add"
            | "tag.remove"
            | "event.propose"
            | "event.add_guest"
            | "event.edit"
            | "event.cancel"
            | "event.respond"
            | "task.add"
            | "task.edit"
            | "task.complete"
            | "task.reopen"
            | "task.cancel"
            | "note.create"
            | "note.edit"
            | "document.create_text"
            | "document.edit"
            | "photo.edit"
            | "photo.set_place"
            | "place.add"
            | "place.edit"
            | "place.merge"
            | "person.add"
            | "person.edit"
            | "person.add_date"
            | "person.add_note"
            | "person.add_relationship"
            | "person.save_contact_point"
            | "person.merge"
            | "touch.log"
            | "touch.edit"
            | "workout.log"
            | "workout.edit"
            | "measurement.log"
            | "measurement.clear"
    )
}

pub(crate) fn render_create_view(t: &TableDef, shared: &BTreeMap<String, String>) -> String {
    let cols: Vec<String> = t
        .columns
        .iter()
        .filter(|c| c.name != "id")
        .map(|c| match c.ty {
            ColType::Enum(vals) => {
                let spec = vals.join("|");
                if let Some(tag) = shared.get(&spec) {
                    format!("{}:{tag}", c.name)
                } else {
                    format!("{}[{spec}]", c.name)
                }
            }
            ColType::Date => format!("{}:d", c.name),
            ColType::Money => format!("{}:m", c.name),
            ColType::Number => format!("{}:n", c.name),
            ColType::Bool => format!("{}:b", c.name),
            ColType::LinkRef(_) => format!("{}:ref", c.name),
            ColType::Text | ColType::Id => c.name.clone(),
        })
        .collect();
    format!("CREATE VIEW {} ({});", t.name, cols.join(", "))
}

pub(crate) fn render_action(a: &ActionCard, shared: &BTreeMap<String, String>) -> String {
    let slots: Vec<String> = a
        .fields
        .iter()
        .map(|f| {
            let req = if f.required { "*" } else { "" };
            if f.name == "shift" {
                return "shift:interval".to_owned();
            }
            if f.name == "items" && matches!(f.field_type, FieldType::Set) {
                return "*items:list".to_owned();
            }
            match &f.field_type {
                FieldType::Enum(vals) => {
                    let spec = vals.join("|");
                    if let Some(tag) = shared.get(&spec) {
                        format!("{req}{}:{tag}", f.name)
                    } else {
                        format!("{req}{}:[{spec}]", f.name)
                    }
                }
                FieldType::Date => format!("{req}{}:at", f.name),
                FieldType::Money => format!("{req}{}:m", f.name),
                FieldType::Number => format!("{req}{}:n", f.name),
                FieldType::Bool => format!("{req}{}:b", f.name),
                FieldType::EntityRef => format!("{req}{}:ref", f.name),
                FieldType::Set => format!("{req}{}:set", f.name),
                FieldType::Phone => format!("{req}{}:p", f.name),
                FieldType::Email => format!("{req}{}:e", f.name),
                FieldType::ContactValue => format!("{req}{}:c", f.name),
                FieldType::Text => format!("{req}{}", f.name),
            }
        })
        .collect();
    if a.gloss.is_empty() || is_tautological_action_gloss(&a.op, &a.gloss) {
        format!("{}({})", a.op, slots.join(","))
    } else {
        format!("{}({}) // {}", a.op, slots.join(","), a.gloss)
    }
}

#[must_use]
pub fn supports_bulk_subquery(op: &str) -> bool {
    matches!(
        op,
        "entity.trash"
            | "entity.restore"
            | "entity.move"
            | "flag.set/starred"
            | "flag.set/archived"
            | "flag.clear/starred"
            | "flag.clear/archived"
            | "task.complete"
            | "task.cancel"
            | "task.edit"
            | "event.cancel"
            | "event.edit"
            | "tag.add"
            | "tag.remove"
            | "transaction.categorize"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_covers_every_non_locker_kind_and_field() {
        let schema = AssistSchema::compiled();
        for kind in KINDS {
            if kind.id == "locker_item" {
                assert!(schema.table("locker_items").is_none());
                continue;
            }
            let expected_name = kind.plural.replace(' ', "_");
            let table = schema
                .table(&expected_name)
                .unwrap_or_else(|| panic!("missing table {expected_name}"));
            if let Some((d, _)) = kind.date {
                let expected_date = d.replace(' ', "_");
                assert_eq!(table.primary_date.as_deref(), Some(expected_date.as_str()));
            }
        }
        assert!(schema.table("vault").is_some());
        assert!(schema.action("note.append").is_some());
        assert!(schema.action("reminder.remove").is_none());
        assert!(schema.action("reading.add").is_none());
        let note_edit = schema.action("note.edit").unwrap();
        assert!(!note_edit.fields.iter().any(|f| f.name == "body"));
        let df = schema.table("daily_figures").unwrap();
        assert!(!df.columns.iter().any(|c| c.name == "query"));
        let add_note = schema.action("person.add_note").unwrap();
        assert!(
            add_note
                .fields
                .iter()
                .any(|f| f.name == "title" && f.required)
        );
        assert!(
            !add_note
                .fields
                .iter()
                .any(|f| f.name == "text" || f.name == "note_id")
        );
        let meas_log = schema.action("measurement.log").unwrap();
        assert!(
            !meas_log
                .fields
                .iter()
                .any(|f| f.name == "id" || f.name == "person_id")
        );
        let rule_add = schema.action("rule.add").unwrap();
        assert!(
            rule_add
                .fields
                .iter()
                .any(|f| f.name == "category_id" && f.required)
        );
        for stripped in ["action_json", "scope", "enabled", "min", "max"] {
            assert!(!rule_add.fields.iter().any(|f| f.name == stripped));
        }
        assert!(
            schema
                .table("budgets")
                .unwrap()
                .columns
                .iter()
                .any(|c| c.name == "remaining")
        );
        assert!(
            schema
                .table("budgets")
                .unwrap()
                .columns
                .iter()
                .any(|c| c.name == "spent")
        );
        assert!(
            schema
                .table("accounts")
                .unwrap()
                .columns
                .iter()
                .any(|c| c.name == "balance")
        );
        assert!(
            schema
                .table("people")
                .unwrap()
                .columns
                .iter()
                .any(|c| c.name == "birthday")
        );
        assert!(
            schema
                .table("people")
                .unwrap()
                .columns
                .iter()
                .any(|c| c.name == "org")
        );
        assert!(
            schema
                .table("notes")
                .unwrap()
                .columns
                .iter()
                .any(|c| c.name == "journal_on")
        );
        assert!(
            schema
                .table("documents")
                .unwrap()
                .columns
                .iter()
                .any(|c| c.name == "expires_on")
        );
        assert!(
            schema
                .table("events")
                .unwrap()
                .columns
                .iter()
                .any(|c| c.name == "ends")
        );
        assert!(
            schema
                .table("events")
                .unwrap()
                .columns
                .iter()
                .any(|c| c.name == "repeating")
        );
        assert!(
            schema
                .table("tasks")
                .unwrap()
                .columns
                .iter()
                .any(|c| c.name == "repeating")
        );
        let empty_trash = schema.action("entity.empty_trash").unwrap();
        let et_kind = empty_trash
            .fields
            .iter()
            .find(|f| f.name == "kind")
            .unwrap();
        assert_eq!(
            et_kind.field_type,
            FieldType::Enum(
                [
                    "task",
                    "note",
                    "document",
                    "photo",
                    "person",
                    "transaction",
                    "account",
                ]
                .into_iter()
                .map(str::to_owned)
                .collect()
            )
        );
        let add_date = schema.action("person.add_date").unwrap();
        let ad_kind = add_date.fields.iter().find(|f| f.name == "kind").unwrap();
        assert_eq!(
            ad_kind.field_type,
            FieldType::Enum(
                ["birthday", "anniversary", "other"]
                    .into_iter()
                    .map(str::to_owned)
                    .collect()
            )
        );
    }

    #[test]
    fn curated_actions_match_phase_2a_contract() {
        let schema = AssistSchema::compiled();
        assert_eq!(schema.actions.len(), 65);
        for op in [
            "account.set_opening",
            "budget.set_carry",
            "checkpoint.record",
            "rule.add",
            "rule.edit",
            "rule.delete",
            "transaction.unlink_transfer",
            "album.set_cover",
            "entity.purge",
            "event.respond",
            "place.merge",
            "measurement.clear",
        ] {
            assert!(schema.action(op).is_some(), "missing {op}");
        }
        for op in [
            "entity.retitle",
            "container.move",
            "container.style",
            "alert.snooze",
            "reminder.add",
            "reminder.remove",
            "person.move",
        ] {
            assert!(schema.action(op).is_none(), "unexpected {op}");
        }

        let set_opening = schema.action("account.set_opening").unwrap();
        assert!(
            set_opening
                .fields
                .iter()
                .any(|f| f.name == "amount" && f.field_type == FieldType::Money && f.required)
        );
        assert!(!set_opening.fields.iter().any(|f| f.name == "opening_minor"));

        let checkpoint = schema.action("checkpoint.record").unwrap();
        assert!(
            checkpoint
                .fields
                .iter()
                .any(|f| f.name == "amount" && f.field_type == FieldType::Money && f.required)
        );
        assert!(
            checkpoint
                .fields
                .iter()
                .any(|f| f.name == "day" && !f.required)
        );
        assert!(!checkpoint.fields.iter().any(|f| f.name == "balance_minor"));

        let account_add = schema.action("account.add").unwrap();
        assert!(
            account_add
                .fields
                .iter()
                .any(|f| f.name == "opening" && f.field_type == FieldType::Money && !f.required)
        );
        assert!(!account_add.fields.iter().any(|f| f.name == "opening_minor"));

        let rule_add = schema.action("rule.add").unwrap();
        assert_eq!(
            rule_add
                .fields
                .iter()
                .filter(|f| f.required)
                .map(|f| f.name.as_str())
                .collect::<BTreeSet<_>>(),
            BTreeSet::from(["match", "text", "category_id"])
        );
        assert_eq!(
            rule_add
                .fields
                .iter()
                .filter(|f| !f.required)
                .map(|f| f.name.as_str())
                .collect::<BTreeSet<_>>(),
            BTreeSet::from(["account_id", "display_name"])
        );

        let rule_edit = schema.action("rule.edit").unwrap();
        assert_eq!(
            rule_edit
                .fields
                .iter()
                .filter(|f| f.required)
                .map(|f| f.name.as_str())
                .collect::<BTreeSet<_>>(),
            BTreeSet::from(["id"])
        );
        assert_eq!(
            rule_edit
                .fields
                .iter()
                .filter(|f| !f.required)
                .map(|f| f.name.as_str())
                .collect::<BTreeSet<_>>(),
            BTreeSet::from([
                "match",
                "text",
                "category_id",
                "account_id",
                "display_name",
                "enabled",
            ])
        );

        let meas_clear = schema.action("measurement.clear").unwrap();
        assert!(
            meas_clear
                .fields
                .iter()
                .any(|f| f.name == "metric" && f.required)
        );
        assert!(
            meas_clear
                .fields
                .iter()
                .any(|f| f.name == "day" && !f.required)
        );
        assert!(
            !meas_clear
                .fields
                .iter()
                .any(|f| f.name == "id" || f.name == "person_id")
        );

        assert!(!supports_bulk_subquery("entity.purge"));
    }
}
