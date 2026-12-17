use std::collections::{BTreeMap, BTreeSet};

use crate::ground::{GroundedTurn, ValueKind};
use crate::manifest::{ActionCard, CatalogManifest, FieldCard, FieldType, ReadCard};
use crate::state::SessionState;

struct EnumPool {
    index: BTreeMap<Vec<String>, String>,
    defs: Vec<String>,
}

impl EnumPool {
    fn new() -> Self {
        Self {
            index: BTreeMap::new(),
            defs: Vec::new(),
        }
    }

    fn rule_for(&mut self, values: &[String]) -> Option<String> {
        if values.is_empty() {
            return None;
        }
        if let Some(name) = self.index.get(values) {
            return Some(name.clone());
        }
        let name = format!("enum-{}", self.defs.len());
        self.defs
            .push(format!("{name} ::= {}", alt_literals(values)));
        self.index.insert(values.to_vec(), name.clone());
        Some(name)
    }
}

#[must_use]
pub fn compile_provenance_gbnf_with_state(
    grounded: &GroundedTurn,
    catalog: &CatalogManifest,
    state: &SessionState,
) -> String {
    let handles = LiveHandles::collect(grounded, state);
    let mut rules = Vec::new();
    let mut root_alts = Vec::new();
    let mut enums = EnumPool::new();

    let candidate_actions = select_actions(catalog, state);
    let candidate_reads = select_reads(catalog);
    let has_find = !candidate_reads.is_empty();
    let mut find_by_kind = BTreeMap::new();
    let mut typed_refs: BTreeMap<(String, usize), Vec<String>> = BTreeMap::new();

    if has_find {
        let mut find_alts = Vec::new();
        for (idx, card) in candidate_reads.iter().enumerate() {
            let rname = format!("find-op-{idx}");
            find_by_kind.insert(card.kind.clone(), rname.clone());
            find_alts.push(rname);
        }
        let mut refs = RefRegistry {
            find_by_kind: &find_by_kind,
            typed_refs: &mut typed_refs,
        };
        for (idx, card) in candidate_reads.iter().enumerate() {
            let rname = format!("find-op-{idx}");
            rules.push(build_find_rule(
                &rname, card, &handles, &mut enums, &mut refs,
            ));
        }
        rules.push(format!("find-expr ::= {}", find_alts.join(" | ")));
        root_alts.push("find-expr");
    }

    if !candidate_actions.is_empty() {
        let pending_ops: BTreeSet<&str> = state
            .pending_calls()
            .into_iter()
            .flatten()
            .map(|c| c.op.as_str())
            .collect();
        let mut step1_alts = Vec::new();
        let mut step2_alts = Vec::new();
        let mut step3_alts = Vec::new();
        let mut refs = RefRegistry {
            find_by_kind: &find_by_kind,
            typed_refs: &mut typed_refs,
        };

        for (idx, card) in candidate_actions.iter().enumerate() {
            let op_allow_find = has_find && supports_bulk_find(&card.op);
            let has_entity_ref = card
                .fields
                .iter()
                .any(|f| matches!(f.field_type, FieldType::EntityRef));
            let allow_step1 = step1_child_entities_available(card, &handles, op_allow_find)
                || pending_ops.contains(card.op.as_str());

            if has_entity_ref {
                if allow_step1 {
                    let r1 = format!("do-s1-{idx}");
                    rules.push(build_action_rule(
                        &r1,
                        card,
                        &handles,
                        0,
                        op_allow_find,
                        &mut enums,
                        &mut refs,
                    ));
                    step1_alts.push(r1);
                }
                let r2 = format!("do-s2-{idx}");
                let r3 = format!("do-s3-{idx}");
                rules.push(build_action_rule(
                    &r2,
                    card,
                    &handles,
                    1,
                    op_allow_find,
                    &mut enums,
                    &mut refs,
                ));
                rules.push(build_action_rule(
                    &r3,
                    card,
                    &handles,
                    2,
                    op_allow_find,
                    &mut enums,
                    &mut refs,
                ));
                step2_alts.push(r2);
                step3_alts.push(r3);
            } else {
                let r_shared = format!("do-op-{idx}");
                rules.push(build_action_rule(
                    &r_shared,
                    card,
                    &handles,
                    0,
                    op_allow_find,
                    &mut enums,
                    &mut refs,
                ));
                if allow_step1 {
                    step1_alts.push(r_shared.clone());
                }
                step2_alts.push(r_shared.clone());
                step3_alts.push(r_shared);
            }
        }

        if !step1_alts.is_empty() {
            rules.push(format!("do-step-1 ::= {}", step1_alts.join(" | ")));
            rules.push(format!("do-step-2 ::= {}", step2_alts.join(" | ")));
            rules.push(format!("do-step-3 ::= {}", step3_alts.join(" | ")));
            rules.push(
                "do-call ::= \"do(\" do-step-1 (\", \" do-step-2 (\", \" do-step-3)?)? \")\""
                    .to_owned(),
            );
            root_alts.push("do-call");
        }
    }

    if !handles.sets.is_empty() {
        rules.push("more-call ::= \"more(\" set-handle \")\"".to_owned());
        root_alts.push("more-call");
    }

    if has_find || !handles.sets.is_empty() {
        let mut calc_srcs = Vec::new();
        if has_find {
            calc_srcs.push("find-expr");
        }
        if !handles.sets.is_empty() {
            calc_srcs.push("set-handle");
        }
        rules.push(format!("calc-src ::= {}", calc_srcs.join(" | ")));

        let numeric_fields_for = |card: &ReadCard| -> Vec<String> {
            card.fields
                .iter()
                .filter(|f| {
                    matches!(f.field_type, FieldType::Number | FieldType::Money)
                        && f.name != "limit"
                })
                .map(|f| f.name.clone())
                .collect()
        };

        let mut num_src_alts = Vec::new();
        let mut num_fields = BTreeSet::new();
        for (idx, card) in candidate_reads.iter().enumerate() {
            let fields = numeric_fields_for(card);
            if !fields.is_empty() {
                num_src_alts.push(format!("find-op-{idx}"));
                num_fields.extend(fields);
            }
        }
        let mut num_sets = Vec::new();
        for ws in &state.working_sets {
            if handles.sets.contains(&ws.handle)
                && let Some(card) = catalog.read(&ws.kind)
            {
                let fields = numeric_fields_for(card);
                if !fields.is_empty() {
                    num_sets.push(ws.handle.clone());
                    num_fields.extend(fields);
                }
            }
        }
        if !num_sets.is_empty() {
            rules.push(format!("calc-num-set ::= {}", alt_literals(&num_sets)));
            num_src_alts.push("calc-num-set".to_owned());
        }
        if !num_src_alts.is_empty() && !num_fields.is_empty() {
            let field_list: Vec<String> = num_fields.into_iter().collect();
            rules.push(format!("calc-num-src ::= {}", num_src_alts.join(" | ")));
            rules.push(format!("calc-num-field ::= {}", alt_literals(&field_list)));
            rules.push(
                "calc-call ::= \"calc(\" calc-num-src \", \" (\"sum\" | \"avg\" | \"max\" | \"min\") \", \" calc-num-field \")\" | \"calc(\" calc-src \", count)\""
                    .to_owned(),
            );
        } else {
            rules.push("calc-call ::= \"calc(\" calc-src \", count)\"".to_owned());
        }
        root_alts.push("calc-call");
    }

    let guide_alts: Vec<_> = catalog
        .guides
        .iter()
        .map(|g| format!("\"open(\\\"{}\\\")\"", gbnf_escape(&g.id)))
        .collect();
    if !guide_alts.is_empty() {
        root_alts.push("open-call");
        rules.push(format!("open-call ::= {}", guide_alts.join(" | ")));
    }

    if !state.last_undo_calls.is_empty() {
        rules.push("undo-call ::= \"undo()\"".to_owned());
        root_alts.push("undo-call");
    }

    if state.pending_proposal.is_some() {
        rules.push("cancel-call ::= \"cancel()\"".to_owned());
        root_alts.push("cancel-call");
    }

    if !handles.numbers.is_empty() || !handles.money.is_empty() {
        let mut op_alts = Vec::new();
        if !handles.numbers.is_empty() {
            op_alts.push("number-handle");
        }
        if !handles.money.is_empty() {
            op_alts.push("money-handle");
        }
        rules.push(format!("math-operand ::= {}", op_alts.join(" | ")));
        rules.push("math-op ::= \" + \" | \" - \" | \" * \" | \" / \"".to_owned());
        rules.push(
            "math-term ::= math-operand | \"(\" math-operand (math-op math-operand)+ \")\""
                .to_owned(),
        );
        rules.push("math-call ::= \"math(\" math-term (math-op math-term)* \")\"".to_owned());
        root_alts.push("math-call");
    }

    root_alts.push("chat-call");
    let mut chat_ctx = Vec::new();
    chat_ctx.extend(handles.sets.iter().cloned());
    chat_ctx.extend(handles.entities.iter().map(|(h, _)| h.clone()));
    let mut chat_arg_alts = Vec::new();
    if !chat_ctx.is_empty() {
        rules.push(format!("chat-ctx ::= {}", alt_literals(&chat_ctx)));
        chat_arg_alts.push("chat-ctx");
    }
    if has_find {
        chat_arg_alts.push("find-expr");
    }
    if chat_arg_alts.is_empty() {
        rules.push("chat-call ::= \"chat()\"".to_owned());
    } else {
        rules.push(format!(
            "chat-call ::= \"chat(\" ({})? \")\"",
            chat_arg_alts.join(" | ")
        ));
    }

    rules.extend(enums.defs);

    if !handles.money.is_empty() {
        rules.push(format!("money-handle ::= {}", alt_literals(&handles.money)));
    }
    if !handles.numbers.is_empty() {
        rules.push(format!(
            "number-handle ::= {}",
            alt_literals(&handles.numbers)
        ));
    }
    if !handles.dates.is_empty() {
        rules.push(format!("date-handle ::= {}", alt_literals(&handles.dates)));
        if handles.dates.len() > 1 {
            rules.push(
                "date-handle-list ::= date-handle | \"[\" date-handle (\",\" \" \"? date-handle)* \"]\""
                    .to_owned(),
            );
        }
    }
    if !handles.phones.is_empty() {
        rules.push(format!(
            "phone-handle ::= {}",
            alt_literals(&handles.phones)
        ));
    }
    if !handles.emails.is_empty() {
        rules.push(format!(
            "email-handle ::= {}",
            alt_literals(&handles.emails)
        ));
    }
    if !handles.sets.is_empty() {
        rules.push(format!("set-handle ::= {}", alt_literals(&handles.sets)));
    }

    for step in 0..=2usize {
        let refs = handles.entity_atoms(step);
        if !refs.is_empty() {
            let atom_rule = format!("entity-atom-{step}");
            rules.push(format!("{atom_rule} ::= {}", alt_literals(&refs)));
            let list_rule = format!("entity-ref-{step}");
            rules.push(format!(
                "{list_rule} ::= {atom_rule} | \"[\" {atom_rule} (\",\" \" \"? {atom_rule})* \"]\""
            ));
        }
    }

    for ((tag, step), refs) in typed_refs {
        if !refs.is_empty() {
            let atom_rule = format!("entity-atom-{tag}-{step}");
            rules.push(format!("{atom_rule} ::= {}", alt_literals(&refs)));
            let list_rule = format!("entity-ref-{tag}-{step}");
            rules.push(format!(
                "{list_rule} ::= {atom_rule} | \"[\" {atom_rule} (\",\" \" \"? {atom_rule})* \"]\""
            ));
        }
    }

    if !handles.sets.is_empty() || !handles.entities.is_empty() {
        let mut ex = Vec::new();
        ex.extend(handles.entities.iter().map(|(h, _)| h.clone()));
        ex.extend(handles.sets.iter().cloned());
        rules.push(format!("exclude-atom ::= {}", alt_literals(&ex)));
        rules.push(
            "exclude-val ::= exclude-atom | \"[\" exclude-atom (\",\" \" \"? exclude-atom)* \"]\""
                .to_owned(),
        );
    }

    if handles.has_reply {
        rules.push("text-val ::= \"@reply\" | quoted-str".to_owned());
    } else {
        rules.push("text-val ::= quoted-str".to_owned());
    }
    if handles.allow_recurrence {
        rules.push(
            "rrule-day ::= \"MO\" | \"TU\" | \"WE\" | \"TH\" | \"FR\" | \"SA\" | \"SU\"".to_owned(),
        );
        rules.push(
            "rrule-val ::= \"\\\"FREQ=\" (\"DAILY\" | \"WEEKLY\" | \"MONTHLY\" | \"YEARLY\") (\";\" (\"INTERVAL=\" [1-9] [0-9]* | \"BYDAY=\" rrule-day (\",\" rrule-day)* | \"COUNT=\" [1-9] [0-9]* | \"UNTIL=\" [0-9]+))* \"\\\"\""
                .to_owned(),
        );
    }
    rules.push("bool-val ::= \"true\" | \"false\"".to_owned());
    rules.push("quoted-str ::= \"\\\"\" [^\"\\\\\\n]* \"\\\"\"".to_owned());

    let mut out = format!("root ::= {}\n", root_alts.join(" | "));
    for rule in rules {
        out.push_str(&rule);
        out.push('\n');
    }
    out
}

