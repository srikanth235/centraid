use crate::ground::{GroundedTurn, ValueKind};
use crate::manifest::{ActionCard, CatalogManifest, FieldCard, FieldType, ReadCard};
use crate::state::SessionState;

#[must_use]
pub fn compile_provenance_gbnf(grounded: &GroundedTurn, catalog: &CatalogManifest) -> String {
    compile_provenance_gbnf_with_state(grounded, catalog, &SessionState::default())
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

    let candidate_actions: Vec<&ActionCard> = select_actions(grounded, catalog);
    let candidate_reads: Vec<&ReadCard> = select_reads(grounded, catalog);

    let mut write_forms = Vec::new();
    if !candidate_actions.is_empty() {
        write_forms.push("write-steps".to_owned());
        let mut step1_alts = Vec::new();
        let mut step2_alts = Vec::new();
        let mut step3_alts = Vec::new();

        for (idx, card) in candidate_actions.iter().enumerate() {
            let r1 = format!("act-s1-{idx}");
            let r2 = format!("act-s2-{idx}");
            let r3 = format!("act-s3-{idx}");
            rules.push(build_action_rule(&r1, card, &handles, 0));
            rules.push(build_action_rule(&r2, card, &handles, 1));
            rules.push(build_action_rule(&r3, card, &handles, 2));
            step1_alts.push(r1);
            step2_alts.push(r2);
            step3_alts.push(r3);
        }

        rules.push(format!("act-step-1 ::= {}", step1_alts.join(" | ")));
        rules.push(format!("act-step-2 ::= {}", step2_alts.join(" | ")));
        rules.push(format!("act-step-3 ::= {}", step3_alts.join(" | ")));
        rules.push(
            "write-steps ::= \"act [\" act-step-1 (\"; \" act-step-2 (\"; \" act-step-3)?)? \"]\""
                .to_owned(),
        );
    }

    if let Some(pending) = state.pending_calls() {
        write_forms.push(r#""act [proposal.retract(id=@p0)]""#.to_owned());
        for (step, call) in pending.iter().enumerate() {
            let Some(card) = catalog.action(&call.op) else {
                continue;
            };
            let Some((kind, _)) = call.op.split_once('.') else {
                continue;
            };
            let fields = card
                .fields
                .iter()
                .filter(|f| f.name != "id")
                .filter_map(|field| {
                    field_value_gbnf(field, &handles, 0)
                        .map(|value| format!("\"{}=\" {value}", gbnf_escape(&field.name)))
                })
                .collect::<Vec<_>>();
            if !fields.is_empty() {
                let rule = format!("pending-edit-{step}");
                let mut prefixes = vec![format!(
                    "\"act [proposal.revise(id=@p0, step={}, \"",
                    step + 1
                )];
                if pending
                    .iter()
                    .filter(|other| other.op.split('.').next() == Some(kind))
                    .count()
                    == 1
                {
                    prefixes.push(format!("\"act [{}.edit(id=@p0, \"", gbnf_escape(kind)));
                }
                rules.push(format!(
                    "{rule} ::= ({}) ({}) (\", \" ({}))* \")]\"",
                    prefixes.join(" | "),
                    fields.join(" | "),
                    fields.join(" | ")
                ));
                write_forms.push(rule);
            }
        }
    }
    if !state.last_undo_calls.is_empty() {
        write_forms.push(r#""act [undo(id=@u0)]""#.to_owned());
    }
    if !write_forms.is_empty() {
        root_alts.push("act");
        rules.push(format!("act ::= {}", write_forms.join(" | ")));
    }
    let mut query_alts = Vec::new();
    for (idx, card) in candidate_reads.iter().enumerate() {
        let rname = format!("query-op-{idx}");
        rules.push(build_read_rule(&rname, card, &handles));
        query_alts.push(rname);
    }
    if !handles.sets.is_empty() {
        rules.push(
            "query-page ::= \"page(set=\" set-handle \", dir=\" (\"next\" | \"prev\") (\", limit=\" [0-9]+)? \")\""
                .to_owned(),
        );
        rules.push(
            "query-aggregate ::= \"aggregate(set=\" set-handle \", op=\" (\"sum\" | \"count\" | \"avg\") (\", field=\" [a-z_]+)? \")\""
                .to_owned(),
        );
        query_alts.push("query-page".to_owned());
        query_alts.push("query-aggregate".to_owned());
    }
    if !query_alts.is_empty() {
        root_alts.push("query");
        rules.push(format!(
            "query ::= \"query [\" ({}) \"]\"",
            query_alts.join(" | ")
        ));
    }

    let guide_alts: Vec<_> = grounded
        .candidate_ops
        .iter()
        .filter_map(|op| catalog.guide(op))
        .map(|g| {
            format!(
                "\"guide {} route={}\"",
                gbnf_escape(&g.id),
                gbnf_escape(&g.route)
            )
        })
        .collect();
    if !guide_alts.is_empty() {
        root_alts.push("guide");
        rules.push(format!("guide ::= {}", guide_alts.join(" | ")));
    }

    root_alts.push("chat");
    let mut chat_ctx = Vec::new();
    chat_ctx.extend(handles.sets.iter().cloned());
    chat_ctx.extend(handles.entities.iter().cloned());
    if chat_ctx.is_empty() {
        rules.push("chat ::= \"chat\"".to_owned());
    } else {
        rules.push(format!("chat-ctx ::= {}", alt_literals(&chat_ctx)));
        rules.push("chat ::= \"chat\" (\"(context=\" chat-ctx \")\")?".to_owned());
    }

    // Shared provenance-locked handle nonterminals.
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

    // Entity references per chain step (step 0: no $1/$2; step 1: $1; step 2: $1|$2).
    for step in 0..=2usize {
        let mut refs = handles.entity_atoms(step);
        if !refs.is_empty() {
            let atom_rule = format!("entity-atom-{step}");
            rules.push(format!("{atom_rule} ::= {}", alt_literals(&refs)));
            let list_rule = format!("entity-ref-{step}");
            rules.push(format!(
                "{list_rule} ::= {atom_rule} | \"[\" {atom_rule} (\",\" \" \"? {atom_rule})* \"]\""
            ));
            refs.clear();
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
        rules.push("text-val ::= \"@reply1\" | quoted-str".to_owned());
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
        if state.date_focus.is_some() && !dates.iter().any(|d| d == "@d_focus") {
            dates.push("@d_focus".to_owned());
        }
        let ambiguous_rows: std::collections::BTreeSet<_> = grounded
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

fn select_actions<'a>(
    grounded: &GroundedTurn,
    catalog: &'a CatalogManifest,
) -> Vec<&'a ActionCard> {
    grounded
        .candidate_ops
        .iter()
        .filter_map(|op| catalog.action(op))
        .collect()
}

fn select_reads<'a>(grounded: &GroundedTurn, catalog: &'a CatalogManifest) -> Vec<&'a ReadCard> {
    grounded
        .candidate_ops
        .iter()
        .filter_map(|op| catalog.read(op))
        .collect()
}

fn build_action_rule(
    rule_name: &str,
    card: &ActionCard,
    handles: &LiveHandles,
    step: usize,
) -> String {
    let mut slot_exprs = Vec::new();
    for field in &card.fields {
        if let Some(val_expr) = field_value_gbnf(field, handles, step) {
            slot_exprs.push(format!("\"{}=\" {val_expr}", gbnf_escape(&field.name)));
        }
    }
    if slot_exprs.is_empty() {
        format!("{rule_name} ::= \"{}()\"", gbnf_escape(&card.op))
    } else {
        let joined = slot_exprs.join(" | ");
        format!(
            "{rule_name} ::= \"{}(\" (({joined}) (\", \" ({joined}))*)? \")\"",
            gbnf_escape(&card.op)
        )
    }
}

fn build_read_rule(rule_name: &str, card: &ReadCard, handles: &LiveHandles) -> String {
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
        if let Some(val_expr) = field_value_gbnf(field, handles, 0) {
            slot_exprs.push(format!("\"{}=\" {val_expr}", gbnf_escape(&field.name)));
        }
    }
    if slot_exprs.is_empty() {
        format!("{rule_name} ::= \"{}()\"", gbnf_escape(&card.kind))
    } else {
        let joined = slot_exprs.join(" | ");
        format!(
            "{rule_name} ::= \"{}(\" (({joined}) (\", \" ({joined}))*)? \")\"",
            gbnf_escape(&card.kind)
        )
    }
}

