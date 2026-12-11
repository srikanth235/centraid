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

    if has_find {
        let mut find_alts = Vec::new();
        for (idx, card) in candidate_reads.iter().enumerate() {
            let rname = format!("find-op-{idx}");
            rules.push(build_find_rule(&rname, card, &handles, &mut enums));
            find_alts.push(rname);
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

        for (idx, card) in candidate_actions.iter().enumerate() {
            let op_allow_find = has_find && supports_bulk_find(&card.op);
            let has_entity_ref = card
                .fields
                .iter()
                .any(|f| matches!(f.field_type, FieldType::EntityRef));
            let allow_step1 = !is_child_entity_op(card, op_allow_find)
                || !handles.entity_atoms(0).is_empty()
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
                ));
                rules.push(build_action_rule(
                    &r3,
                    card,
                    &handles,
                    2,
                    op_allow_find,
                    &mut enums,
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
        rules.push(
            "calc-call ::= \"calc(\" calc-src \", \" (\"sum\" | \"avg\" | \"count\") (\", \" [a-z_]+)? \")\""
                .to_owned(),
        );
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

    root_alts.push("chat-call");
    let mut chat_ctx = Vec::new();
    chat_ctx.extend(handles.sets.iter().cloned());
    chat_ctx.extend(handles.entities.iter().cloned());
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

    if !handles.sets.is_empty() || !handles.entities.is_empty() {
        let mut ex = Vec::new();
        ex.extend(handles.entities.iter().cloned());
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
    rules.push("bool-val ::= \"true\" | \"false\"".to_owned());
    rules.push("quoted-str ::= \"\\\"\" [^\"\\\\\\n]* \"\\\"\"".to_owned());

    let mut out = format!("root ::= {}\n", root_alts.join(" | "));
    for rule in rules {
        out.push_str(&rule);
        out.push('\n');
    }
    out
}

struct LiveHandles {
    money: Vec<String>,
    numbers: Vec<String>,
    dates: Vec<String>,
    phones: Vec<String>,
    emails: Vec<String>,
    entities: Vec<String>,
    ambiguous: Vec<String>,
    sets: Vec<String>,
    has_reply: bool,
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
        let entities: Vec<String> = grounded
            .entities
            .iter()
            .filter(|e| !e.deleted && !ambiguous_rows.contains(e.handle.as_str()))
            .map(|e| e.handle.clone())
            .collect();
        let ambiguous: Vec<String> = grounded
            .ambiguous
            .iter()
            .map(|a| a.handle.clone())
            .collect();
        let sets: Vec<String> = state
            .working_sets
            .iter()
            .map(|s| s.handle.clone())
            .collect();

        Self {
            money,
            numbers,
            dates,
            phones,
            emails,
            entities,
            ambiguous,
            sets,
            has_reply: state.last_reply.is_some(),
        }
    }

    fn entity_atoms(&self, step: usize) -> Vec<String> {
        let mut atoms = Vec::new();
        atoms.extend(self.entities.iter().cloned());
        atoms.extend(self.ambiguous.iter().cloned());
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

fn is_child_entity_op(card: &ActionCard, allow_find: bool) -> bool {
    !allow_find
        && card.fields.iter().any(|f| {
            f.required
                && matches!(f.field_type, FieldType::EntityRef)
                && matches!(
                    f.name.as_str(),
                    "id" | "entity_id" | "point_id" | "date_id" | "from"
                )
        })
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
) -> String {
    let mut slots: Vec<(&FieldCard, String)> = Vec::new();
    for field in &card.fields {
        if let Some(val_expr) = field_value_gbnf(field, handles, step, allow_find, enums) {
            slots.push((
                field,
                format!("\"{}=\" {val_expr}", gbnf_escape(&field.name)),
            ));
        }
    }
    if slots.is_empty() {
        return format!("{rule_name} ::= \"{}()\"", gbnf_escape(&card.op));
    }

    let has_concrete_ref = step > 0 || !handles.entities.is_empty() || !handles.sets.is_empty();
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
                "{rule_name} ::= \"{}(\" (({other_joined}) \", \")* ({req_expr}) (\", \" ({all_joined}))* \")\"",
                gbnf_escape(&card.op)
            )
        }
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
        if let Some(val_expr) = field_value_gbnf(field, handles, 0, false, enums) {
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
    field: &FieldCard,
    handles: &LiveHandles,
    step: usize,
    allow_find: bool,
    enums: &mut EnumPool,
) -> Option<String> {
    match &field.field_type {
        FieldType::Money => (!handles.money.is_empty()).then(|| "money-handle".to_owned()),
        FieldType::Number => (!handles.numbers.is_empty()).then(|| "number-handle".to_owned()),
        FieldType::Date => (!handles.dates.is_empty()).then(|| "date-handle".to_owned()),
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
            if !handles.entity_atoms(step).is_empty() {
                alts.push(format!("entity-ref-{step}"));
            }
            if allow_find && !handles.sets.is_empty() {
                alts.push("set-handle".to_owned());
            }
            if allow_find {
                alts.push("find-expr".to_owned());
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
        assert!(grammar.contains("text-val ::= \"@reply\" | quoted-str"));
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
            "Had coffee with Alex Chen for $12.50 today",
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
}