struct RefRegistry<'a> {
    find_by_kind: &'a BTreeMap<String, String>,
    typed_refs: &'a mut BTreeMap<(String, usize), Vec<String>>,
}

struct LiveHandles {
    money: Vec<String>,
    numbers: Vec<String>,
    dates: Vec<String>,
    phones: Vec<String>,
    emails: Vec<String>,
    entities: Vec<(String, String)>,
    ambiguous: Vec<(String, Vec<String>)>,
    sets: Vec<String>,
    has_reply: bool,
    allow_recurrence: bool,
}

fn has_reply_reference(text: &str) -> bool {
    if text.trim().is_empty() {
        return true;
    }
    text.split(|c: char| !c.is_alphanumeric()).any(|raw| {
        matches!(
            raw.to_ascii_lowercase().as_str(),
            "that" | "this" | "it" | "reply" | "answer" | "summary" | "above" | "previous" | "last"
        )
    })
}

fn has_recurrence_cue(text: &str) -> bool {
    if text.trim().is_empty() {
        return true;
    }
    text.split(|c: char| !c.is_alphanumeric()).any(|raw| {
        matches!(
            raw.to_ascii_lowercase().as_str(),
            "every"
                | "daily"
                | "weekly"
                | "monthly"
                | "yearly"
                | "annually"
                | "biweekly"
                | "fortnightly"
                | "repeat"
                | "repeats"
                | "repeating"
                | "recurring"
                | "recurrence"
                | "weekdays"
                | "weekends"
                | "mondays"
                | "tuesdays"
                | "wednesdays"
                | "thursdays"
                | "fridays"
                | "saturdays"
                | "sundays"
                | "rrule"
        )
    })
}

