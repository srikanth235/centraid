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
    pub fn from_catalog_unchecked(base_catalog: &CatalogManifest) -> Self {
        let tables = kinds()
            .iter()
            .filter_map(|kind| kind.table.clone())
            .collect();
        Self {
            tables,
            actions: base_catalog.actions.clone(),
            guides: base_catalog.guides.clone(),
        }
    }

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
        let vault_lookup =
            centraid_domain::chat_dialect::select_where("*", "vault", "about('...')");
        let mut lines = vec![
            "<|im_start|>system".to_owned(),
            "Map USER to one Centraid statement. Never invent fields, ops, ids, or values; if target/value is missing, plural, or unsupported, emit CLARIFY().".to_owned(),
            format!("READ: {}", centraid_domain::chat_dialect::READS_SYNTAX_GUIDE),
            "FILTER: during(t), [NOT] about('text'|@mN), [NOT] ref('name'|@mN|@rN|it), IS [NOT] NULL".to_owned(),
            format!("WRITE: {}", centraid_domain::chat_dialect::WRITES_SYNTAX_GUIDE),
            format!("CALC: {}", centraid_domain::chat_dialect::SCALAR_SYNTAX_GUIDE),
            "CONTROL: CLARIFY() | CHAT() | OPEN(\"id\") | MORE() | UNDO() | CANCEL()".to_owned(),
            "RULES:".to_owned(),
            "- Context: @mN=MATCHES (ignore unrelated), @rN=RESULTS, it=FOCUS. PENDING change -> updated do(...); drop -> CANCEL().".to_owned(),
            format!("- Cross-app lookup (no single kind named) -> {vault_lookup}."),
            "- Money: major units; spend: flow='out', income: flow='in'; excludes transfers unless transfer=true; filter with about('...').".to_owned(),
            "- Secrets (password, PIN, CVV, expiry, 2FA, passkey) -> OPEN(\"locker.wall\").".to_owned(),
            "- Chat, drafting, greetings, trivia -> CHAT().".to_owned(),
            "- Delete: reversible -> entity.trash; permanent -> entity.purge; cancel event -> event.cancel.".to_owned(),
            format!("SCHEMA: [R,A,E] = {sel}, <kind>.add, <kind>.edit(id=ref,...). *=required on add; bare fields apply to all capabilities of that kind; id/*_id=ref; task=reminder; split={{category_id=ref,amount=money,flow=in|out,?memo}}."),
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
                let gloss = (kind.id == "touch").then_some("past catch-up/call");
                lines.push(render_kind(kind, add, edit, gloss));
            }
        }
        let mut destructive_cards = Vec::new();
        let mut lifecycle_cards = Vec::new();
        let mut domain_cards = Vec::new();
        for card in &self.actions {
            if ordinary.contains(card.op.as_str()) {
                continue;
            }
            if card.destructive {
                destructive_cards.push(card);
            } else if card.op.starts_with("entity.")
                || card.op.starts_with("flag.")
                || card.op.starts_with("tag.")
                || matches!(
                    card.op.as_str(),
                    "event.cancel" | "task.complete" | "task.reopen" | "task.cancel"
                )
            {
                lifecycle_cards.push(card);
            } else {
                domain_cards.push(card);
            }
        }
        lines.push("OPS:".to_owned());
        if !destructive_cards.is_empty() {
            lines.push("DESTRUCTIVE (irreversible):".to_owned());
            lines.extend(group_explicit_ops(&destructive_cards));
        }
        if !lifecycle_cards.is_empty() {
            lines.push("LIFECYCLE:".to_owned());
            lines.extend(group_explicit_ops(&lifecycle_cards));
        }
        if !domain_cards.is_empty() {
            lines.push("DOMAIN OPS:".to_owned());
            lines.extend(group_explicit_ops(&domain_cards));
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
            format!(
                "\"anything on Goa?\" -> {}",
                centraid_domain::chat_dialect::select_where("*", "vault", "about('Goa')")
            ),
            "\"paid 42 at cafe\" -> do(txn.add(title='Cafe', amount=42, flow=out))".to_owned(),
            "\"move @m1 to 5pm\" -> do(event.edit(id=ref(@m1), starts=at('today 17:00')))"
                .to_owned(),
            "\"18% of 2450\" -> EVAL 18% * 2450".to_owned(),
            "\"card pin\" -> OPEN(\"locker.wall\")".to_owned(),
            "\"trash that\" (no focus or plural results) -> CLARIFY()".to_owned(),
            "<|im_end|>".to_owned(),
        ]);
        lines.join("\n")
    }
}

fn render_op_field(op: &str, f: &crate::manifest::FieldCard) -> String {
    if op == "measurement.clear" && f.name == "metric" {
        return if f.required {
            "*metric[daily]".to_owned()
        } else {
            "metric[daily]".to_owned()
        };
    }
    render_field(&f.name, &f.field_type, f.required)
}