fn field_value_gbnf(field: &FieldCard, handles: &LiveHandles, step: usize) -> Option<String> {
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
        FieldType::Set => (!handles.sets.is_empty()).then(|| "set-handle".to_owned()),
        FieldType::EntityRef => {
            (!handles.entity_atoms(step).is_empty()).then(|| format!("entity-ref-{step}"))
        }
        FieldType::Bool => Some("bool-val".to_owned()),
        FieldType::Text => Some("text-val".to_owned()),
        FieldType::Enum(values) => {
            if values.is_empty() {
                None
            } else {
                Some(format!("({})", alt_literals(values)))
            }
        }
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
        let mut g = PreGrounder::new().ground_with_catalog(
            "Telephone +1 (555) 123-4567 or email alex@example.com today for $8",
            &[],
            &state,
            catalog,
            &[],
            None,
            "UTC",
            Some("2026-12-01T10:00"),
        );
        g.candidate_ops = vec![
            "person.save_contact_point".into(),
            "txn.add".into(),
            "note.create".into(),
        ];
        let grammar = compile_provenance_gbnf_with_state(&g, catalog, &state);
        assert!(grammar.contains("\"value=\" (text-val | phone-handle | email-handle)"));
        assert!(grammar.contains("\"posted_on=\" date-handle"));
        assert!(grammar.contains("\"amount_minor=\" money-handle"));
        assert!(grammar.contains("text-val ::= \"@reply1\" | quoted-str"));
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
        assert!(gbnf.contains("query-page ::="));
        assert!(gbnf.contains("query-aggregate ::="));
        assert!(gbnf.contains("\"@reply1\""));
        assert!(gbnf.contains("\"$1\""));
        assert!(!gbnf.contains("phone-handle ::="));
        assert!(!gbnf.contains("email-handle ::="));
    }
}