impl LiveHandles {
    fn collect(grounded: &GroundedTurn, state: &SessionState) -> Self {
        let mut money = Vec::new();
        let mut numbers = Vec::new();
        let mut dates = Vec::new();
        let mut phones = Vec::new();
        let mut emails = Vec::new();

        for val in &grounded.values {
            match val.kind {
                ValueKind::Money => money.push(val.handle.clone()),
                ValueKind::Number => numbers.push(val.handle.clone()),
                ValueKind::Date => dates.push(val.handle.clone()),
                ValueKind::Phone => phones.push(val.handle.clone()),
                ValueKind::Email => emails.push(val.handle.clone()),
            }
        }
        if state.date_focus.is_some() && !dates.iter().any(|d| d == "@d0") {
            dates.push("@d0".to_owned());
        }
        let ambiguous_rows: BTreeSet<_> = grounded
            .ambiguous
            .iter()
            .flat_map(|group| group.candidates.iter().map(|row| row.handle.as_str()))
            .collect();
        let entities: Vec<(String, String)> = grounded
            .entities
            .iter()
            .filter(|e| !e.deleted && !ambiguous_rows.contains(e.handle.as_str()))
            .map(|e| (e.handle.clone(), e.kind.clone()))
            .collect();
        let ambiguous: Vec<(String, Vec<String>)> = grounded
            .ambiguous
            .iter()
            .map(|a| {
                let kinds = a
                    .candidates
                    .iter()
                    .filter(|c| !c.deleted)
                    .map(|c| c.kind.clone())
                    .collect();
                (a.handle.clone(), kinds)
            })
            .collect();
        let sets: Vec<String> = state
            .working_sets
            .iter()
            .map(|s| s.handle.clone())
            .collect();
        let pending_has_rule = state
            .pending_calls()
            .into_iter()
            .flatten()
            .any(|c| c.slots.contains_key("rule"));

        Self {
            money,
            numbers,
            dates,
            phones,
            emails,
            entities,
            ambiguous,
            sets,
            has_reply: state.last_reply.is_some() && has_reply_reference(&grounded.user_text),
            allow_recurrence: pending_has_rule || has_recurrence_cue(&grounded.user_text),
        }
    }

