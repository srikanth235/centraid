use std::collections::BTreeSet;

use centraid_domain::chat::{
    ArgumentRule, KindSchema, ReadScope, argument_rule, field_priority_rank, kinds,
};
pub use centraid_domain::chat::{ColType, ColumnDef, TableDef};

use crate::manifest::{ActionCard, CatalogManifest, FieldType, GuideCard};

#[derive(Debug, Clone)]
pub struct AssistSchema {
    pub tables: Vec<TableDef>,
    pub actions: Vec<ActionCard>,
    pub guides: Vec<GuideCard>,
}

impl AssistSchema {
    #[must_use]
    pub fn from_domain_and_catalog(base_catalog: &CatalogManifest) -> Self {
        let tables = kinds()
            .iter()
            .filter_map(|kind| kind.table.clone())
            .collect();
        let actions = base_catalog
            .actions
            .iter()
            .filter(|card| crate::manifest::compiled_manifest().action(&card.op) == Some(*card))
            .cloned()
            .collect();
        Self {
            tables,
            actions,
            guides: base_catalog.guides.clone(),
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
    pub fn action(&self, op: &str) -> Option<&ActionCard> {
        self.actions.iter().find(|a| a.op == op)
    }

    #[must_use]
    pub fn render_static_prefix(&self) -> String {
        let sel = centraid_domain::chat_dialect::SELECT_KW;
        let mut lines = vec![
            "<|im_start|>system".to_owned(),
            "Map USER to one Centraid statement. Never invent fields, ops, or values.".to_owned(),
            "RULES:".to_owned(),
            format!("- Lookup -> {sel} ... (use fitting @mN; ignore unrelated MATCHES)."),
            format!("- Change -> {}", centraid_domain::chat_dialect::WRITES_SYNTAX_GUIDE),
            format!("- Calc -> {}", centraid_domain::chat_dialect::SCALAR_SYNTAX_GUIDE),
            "- Secrets (password, PIN, CVV, expiry, 2FA, passkey) -> OPEN(\"locker.wall\").".to_owned(),
            "- Chat, drafting, greetings, trivia -> CHAT().".to_owned(),
            "- Ambiguous target, missing slot/date, unsupported -> CLARIFY().".to_owned(),
            "- Trash: entity.trash; permanent: entity.purge; cancel event: event.cancel.".to_owned(),
            "- Money excludes transfers by default (transfer = true if asked); spend: flow = 'out', income: 'in'; filter with about('...').".to_owned(),
            format!("READ: {}", centraid_domain::chat_dialect::READS_SYNTAX_GUIDE),
            "FILTER: during(t), [NOT] about('text'|@mN), [NOT] ref('name'|@mN|it), IS [NOT] NULL".to_owned(),
            "CONTROL: MORE() | UNDO() | CANCEL() | CHAT() | CLARIFY() | OPEN(\"id\")".to_owned(),
            format!("SCHEMA: [read,add,edit] allow {sel}, <kind>.add, <kind>.edit(id=ref,...). *=required. money=major units; id/*_id=ref; task=reminder; split={{category_id=ref, amount=money, flow=in|out, ?memo=text}}."),
            "KINDS:".to_owned(),
        ];
        let mut ordinary = BTreeSet::new();
        for kind in kinds() {
            let add = kind
                .add
                .is_some_and(|a| self.action(&a.op).is_some() && ordinary.insert(a.op.as_str()));
            let edit = kind
                .edit
                .is_some_and(|a| self.action(&a.op).is_some() && ordinary.insert(a.op.as_str()));
            if kind.table.is_some() || add || edit {
                let gloss = if matches!(kind.id, "txn" | "touch" | "task" | "container") {
                    kind.add
                        .and_then(|a| self.action(&a.op))
                        .map(|card| card.gloss.as_str())
                } else {
                    None
                };
                lines.push(render_kind(kind, add, edit, gloss));
            }
        }
        let mut destructive_ops = Vec::new();
        let mut lifecycle_ops = Vec::new();
        let mut domain_ops = Vec::new();
        for card in &self.actions {
            if ordinary.contains(card.op.as_str()) {
                continue;
            }
            let rendered = render_explicit_op(card);
            if card.destructive {
                destructive_ops.push(rendered);
            } else if card.op.starts_with("entity.")
                || card.op.starts_with("flag.")
                || card.op.starts_with("tag.")
                || matches!(
                    card.op.as_str(),
                    "event.cancel" | "task.complete" | "task.reopen" | "task.cancel"
                )
            {
                lifecycle_ops.push(rendered);
            } else {
                domain_ops.push(rendered);
            }
        }
        lines.push("OPS:".to_owned());
        if !destructive_ops.is_empty() {
            lines.push("DESTRUCTIVE (irreversible):".to_owned());
            lines.extend(destructive_ops);
        }
        if !lifecycle_ops.is_empty() {
            lines.push("LIFECYCLE:".to_owned());
            lines.extend(lifecycle_ops);
        }
        if !domain_ops.is_empty() {
            lines.push("DOMAIN OPS:".to_owned());
            lines.extend(domain_ops);
        }
        lines.push("GUIDES (OPEN(\"<id>\")):".to_owned());
        for guide in &self.guides {
            lines.push(format!("{} // {}", guide.id, guide.gloss));
        }
        lines.extend([
            "EXAMPLES:".to_owned(),
            format!(
                "\"groceries last month\" -> {}",
                centraid_domain::chat_dialect::select_where(
                    "sum(amount)",
                    "txn",
                    "flow = 'out' AND about('groceries') AND during('last month')",
                )
            ),
            "\"paid 42 at cafe\" -> do(txn.add(title='Cafe', amount=42, flow=out))".to_owned(),
            "\"18% of 2450\" -> EVAL 18% * 2450".to_owned(),
            "\"card pin\" -> OPEN(\"locker.wall\")".to_owned(),
            "\"delete it\" (no focus) -> CLARIFY()".to_owned(),
            "<|im_end|>".to_owned(),
        ]);
        lines.join("\n")
    }
}

fn render_explicit_op(card: &ActionCard) -> String {
    let fields: Vec<_> = card
        .fields
        .iter()
        .map(|f| render_field(&f.name, &f.field_type, f.required))
        .collect();
    let mut line = format!("{}({})", card.op, fields.join(","));
    if let ArgumentRule::AtLeastOne(keys) = argument_rule(&card.op) {
        line.push_str(" needs ");
        line.push_str(&keys.join(" or "));
    }
    if matches!(
        card.op.as_str(),
        "entity.move" | "entity.trash" | "entity.purge" | "note.append"
    ) {
        line.push_str(" // ");
        line.push_str(&card.gloss);
    }
    line
}

fn format_cap_label(tags: &str, all_caps: &str) -> String {
    if all_caps.len() > 1 && tags == all_caps {
        return "all".to_owned();
    }
    let mut names = Vec::with_capacity(tags.len());
    for ch in tags.chars() {
        names.push(match ch {
            'R' => "read",
            'A' => "add",
            'E' => "edit",
            _ => continue,
        });
    }
    names.join("+")
}

fn render_kind(kind: &KindSchema, add: bool, edit: bool, gloss: Option<&str>) -> String {
    let mut cap_tags = String::new();
    let mut cap_names = Vec::new();
    if kind.table.is_some() {
        cap_tags.push('R');
        cap_names.push("read");
    }
    if add {
        cap_tags.push('A');
        cap_names.push("add");
    }
    if edit {
        cap_tags.push('E');
        cap_names.push("edit");
    }
    let mut line = format!("{} [{}]", kind.id, cap_names.join(","));
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for field in kind.fields() {
        if field.name == "id" {
            continue;
        }
        let mut types: Vec<(String, FieldType, &[&str])> = Vec::new();
        if let Some(c) = field.read {
            let targets = match c.ty {
                ColType::LinkRef(targets) if field.name == "parent_id" => targets,
                _ => &[][..],
            };
            types.push(("R".to_owned(), FieldType::from(c.ty), targets));
        }
        for (tag, slot) in [
            ('A', field.add.filter(|_| add)),
            ('E', field.edit.filter(|_| edit)),
        ] {
            if let Some(slot) = slot {
                let ty = FieldType::from(slot.ty);
                let targets = if matches!(field.name, "parent_id" | "section_id") {
                    centraid_domain::action::reference(kind.id, field.name)
                        .map_or(&[][..], |reference| reference.targets)
                } else {
                    &[][..]
                };
                if let Some((tags, _, _)) = types
                    .iter_mut()
                    .find(|(_, t, kinds)| *t == ty && *kinds == targets)
                {
                    tags.push(tag);
                } else {
                    types.push((tag.to_string(), ty, targets));
                }
            }
        }
        for (tags, ty, targets) in types {
            let required = tags.contains('A') && field.required_on_add();
            let mut slot = render_field(field.name, &ty, required);
            if !targets.is_empty() {
                slot.push_str(&format!(":ref[{}]", targets.join("|")));
            }
            if ty == FieldType::Number
                && let Some(unit) = field
                    .read
                    .and_then(|c| c.unit)
                    .or_else(|| field.add.and_then(|c| c.unit))
                    .or_else(|| field.edit.and_then(|c| c.unit))
                && !field.name.ends_with(&format!("_{unit}"))
            {
                slot.push_str(&format!("[{unit}]"));
            }
            if let Some((_, fields)) = groups.iter_mut().find(|(key, _)| *key == tags) {
                fields.push(slot);
            } else {
                groups.push((tags, vec![slot]));
            }
        }
    }
    for (tags, names) in groups {
        line.push(' ');
        line.push_str(&format_cap_label(&tags, &cap_tags));
        line.push(':');
        line.push_str(&names.join(","));
    }
    if kind.id == "measurement" {
        line.push_str(" (weight_kg takes at, daily figures take day. Use ORDER BY day DESC LIMIT 1 for latest. No sum for kg or bpm.)");
    }
    match kind.table.as_ref().map(|t| &t.scope) {
        Some(ReadScope::Search(_)) => line.push_str(
            " (Search by about('text') or ref('name'), optionally AND kind = 'note'. Use during(t) alone for a summary.)",
        ),
        Some(ReadScope::TxnRules) => line.push_str(" (Money rules with a category only.)"),
        _ => {}
    }
    if add
        && let Some(action) = kind.add
        && let ArgumentRule::Standalone(key) = argument_rule(&action.op)
    {
        line.push_str(&format!(" (add allows {key} alone)"));
    }
    if let Some(gloss) = gloss {
        line.push_str(" // ");
        line.push_str(gloss);
    }
    line
}

fn render_field(name: &str, ty: &FieldType, required: bool) -> String {
    let mut field = if required {
        format!("*{name}")
    } else {
        name.to_owned()
    };
    let suffix = match ty {
        FieldType::Text => "",
        FieldType::Date => ":date",
        FieldType::Money => ":money",
        FieldType::Number => ":num",
        FieldType::Bool => ":bool",
        FieldType::EntityRef if name == "id" || name.ends_with("_id") => "",
        FieldType::EntityRef => ":ref",
        FieldType::TextList(_) => ":list",
        FieldType::RefList(_) => ":[ref]",
        FieldType::Splits(_) => ":[split]",
        FieldType::Set => ":set",
        FieldType::Phone => ":phone",
        FieldType::Email => ":email",
        FieldType::ContactValue => ":contact",
        FieldType::Enum(values) => return format!("{field}[{}]", values.join("|")),
    };
    field.push_str(suffix);
    field
}

pub fn validate_arguments(card: &ActionCard, names: &BTreeSet<&str>) -> Result<(), String> {
    let rule = argument_rule(&card.op);
    if let ArgumentRule::Standalone(key) = rule
        && names.len() == 1
        && names.contains(key)
    {
        return Ok(());
    }
    for field in card.fields.iter().filter(|f| f.required) {
        if !names.contains(field.name.as_str()) {
            return Err(format!(
                "missing required field `{}` on `{}`",
                field.name, card.op
            ));
        }
    }
    if let ArgumentRule::AtLeastOne(keys) = rule
        && !keys.iter().any(|key| names.contains(*key))
    {
        return Err(format!("missing {} on `{}`", keys.join(" or "), card.op));
    }
    Ok(())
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
            | "txn.categorize"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use centraid_domain::chat::KINDS;

    #[test]
    fn schema_covers_every_non_locker_kind_and_field() {
        let schema = AssistSchema::compiled();
        for kind in KINDS {
            if kind.id == "locker_item" {
                assert!(schema.table("locker_item").is_none());
                assert!(schema.table("locker_items").is_none());
                continue;
            }
            let table = schema
                .table(kind.id)
                .unwrap_or_else(|| panic!("missing table {}", kind.id));
            assert_eq!(table.name, kind.id);
            assert!(schema.table(&kind.plural.replace(' ', "_")).is_none());
            for field in kind.fields {
                let col = table
                    .columns
                    .iter()
                    .find(|col| col.name == field.name)
                    .unwrap();
                assert_eq!(col.unit, field.unit);
                if let ColType::Enum(values) = col.ty {
                    assert_eq!(values, field.values);
                }
            }
            if let Some((d, _)) = kind.date {
                assert_eq!(table.primary_date.as_deref(), Some(d));
            }
        }
        assert!(schema.table("vault").is_some());
        assert!(schema.action("note.append").is_some());
        assert!(schema.action("reminder.remove").is_none());
        let meas_log = schema.action("measurement.add").unwrap();
        assert_eq!(meas_log.app, "health");
        assert_eq!(
            meas_log
                .fields
                .iter()
                .map(|f| (f.name.as_str(), f.required))
                .collect::<Vec<_>>(),
            [
                ("metric", true),
                ("value", true),
                ("day", false),
                ("at", false)
            ]
        );
        assert_eq!(
            meas_log.fields[0].field_type,
            FieldType::Enum(
                centraid_domain::chat::CHAT_HEALTH_METRICS
                    .map(str::to_owned)
                    .to_vec()
            )
        );
        assert!(schema.action("measurement.edit").is_none());
        let note_edit = schema.action("note.edit").unwrap();
        assert!(!note_edit.fields.iter().any(|f| f.name == "body"));
        let df = schema.table("measurement").unwrap();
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
        assert!(
            meas_log
                .fields
                .iter()
                .any(|f| f.name == "metric" && f.required)
        );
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
        for stripped in ["action_json", "scope", "enabled", "min_minor", "max_minor"] {
            assert!(!rule_add.fields.iter().any(|f| f.name == stripped));
        }
        assert!(
            schema
                .table("budget")
                .unwrap()
                .columns
                .iter()
                .any(|c| c.name == "remaining")
        );
        assert!(
            schema
                .table("budget")
                .unwrap()
                .columns
                .iter()
                .any(|c| c.name == "spent")
        );
        assert!(
            schema
                .table("account")
                .unwrap()
                .columns
                .iter()
                .any(|c| c.name == "balance")
        );
        assert!(
            schema
                .table("person")
                .unwrap()
                .columns
                .iter()
                .any(|c| c.name == "birthday")
        );
        assert!(
            schema
                .table("person")
                .unwrap()
                .columns
                .iter()
                .any(|c| c.name == "org")
        );
        assert!(
            schema
                .table("note")
                .unwrap()
                .columns
                .iter()
                .any(|c| c.name == "journal_on")
        );
        assert!(
            schema
                .table("document")
                .unwrap()
                .columns
                .iter()
                .any(|c| c.name == "expires_on")
        );
        assert!(
            schema
                .table("event")
                .unwrap()
                .columns
                .iter()
                .any(|c| c.name == "ends")
        );
        assert!(
            schema
                .table("event")
                .unwrap()
                .columns
                .iter()
                .any(|c| c.name == "repeating")
        );
        assert!(
            schema
                .table("task")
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
                    "task", "note", "document", "photo", "person", "txn", "account",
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
        assert_eq!(schema.actions.len(), 62);
        for op in [
            "account.edit",
            "budget.set",
            "photo.edit",
            "checkpoint.add",
            "rule.add",
            "rule.edit",
            "rule.delete",
            "txn.unlink_transfer",
            "album.set_cover",
            "entity.purge",
            "event.respond",
            "place.merge",
            "measurement.clear",
        ] {
            assert!(schema.action(op).is_some(), "missing {op}");
        }
        for op in [
            "account.set_opening",
            "budget.set_carry",
            "photo.set_place",
            "entity.retitle",
            "container.edit",
            "container.move",
            "container.style",
            "alert.snooze",
            "reminder.add",
            "reminder.remove",
            "person.move",
        ] {
            assert!(schema.action(op).is_none(), "unexpected {op}");
        }

        for (op, name, ty) in [
            ("account.edit", "opening", FieldType::Money),
            ("account.edit", "opening_on", FieldType::Date),
            ("account.edit", "opening_owed", FieldType::Bool),
            ("budget.set", "amount", FieldType::Money),
            ("budget.set", "carry", FieldType::Bool),
            ("photo.edit", "place_id", FieldType::EntityRef),
        ] {
            let action = schema.action(op).unwrap();
            assert!(
                action
                    .fields
                    .iter()
                    .any(|f| f.name == name && f.field_type == ty && !f.required),
                "{op}.{name}"
            );
            assert!(!action.fields.iter().any(|f| f.name.ends_with("_minor")));
        }

        let checkpoint = schema.action("checkpoint.add").unwrap();
        assert!(
            checkpoint
                .fields
                .iter()
                .any(|f| f.name == "balance" && f.field_type == FieldType::Money && f.required)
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
            BTreeSet::from(["match_mode", "match_text", "category_id"])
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
                "match_mode",
                "match_text",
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

    #[test]
    fn model_writes_and_reads_share_the_domain_field_sets() {
        let schema = AssistSchema::compiled();
        let manifest = crate::manifest::compiled_manifest();
        assert_eq!(schema.actions, manifest.actions);
        assert_eq!(schema.actions.len(), centraid_domain::chat::writes().len());
        for card in &schema.actions {
            let fields = centraid_domain::chat::write_fields(&card.op);
            assert_eq!(fields.len(), card.fields.len(), "{}", card.op);
            for (field, slot) in fields.iter().zip(&card.fields) {
                assert_eq!(field.name, slot.name);
                assert_eq!(field.required, slot.required);
                assert_eq!(FieldType::from(field.ty), slot.field_type);
            }
        }
        for card in &manifest.reads {
            let table = schema.table(&card.kind).unwrap();
            assert_eq!(table.columns.len(), card.fields.len());
            for (column, slot) in table.columns.iter().zip(&card.fields) {
                assert_eq!(column.name, slot.name);
                assert_eq!(FieldType::from(column.ty), slot.field_type);
            }
        }
    }

    #[test]
    fn compact_prompt_declares_each_kind_once_and_keeps_explicit_operations() {
        let schema = AssistSchema::compiled();
        let prefix = schema.render_static_prefix();
        assert!(prefix.contains("<kind>.add"));
        assert!(prefix.contains("<kind>.edit(id="));
        assert!(prefix.contains("Use during(t) alone for a summary."));
        assert!(prefix.contains("Money rules with a category only."));
        let (_, body) = prefix.split_once("\nKINDS:\n").unwrap();
        let (kinds_sec, rest) = body.split_once("\nOPS:\n").unwrap();
        let (ops_sec, rest) = rest.split_once("\nGUIDES (OPEN(\"<id>\")):\n").unwrap();
        let (guides_sec, _) = rest.split_once("\nEXAMPLES:\n").unwrap();
        let (destructive_sec, non_destructive_sec) = ops_sec.split_once("\nLIFECYCLE:\n").unwrap();
        assert!(destructive_sec.contains("entity.purge("));
        assert!(!destructive_sec.contains("entity.trash("));
        assert!(non_destructive_sec.contains("entity.trash("));
        for kind in kinds() {
            let gloss = if matches!(kind.id, "txn" | "touch" | "task" | "container") {
                kind.add
                    .and_then(|a| schema.action(&a.op))
                    .map(|card| card.gloss.as_str())
            } else {
                None
            };
            let signature = render_kind(kind, kind.add.is_some(), kind.edit.is_some(), gloss);
            assert_eq!(
                kinds_sec.lines().filter(|s| *s == signature).count(),
                1,
                "{}",
                kind.id
            );
            for action in [kind.add, kind.edit].into_iter().flatten() {
                assert!(!kinds_sec.contains(&format!("{}(", action.op)));
                assert!(!ops_sec.contains(&format!("{}(", action.op)));
            }
        }
        let document = kinds().iter().find(|k| k.id == "document").unwrap();
        assert_eq!(document.add.unwrap().op, "document.add");
        assert_eq!(document.edit.unwrap().op, "document.edit");
        let workout = kinds().iter().find(|k| k.id == "workout").unwrap();
        assert_eq!(workout.add.unwrap().op, "workout.add");
        assert_eq!(workout.edit.unwrap().op, "workout.edit");
        for op in [
            "budget.set",
            "entity.trash",
            "event.cancel",
            "note.append",
            "person.merge",
            "txn.split",
            "tag.add",
        ] {
            let matching: Vec<_> = ops_sec
                .lines()
                .filter_map(|line| line.split_once('('))
                .filter(|(name, _)| *name == op)
                .collect();
            assert_eq!(matching.len(), 1, "{op}");
            let action = schema.action(op).unwrap();
            let expected: Vec<_> = action
                .fields
                .iter()
                .map(|f| render_field(&f.name, &f.field_type, f.required))
                .collect();
            assert_eq!(
                matching[0].1.split_once(')').unwrap().0,
                expected.join(","),
                "{op}"
            );
        }
        assert!(prefix.contains("money=major units"));
        assert!(prefix.contains("priority:num[0-9]"));
        assert!(prefix.contains("flow[in|out]"));
        assert!(!prefix.contains("_minor"));
        assert!(prefix.contains("needs amount or carry"));
        assert!(prefix.contains("add allows due alone"));
        for guide in &schema.guides {
            assert!(guides_sec.contains(&format!("{} // {}", guide.id, guide.gloss)));
        }
        assert!(!prefix.contains("locker_item"));
    }

    #[test]
    fn shape_rules_require_a_budget_value_but_allow_a_standalone_due_date() {
        let schema = AssistSchema::compiled();
        let set = schema.action("budget.set").unwrap();
        for key in ["amount", "carry"] {
            assert!(
                validate_arguments(set, &BTreeSet::from(["category_id", "month", key])).is_ok()
            );
        }
        assert!(
            validate_arguments(set, &BTreeSet::from(["category_id", "month", "currency"])).is_err()
        );
        assert!(validate_arguments(set, &BTreeSet::from(["category_id", "amount"])).is_err());
        let add = schema.action("task.add").unwrap();
        assert!(validate_arguments(add, &BTreeSet::from(["due"])).is_ok());
        assert!(validate_arguments(add, &BTreeSet::from(["due", "priority"])).is_err());
    }
}