fn group_explicit_ops(cards: &[&ActionCard]) -> Vec<String> {
    let mut groups: Vec<(String, String, Option<&str>, Vec<&str>)> = Vec::new();
    for card in cards {
        let fields: Vec<_> = card
            .fields
            .iter()
            .map(|f| render_op_field(&card.op, f))
            .collect();
        let sig = fields.join(",");
        let suffix = if let ArgumentRule::AtLeastOne(keys) = argument_rule(&card.op) {
            format!(" needs {}", keys.join(" or "))
        } else {
            String::new()
        };
        let gloss = match card.op.as_str() {
            "entity.move" => Some(card.gloss.as_str()),
            "note.append" | "note.remove_item" | "note.toggle_item" => {
                Some("edit note or checklist items")
            }
            _ => None,
        };
        if let Some((_, _, _, names)) = groups
            .iter_mut()
            .find(|(s, sfx, g, _)| *s == sig && *sfx == suffix && *g == gloss)
        {
            names.push(card.op.as_str());
        } else {
            groups.push((sig, suffix, gloss, vec![card.op.as_str()]));
        }
    }
    groups
        .into_iter()
        .map(|(sig, suffix, gloss, names)| {
            let mut line = format!("{}({sig}){suffix}", names.join("|"));
            if let Some(g) = gloss {
                line.push_str(" // ");
                line.push_str(g);
            }
            line
        })
        .collect()
}

fn render_kind(kind: &KindSchema, add: bool, edit: bool, gloss: Option<&str>) -> String {
    let mut cap_tags = String::new();
    let mut cap_names = Vec::new();
    if kind.table.is_some() {
        cap_tags.push('R');
        cap_names.push("R");
    }
    if add {
        cap_tags.push('A');
        cap_names.push("A");
    }
    if edit {
        cap_tags.push('E');
        cap_names.push("E");
    }
    let mut line = format!("{} [{}]", kind.id, cap_names.join(","));
    let mut groups: Vec<(String, Vec<String>)> = Vec::new();
    for field in kind.fields() {
        if field.name == "id" {
            continue;
        }
        let mut types: Vec<(String, FieldType)> = Vec::new();
        if let Some(c) = field.read {
            types.push(("R".to_owned(), FieldType::from(c.ty)));
        }
        for (tag, slot) in [
            ('A', field.add.filter(|_| add)),
            ('E', field.edit.filter(|_| edit)),
        ] {
            if let Some(slot) = slot {
                let ty = FieldType::from(slot.ty);
                if let Some((tags, _)) = types.iter_mut().find(|(_, t)| *t == ty) {
                    tags.push(tag);
                } else {
                    types.push((tag.to_string(), ty));
                }
            }
        }
        for (tags, ty) in types {
            let required = tags.contains('A') && field.required_on_add();
            let mut slot = render_field(field.name, &ty, required);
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
    groups.sort_by_key(|(tags, _)| *tags != cap_tags);
    for (tags, names) in groups {
        line.push(' ');
        if tags != cap_tags {
            line.push_str(&tags);
            line.push(':');
        }
        line.push_str(&names.join(","));
    }
    if kind.id == "measurement" {
        line.push_str(
            " (weight_kg uses at, daily uses day; latest: ORDER BY day DESC LIMIT 1; no sum on kg/bpm)",
        );
    }
    match kind.table.as_ref().map(|t| &t.scope) {
        Some(ReadScope::Search(_)) => {
            line.push_str(
                " (about('text')|ref('name') [+ kind='note']; during(t) alone summarizes)",
            );
        }
        Some(ReadScope::TxnRules) => line.push_str(" (money category rules)"),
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
        assert!(prefix.contains("during(t) alone summarizes"));
        assert!(prefix.contains("money category rules"));
        assert!(prefix.contains("@rN=RESULTS"));
        assert!(prefix.contains("it=FOCUS"));
        assert!(prefix.contains("PENDING"));
        assert!(prefix.contains("event.edit(id=ref(@m1)"));
        let (_, body) = prefix.split_once("\nKINDS:\n").unwrap();
        let (kinds_sec, rest) = body.split_once("\nOPS:\n").unwrap();
        let (ops_sec, rest) = rest.split_once("\nGUIDES (OPEN(\"<id>\")):\n").unwrap();
        let (guides_sec, _) = rest.split_once("\nEXAMPLES:\n").unwrap();
        let (destructive_sec, non_destructive_sec) = ops_sec.split_once("\nLIFECYCLE:\n").unwrap();
        let has_op = |sec: &str, target: &str| {
            sec.lines()
                .filter_map(|line| line.split_once('('))
                .any(|(names, _)| names.split('|').any(|n| n == target))
        };
        assert!(has_op(destructive_sec, "entity.purge"));
        assert!(!has_op(destructive_sec, "entity.trash"));
        assert!(has_op(non_destructive_sec, "entity.trash"));
        for kind in kinds() {
            let gloss = (kind.id == "touch").then_some("past catch-up/call");
            let signature = render_kind(kind, kind.add.is_some(), kind.edit.is_some(), gloss);
            assert_eq!(
                kinds_sec.lines().filter(|s| *s == signature).count(),
                1,
                "{}",
                kind.id
            );
            for action in [kind.add, kind.edit].into_iter().flatten() {
                assert!(!kinds_sec.contains(&format!("{}(", action.op)));
                assert!(!has_op(ops_sec, &action.op));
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
            "measurement.clear",
            "note.append",
            "person.merge",
            "txn.split",
            "tag.add",
        ] {
            let matching: Vec<_> = ops_sec
                .lines()
                .filter_map(|line| line.split_once('('))
                .filter(|(names, _)| names.split('|').any(|n| n == op))
                .collect();
            assert_eq!(matching.len(), 1, "{op}");
            let action = schema.action(op).unwrap();
            let expected: Vec<_> = action
                .fields
                .iter()
                .map(|f| render_op_field(op, f))
                .collect();
            assert_eq!(
                matching[0].1.split_once(')').unwrap().0,
                expected.join(","),
                "{op}"
            );
        }
        assert!(prefix.contains("Money: major units"));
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