    fn entity_atoms(&self, step: usize) -> Vec<String> {
        let mut atoms = Vec::new();
        atoms.extend(self.entities.iter().map(|(h, _)| h.clone()));
        atoms.extend(self.ambiguous.iter().map(|(h, _)| h.clone()));
        if step >= 1 {
            atoms.push("$1".to_owned());
        }
        if step >= 2 {
            atoms.push("$2".to_owned());
        }
        atoms
    }

    fn entity_atoms_for_op(&self, op_or_kind: &str, field: &str, step: usize) -> Vec<String> {
        let mut atoms = Vec::new();
        for (h, e_kind) in &self.entities {
            if crate::ir::reference_accepts_op(op_or_kind, field, e_kind) {
                atoms.push(h.clone());
            }
        }
        for (h, c_kinds) in &self.ambiguous {
            if c_kinds.is_empty()
                || c_kinds
                    .iter()
                    .any(|k| crate::ir::reference_accepts_op(op_or_kind, field, k))
            {
                atoms.push(h.clone());
            }
        }
        if step >= 1 {
            atoms.push("$1".to_owned());
        }
        if step >= 2 {
            atoms.push("$2".to_owned());
        }
        atoms
    }
}

fn select_actions<'a>(catalog: &'a CatalogManifest, _state: &SessionState) -> Vec<&'a ActionCard> {
    catalog.actions.iter().collect()
}

fn select_reads(catalog: &CatalogManifest) -> Vec<&ReadCard> {
    catalog.reads.iter().collect()
}

fn typed_ref_tag(op_or_kind: &str, field_name: &str) -> Option<&'static str> {
    let kinds = find_kinds_for_op_field(op_or_kind, field_name);
    match kinds {
        [] => None,
        [single] => Some(single),
        ["list", "task"] => Some("task-parent"),
        _ => None,
    }
}

fn find_kinds_for_op_field(op_or_kind: &str, field_name: &str) -> &'static [&'static str] {
    let op_kind = op_or_kind.split('.').next().unwrap_or(op_or_kind);
    match (op_kind, field_name) {
        ("task", "parent_id") => &["list", "task"],
        ("task", "next_id") => &["task"],
        ("category", "parent_id") => &["category"],
        ("transaction" | "txn", "other_id") => &["transaction"],
        ("person", "from" | "into") => &["person"],
        ("place", "from" | "into") => &["place"],
        ("workout", "with") => &["person"],
        _ => match field_name {
            "account_id" | "from_account_id" | "to_account_id" => &["account"],
            "category_id" => &["category"],
            "person_id" | "people" | "target" | "guests" | "related_id" => &["person"],
            "place_id" => &["place"],
            "note_id" => &["note"],
            "photo_id" => &["photo"],
            "notebook_id" => &["notebook"],
            "folder_id" => &["folder"],
            "list_id" => &["list"],
            "album_id" => &["album"],
            "calendar_id" => &["calendar"],
            "parent_id" => match op_kind {
                "note" => &["notebook"],
                "document" => &["folder"],
                "event" => &["calendar"],
                _ => &[],
            },
            "id" if !matches!(op_kind, "entity" | "tag" | "flag") => match op_kind {
                "task" => &["task"],
                "event" => &["event"],
                "note" => &["note"],
                "document" => &["document"],
                "person" => &["person"],
                "place" => &["place"],
                "photo" => &["photo"],
                "album" => &["album"],
                "account" => &["account"],
                "transaction" | "txn" => &["transaction"],
                "rule" => &["rule"],
                "workout" => &["workout"],
                _ => &[],
            },
            _ => &[],
        },
    }
}

fn step1_child_entities_available(
    card: &ActionCard,
    handles: &LiveHandles,
    allow_find: bool,
) -> bool {
    if allow_find {
        return true;
    }
    for f in &card.fields {
        if f.required
            && matches!(f.field_type, FieldType::EntityRef)
            && matches!(
                f.name.as_str(),
                "id" | "entity_id" | "point_id" | "date_id" | "from"
            )
            && handles.entity_atoms_for_op(&card.op, &f.name, 0).is_empty()
        {
            return false;
        }
    }
    true
}

fn supports_bulk_find(op: &str) -> bool {
    op.ends_with(".edit")
        || op.ends_with(".complete")
        || op.ends_with(".cancel")
        || op.ends_with(".reopen")
        || op.ends_with(".trash")
        || op.ends_with(".restore")
        || op.ends_with(".move")
        || op.starts_with("tag.")
        || op.starts_with("flag.")
}

fn build_action_rule(
    rule_name: &str,
    card: &ActionCard,
    handles: &LiveHandles,
    step: usize,
    allow_find: bool,
    enums: &mut EnumPool,
    refs: &mut RefRegistry<'_>,
) -> String {
    let mut slots: Vec<(&FieldCard, String)> = Vec::new();
    for field in &card.fields {
        if let Some(val_expr) =
            field_value_gbnf(&card.op, field, handles, step, allow_find, enums, refs)
        {
            slots.push((
                field,
                format!("\"{}=\" {val_expr}", gbnf_escape(&field.name)),
            ));
        }
    }
    if slots.is_empty() {
        return format!("{rule_name} ::= \"{}()\"", gbnf_escape(&card.op));
    }

    let has_required_id = slots.iter().any(|(f, _)| f.required && f.name == "id");
    let has_concrete_ref = step > 0
        || (has_required_id && !handles.entity_atoms_for_op(&card.op, "id", step).is_empty())
        || (allow_find && !handles.sets.is_empty());
    let anchor_idx = has_concrete_ref
        .then(|| slots.iter().position(|(f, _)| f.required && f.name == "id"))
        .flatten();

    let all_joined = slots
        .iter()
        .map(|(_, expr)| expr.as_str())
        .collect::<Vec<_>>()
        .join(" | ");

    if let Some(idx) = anchor_idx {
        let req_expr = &slots[idx].1;
        let others: Vec<&str> = slots
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != idx)
            .map(|(_, (_, expr))| expr.as_str())
            .collect();
        if others.is_empty() {
            format!(
                "{rule_name} ::= \"{}(\" {req_expr} \")\"",
                gbnf_escape(&card.op)
            )
        } else {
            let other_joined = others.join(" | ");
            format!(
                "{rule_name} ::= \"{}(\" (({other_joined}) \", \")* ({req_expr}) (\", \" ({other_joined}))* \")\"",
                gbnf_escape(&card.op)
            )
        }
    } else if slots.len() == 1 {
        format!(
            "{rule_name} ::= \"{}(\" ({all_joined})? \")\"",
            gbnf_escape(&card.op)
        )
    } else {
        format!(
            "{rule_name} ::= \"{}(\" (({all_joined}) (\", \" ({all_joined}))*)? \")\"",
            gbnf_escape(&card.op)
        )
    }
}

fn build_find_rule(
    rule_name: &str,
    card: &ReadCard,
    handles: &LiveHandles,
    enums: &mut EnumPool,
    refs: &mut RefRegistry<'_>,
) -> String {
    let mut slot_exprs = Vec::new();
    for field in &card.fields {
        if field.name == "within" {
            if !handles.sets.is_empty() {
                slot_exprs.push("\"within=\" set-handle".to_owned());
            }
            continue;
        }
        if field.name == "exclude" {
            if !handles.sets.is_empty() || !handles.entities.is_empty() {
                slot_exprs.push("\"exclude=\" exclude-val".to_owned());
            }
            continue;
        }
        if let Some(val_expr) = field_value_gbnf(&card.kind, field, handles, 0, false, enums, refs)
        {
            slot_exprs.push(format!("\"{}=\" {val_expr}", gbnf_escape(&field.name)));
        }
    }
    if slot_exprs.is_empty() {
        format!("{rule_name} ::= \"find({})\"", gbnf_escape(&card.kind))
    } else {
        let joined = slot_exprs.join(" | ");
        format!(
            "{rule_name} ::= \"find({}\" (\", \" ({joined}))* \")\"",
            gbnf_escape(&card.kind)
        )
    }
}

fn field_value_gbnf(
    op_or_kind: &str,
    field: &FieldCard,
    handles: &LiveHandles,
    step: usize,
    allow_find: bool,
    enums: &mut EnumPool,
    refs: &mut RefRegistry<'_>,
) -> Option<String> {
    match &field.field_type {
        FieldType::Money => (!handles.money.is_empty()).then(|| "money-handle".to_owned()),
        FieldType::Number => (!handles.numbers.is_empty()).then(|| "number-handle".to_owned()),
        FieldType::Date => (!handles.dates.is_empty()).then(|| {
            if op_or_kind == "daily_figure" && field.name == "day" && handles.dates.len() > 1 {
                "date-handle-list".to_owned()
            } else {
                "date-handle".to_owned()
            }
        }),
        FieldType::Phone => (!handles.phones.is_empty()).then(|| "phone-handle".to_owned()),
        FieldType::Email => (!handles.emails.is_empty()).then(|| "email-handle".to_owned()),
        FieldType::ContactValue => {
            let mut alternatives = vec!["text-val"];
            if !handles.phones.is_empty() {
                alternatives.push("phone-handle");
            }
            if !handles.emails.is_empty() {
                alternatives.push("email-handle");
            }
            Some(format!("({})", alternatives.join(" | ")))
        }
        FieldType::Set => {
            let mut alts = Vec::new();
            if !handles.sets.is_empty() {
                alts.push("set-handle");
            }
            if allow_find {
                alts.push("find-expr");
            }
            if alts.is_empty() {
                None
            } else if alts.len() == 1 {
                Some(alts[0].to_owned())
            } else {
                Some(format!("({})", alts.join(" | ")))
            }
        }
        FieldType::EntityRef => {
            let mut alts = Vec::new();
            let atoms = handles.entity_atoms_for_op(op_or_kind, &field.name, step);
            if !atoms.is_empty() {
                if let Some(tag) = typed_ref_tag(op_or_kind, &field.name) {
                    refs.typed_refs
                        .entry((tag.to_owned(), step))
                        .or_insert(atoms);
                    alts.push(format!("entity-ref-{tag}-{step}"));
                } else {
                    alts.push(format!("entity-ref-{step}"));
                }
            }
            if allow_find && !handles.sets.is_empty() {
                alts.push("set-handle".to_owned());
            }
            if allow_find {
                let target_finds: Vec<&String> = find_kinds_for_op_field(op_or_kind, &field.name)
                    .iter()
                    .filter_map(|k| refs.find_by_kind.get(*k))
                    .collect();
                if target_finds.is_empty() {
                    alts.push("find-expr".to_owned());
                } else {
                    for rule in target_finds {
                        alts.push(rule.clone());
                    }
                }
            }
            if alts.is_empty() {
                None
            } else if alts.len() == 1 {
                Some(alts.remove(0))
            } else {
                Some(format!("({})", alts.join(" | ")))
            }
        }
        FieldType::Bool => Some("bool-val".to_owned()),
        FieldType::Text
            if field.name == "rule"
                && matches!(op_or_kind.split('.').next(), Some("task" | "event")) =>
        {
            handles.allow_recurrence.then(|| "rrule-val".to_owned())
        }
        FieldType::Text => Some("text-val".to_owned()),
        FieldType::Enum(values) => enums.rule_for(values),
    }
}

fn alt_literals(items: &[String]) -> String {
    items
        .iter()
        .map(|item| format!("\"{}\"", gbnf_escape(item)))
        .collect::<Vec<_>>()
        .join(" | ")
}

fn gbnf_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ground::PreGrounder;
    use crate::manifest::compiled_manifest;
    use crate::state::{EntityHandle, WorkingSet};

    #[test]
    fn contact_fields_accept_live_phone_and_email_while_amount_and_date_are_typed() {
        let state = SessionState {
            last_reply: Some("Previous note".into()),
            ..SessionState::default()
        };
        let catalog = compiled_manifest();
        let g = PreGrounder::new().ground_with_catalog(
            "Telephone +1 (555) 123-4567 or email alex@example.com today for $8",
            &[],
            &state,
            catalog,
            &[],
            None,
            "UTC",
            Some("2026-12-01T10:00"),
        );
        let grammar = compile_provenance_gbnf_with_state(&g, catalog, &state);
        assert!(grammar.contains("\"value=\" (text-val | phone-handle | email-handle)"));
        assert!(grammar.contains("\"posted_on=\" date-handle"));
        assert!(grammar.contains("\"amount_minor=\" money-handle"));
        assert!(grammar.contains("text-val ::= quoted-str"));
        assert!(!grammar.contains("\"@reply\""));

        let g_ref = PreGrounder::new().ground_with_catalog(
            "Save that reply to my notes",
            &[],
            &state,
            catalog,
            &[],
            None,
            "UTC",
            Some("2026-12-01T10:00"),
        );
        let grammar_ref = compile_provenance_gbnf_with_state(&g_ref, catalog, &state);
        assert!(grammar_ref.contains("text-val ::= \"@reply\" | quoted-str"));
    }

    #[test]
    fn child_entity_ops_require_live_entity_on_step1_but_allow_step2_backref() {
        let mut state = SessionState::default();
        let catalog = compiled_manifest();
        let g = PreGrounder::new().ground_with_catalog(
            "Save business card Nina Gupta nina@acme.io +1 415 555 0192",
            &[],
            &state,
            catalog,
            &[],
            None,
            "UTC",
            Some("2026-12-01T10:00"),
        );
        let gbnf = compile_provenance_gbnf_with_state(&g, catalog, &state);
        let step1_line = gbnf
            .lines()
            .find(|l| l.starts_with("do-step-1 ::= "))
            .expect("do-step-1 line");
        let save_idx = catalog
            .actions
            .iter()
            .position(|a| a.op == "person.save_contact_point")
            .expect("save_contact_point idx");
        assert!(
            !step1_line.contains(&format!("do-s1-{save_idx}")),
            "step1 must block child op without live entity: {step1_line}"
        );
        let step2_line = gbnf
            .lines()
            .find(|l| l.starts_with("do-step-2 ::= "))
            .expect("do-step-2 line");
        assert!(
            step2_line.contains(&format!("do-s2-{save_idx}")),
            "step2 must allow child op via $1: {step2_line}"
        );

        state.push_salient(EntityHandle {
            handle: "@e1".into(),
            kind: "person".into(),
            entity_id: "p1".into(),
            title: "Nina Gupta".into(),
            exact: true,
            last_committed: false,
            deleted: false,
        });
        let g_with_entity = PreGrounder::new().ground_with_catalog(
            "Save phone +1 415 555 0192 for Nina Gupta",
            &[],
            &state,
            catalog,
            &[],
            None,
            "UTC",
            Some("2026-12-01T10:00"),
        );
        let gbnf_with_entity = compile_provenance_gbnf_with_state(&g_with_entity, catalog, &state);
        let step1_live = gbnf_with_entity
            .lines()
            .find(|l| l.starts_with("do-step-1 ::= "))
            .expect("do-step-1 line");
        assert!(step1_live.contains(&format!("do-s1-{save_idx}")));
    }

    #[test]
    fn provenance_gbnf_locks_slots_to_live_handles_only() {
        let mut state = SessionState::default();
        state.register_working_set(WorkingSet {
            handle: "@s1".to_owned(),
            kind: "task".to_owned(),
            predicate: "status='open'".to_owned(),
            sort: "due ASC".to_owned(),
            total_count: 15,
            cursor: Some("c1".to_owned()),
            entity_ids: Vec::new(),
        });
        state.push_salient(EntityHandle {
            handle: "@e1".to_owned(),
            kind: "person".to_owned(),
            entity_id: "p1".to_owned(),
            title: "Alex Chen".to_owned(),
            exact: true,
            last_committed: false,
            deleted: false,
        });
        state.last_reply = Some("Sure, let's meet.".to_owned());

        let catalog = compiled_manifest();
        let grounded = PreGrounder::new().ground_with_catalog(
            "Had coffee with Alex Chen for $12.50 today, save that note",
            &[],
            &state,
            catalog,
            &[],
            None,
            "UTC",
            Some("2026-12-01T10:00"),
        );
        let gbnf = compile_provenance_gbnf_with_state(&grounded, catalog, &state);

        assert!(gbnf.contains("money-handle ::= \"@m1\""));
        assert!(gbnf.contains("date-handle ::= \"@d1\""));
        assert!(gbnf.contains("set-handle ::= \"@s1\""));
        assert!(gbnf.contains("more-call ::="));
        assert!(gbnf.contains("calc-call ::="));
        assert!(gbnf.contains("\"@reply\""));
        assert!(gbnf.contains("\"$1\""));
        assert!(!gbnf.contains("phone-handle ::="));
        assert!(!gbnf.contains("email-handle ::="));
        assert!(!gbnf.contains("@p0"));
        assert!(!gbnf.contains("@u0"));
        assert!(!gbnf.contains("@d_focus"));
        assert!(!gbnf.contains("route="));
    }

    #[test]
    fn kind_typed_entity_handles_filter_typed_ops_and_preserve_generic_step_and_unseen_ops() {
        let mut state = SessionState::default();
        state.push_salient(EntityHandle {
            handle: "@e1".to_owned(),
            kind: "event".to_owned(),
            entity_id: "ev_1".to_owned(),
            title: "Dentist".to_owned(),
            exact: true,
            last_committed: false,
            deleted: false,
        });
        let catalog = compiled_manifest();
        let grounded = PreGrounder::new().ground_with_catalog(
            "Cancel Dentist",
            &[],
            &state,
            catalog,
            &[],
            None,
            "UTC",
            Some("2026-12-01T10:00"),
        );
        let gbnf = compile_provenance_gbnf_with_state(&grounded, catalog, &state);

        let task_cancel_idx = catalog
            .actions
            .iter()
            .position(|a| a.op == "task.cancel")
            .expect("task.cancel");
        let event_cancel_idx = catalog
            .actions
            .iter()
            .position(|a| a.op == "event.cancel")
            .expect("event.cancel");
        let entity_trash_idx = catalog
            .actions
            .iter()
            .position(|a| a.op == "entity.trash")
            .expect("entity.trash");
        let task_read_idx = catalog
            .reads
            .iter()
            .position(|r| r.kind == "task")
            .expect("task read");

        let task_cancel_line = gbnf
            .lines()
            .find(|l| l.starts_with(&format!("do-s1-{task_cancel_idx} ::= ")))
            .expect("task.cancel step1");
        assert!(
            !task_cancel_line.contains("entity-ref"),
            "task.cancel must not accept event handle @e1: {task_cancel_line}"
        );
        assert!(
            task_cancel_line.contains(&format!("find-op-{task_read_idx}")),
            "task.cancel bulk find must target task find rule only: {task_cancel_line}"
        );

        let event_cancel_line = gbnf
            .lines()
            .find(|l| l.starts_with(&format!("do-s1-{event_cancel_idx} ::= ")))
            .expect("event.cancel step1");
        assert!(event_cancel_line.contains("entity-ref-event-0"));
        assert!(gbnf.contains("entity-atom-event-0 ::= \"@e1\""));

        let entity_trash_line = gbnf
            .lines()
            .find(|l| l.starts_with(&format!("do-s1-{entity_trash_idx} ::= ")))
            .expect("entity.trash step1");
        assert!(entity_trash_line.contains("entity-ref-0"));
        assert!(gbnf.contains("entity-atom-0 ::= \"@e1\""));

        let save_idx = catalog
            .actions
            .iter()
            .position(|a| a.op == "person.save_contact_point")
            .expect("person.save_contact_point");
        let step1_line = gbnf
            .lines()
            .find(|l| l.starts_with("do-step-1 ::= "))
            .expect("do-step-1");
        assert!(
            !step1_line.contains(&format!("do-s1-{save_idx}")),
            "person child op must stay blocked on step1 with only @e1(event)"
        );
        let save_step2_line = gbnf
            .lines()
            .find(|l| l.starts_with(&format!("do-s2-{save_idx} ::= ")))
            .expect("person.save_contact_point step2");
        assert!(save_step2_line.contains("entity-ref-person-1"));
        assert!(gbnf.contains("entity-atom-person-1 ::= \"$1\""));
    }

    #[test]
    fn kind_typed_gbnf_preserves_unseen_s11_schemas_and_filters_find_by_id() {
        let mut catalog = compiled_manifest().clone();
        catalog.actions.push(ActionCard {
            op: "pet_care.log_dose".to_owned(),
            app: "pet_care".to_owned(),
            command: "pet_care.log_dose".to_owned(),
            gloss: "log pet medicine dose".to_owned(),
            destructive: false,
            fields: vec![
                FieldCard {
                    name: "id".to_owned(),
                    field_type: FieldType::EntityRef,
                    required: true,
                    cue: None,
                },
                FieldCard {
                    name: "dose".to_owned(),
                    field_type: FieldType::Text,
                    required: false,
                    cue: None,
                },
            ],
        });
        let mut state = SessionState::default();
        state.push_salient(EntityHandle {
            handle: "@e1".to_owned(),
            kind: "event".to_owned(),
            entity_id: "ev_1".to_owned(),
            title: "Standup".to_owned(),
            exact: true,
            last_committed: false,
            deleted: false,
        });
        state.push_salient(EntityHandle {
            handle: "@e2".to_owned(),
            kind: "pet".to_owned(),
            entity_id: "pet_1".to_owned(),
            title: "Milo".to_owned(),
            exact: true,
            last_committed: false,
            deleted: false,
        });
        state.push_salient(EntityHandle {
            handle: "@e3".to_owned(),
            kind: "task".to_owned(),
            entity_id: "t_1".to_owned(),
            title: "Buy food".to_owned(),
            exact: true,
            last_committed: false,
            deleted: false,
        });

        let grounded = PreGrounder::new().ground_with_catalog(
            "Log dose for Milo",
            &[],
            &state,
            &catalog,
            &[],
            None,
            "UTC",
            Some("2026-12-01T10:00"),
        );
        let gbnf = compile_provenance_gbnf_with_state(&grounded, &catalog, &state);
        let unseen_idx = catalog
            .actions
            .iter()
            .position(|a| a.op == "pet_care.log_dose")
            .expect("pet_care.log_dose");
        let unseen_line = gbnf
            .lines()
            .find(|l| l.starts_with(&format!("do-s1-{unseen_idx} ::= ")))
            .expect("pet_care.log_dose step1");
        assert!(unseen_line.contains("entity-ref-0"));
        assert!(gbnf.contains("entity-atom-0 ::= \"@e1\" | \"@e2\" | \"@e3\""));

        let task_handle = grounded
            .entities
            .iter()
            .find(|e| e.kind == "task")
            .expect("task handle")
            .handle
            .as_str();
        let event_handle = grounded
            .entities
            .iter()
            .find(|e| e.kind == "event")
            .expect("event handle")
            .handle
            .as_str();

        let task_read_idx = catalog
            .reads
            .iter()
            .position(|r| r.kind == "task")
            .expect("task read");
        let task_read_line = gbnf
            .lines()
            .find(|l| l.starts_with(&format!("find-op-{task_read_idx} ::= ")))
            .expect("task read rule");
        assert!(task_read_line.contains("\"id=\" entity-ref-task-0"));
        assert!(gbnf.contains(&format!("entity-atom-task-0 ::= \"{task_handle}\"")));
        assert!(!gbnf.contains(&format!("entity-atom-task-0 ::= \"{event_handle}\"")));
    }

    #[test]
    fn calc_grammar_allows_count_on_any_set_and_restricts_sum_avg_to_numeric_sets() {
        let catalog = compiled_manifest();
        let mut state = SessionState::default();
        state.register_working_set(WorkingSet {
            handle: "@s1".to_owned(),
            kind: "note".to_owned(),
            predicate: "title='Lease renewal'".to_owned(),
            sort: "updated_at DESC".to_owned(),
            total_count: 1,
            cursor: None,
            entity_ids: Vec::new(),
        });
        state.register_working_set(WorkingSet {
            handle: "@s2".to_owned(),
            kind: "transaction".to_owned(),
            predicate: "posted='2026-12'".to_owned(),
            sort: "updated_at DESC".to_owned(),
            total_count: 3,
            cursor: None,
            entity_ids: Vec::new(),
        });

        let grounded = PreGrounder::new().ground_with_catalog(
            "How much will it be?",
            &[],
            &state,
            catalog,
            &[],
            None,
            "UTC",
            Some("2026-12-01T10:00"),
        );
        let gbnf = compile_provenance_gbnf_with_state(&grounded, catalog, &state);
        let num_set_line = gbnf
            .lines()
            .find(|l| l.starts_with("calc-num-set ::= "))
            .expect("calc-num-set line");
        assert!(num_set_line.contains("\"@s2\""));
        assert!(!num_set_line.contains("\"@s1\""));
        assert!(gbnf.contains("calc-call ::= \"calc(\" calc-num-src"));
        assert!(gbnf.contains("\"calc(\" calc-src \", count)\""));
    }

    #[test]
    fn task_add_parent_id_accepts_list_handle_in_gbnf() {
        let catalog = compiled_manifest();
        let mut state = SessionState::default();
        state.push_salient(EntityHandle {
            handle: "@e1".to_owned(),
            kind: "list".to_owned(),
            entity_id: "l1".to_owned(),
            title: "Groceries".to_owned(),
            exact: true,
            last_committed: false,
            deleted: false,
        });
        let grounded = PreGrounder::new().ground_with_catalog(
            "Add milk and eggs to my Groceries list",
            &[],
            &state,
            catalog,
            &[],
            None,
            "UTC",
            Some("2026-12-15T10:00"),
        );
        let gbnf = compile_provenance_gbnf_with_state(&grounded, catalog, &state);
        let task_add_idx = catalog
            .actions
            .iter()
            .position(|a| a.op == "task.add")
            .expect("task.add");
        let task_add_rule = gbnf
            .lines()
            .find(|l| l.starts_with(&format!("do-s1-{task_add_idx} ::= ")))
            .expect("task.add step1");
        assert!(
            task_add_rule.contains("\"parent_id=\" entity-ref-task-parent-0"),
            "{task_add_rule}"
        );
        assert!(
            gbnf.contains("entity-atom-task-parent-0 ::= \"@e1\""),
            "{gbnf}"
        );
        for line in gbnf.lines() {
            if let Some((lhs, _)) = line.split_once("::=") {
                let name = lhs.trim();
                assert!(
                    !name.is_empty()
                        && name
                            .bytes()
                            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
                    "invalid GBNF rule identifier {name:?} in line: {line}"
                );
            }
        }
    }

    #[test]
    fn single_slot_and_anchored_id_ops_cannot_repeat_id_in_gbnf() {
        let catalog = compiled_manifest();
        let state = SessionState::default();
        let grounded = PreGrounder::new().ground_with_catalog(
            "push all my overdue tasks to friday",
            &[],
            &state,
            catalog,
            &[],
            None,
            "UTC",
            Some("2026-12-08T09:00"),
        );
        let gbnf = compile_provenance_gbnf_with_state(&grounded, catalog, &state);
        let cancel_idx = catalog
            .actions
            .iter()
            .position(|a| a.op == "task.cancel")
            .expect("task.cancel");
        let cancel_rule = gbnf
            .lines()
            .find(|l| l.starts_with(&format!("do-s1-{cancel_idx} ::= ")))
            .expect("task.cancel step1");
        assert!(
            !cancel_rule.contains("\", \""),
            "single-slot op must not repeat id=: {cancel_rule}"
        );
    }
}
