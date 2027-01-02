use std::collections::{BTreeMap, BTreeSet};

use centraid_domain::chat::{ArgumentRule, FilterOps, argument_rule};

use crate::exec::reference_accepts;
use crate::ground::VaultMatch;
use crate::lex::LexedTurn;
use crate::manifest::{ActionCard, FieldType};
use crate::schema::{AssistSchema, ColType, canonicalize_action_fields, supports_bulk_subquery};
use crate::temporal::gbnf_temporal_rules_with_nums;
use crate::turn_guards::month_name_for_num;

#[derive(Default)]
struct HandlePools {
    refs: BTreeMap<(bool, Vec<String>), String>,
    abouts: BTreeMap<Vec<String>, String>,
    rules: Vec<String>,
}

impl HandlePools {
    fn intern_ref(&mut self, handles: Vec<String>, allow_it: bool) -> String {
        if handles.is_empty() && !allow_it {
            return "ref-str".to_owned();
        }
        let key = (allow_it, handles);
        if let Some(name) = self.refs.get(&key) {
            return name.clone();
        }
        let name = format!("ref-s{}", self.refs.len() + 1);
        let mut alts = vec!["sql-str".to_owned()];
        for h in &key.1 {
            alts.push(gbnf_str(h));
        }
        if key.0 {
            alts.push("\"it\"".to_owned());
        }
        self.rules
            .push(format!("{name} ::= \"ref(\" ({}) \")\"", alts.join(" | ")));
        self.refs.insert(key, name.clone());
        name
    }

    fn intern_about(&mut self, handles: Vec<String>) -> String {
        if handles.is_empty() {
            return "sql-str".to_owned();
        }
        if let Some(name) = self.abouts.get(&handles) {
            return name.clone();
        }
        let name = format!("about-s{}", self.abouts.len() + 1);
        let mut alts = vec!["sql-str".to_owned()];
        for h in &handles {
            alts.push(gbnf_str(h));
        }
        self.rules.push(format!("{name} ::= {}", alts.join(" | ")));
        self.abouts.insert(handles, name.clone());
        name
    }
}

fn about_accepts(table: &crate::schema::TableDef, target: &str) -> bool {
    table.name == target
        || table.about_link(target).is_some()
        || matches!(
            (table.name.as_str(), target),
            ("txn" | "budget", "person" | "place")
                | ("budget", "txn" | "account")
                | ("task" | "note" | "document" | "person", "place")
        )
}

fn matching_handles_with_prev(
    matches: &[VaultMatch],
    prev_results: &[VaultMatch],
    pred: impl Fn(&str) -> bool,
) -> Vec<String> {
    let mut out = Vec::new();
    for (i, m) in matches.iter().take(8).enumerate() {
        if pred(&m.kind) {
            out.push(format!("@m{}", i + 1));
        }
    }
    for (i, r) in prev_results.iter().take(5).enumerate() {
        if pred(&r.kind) {
            out.push(format!("@r{}", i + 1));
        }
    }
    out
}

#[must_use]
pub fn compile_gbnf(
    schema: &AssistSchema,
    lexed: &LexedTurn,
    extra_actions: &[ActionCard],
    focus_kind: Option<&str>,
    matches: &[VaultMatch],
) -> String {
    compile_gbnf_with_prev(
        schema,
        lexed,
        extra_actions,
        focus_kind,
        matches,
        &[],
        false,
    )
}

#[must_use]
pub fn compile_gbnf_with_prev(
    schema: &AssistSchema,
    lexed: &LexedTurn,
    extra_actions: &[ActionCard],
    focus_kind: Option<&str>,
    matches: &[VaultMatch],
    prev_results: &[VaultMatch],
    has_prev_val: bool,
) -> String {
    let mut rules = Vec::new();
    let mut root_alts = Vec::new();
    let mut pools = HandlePools::default();

    let mut owned_extras: Vec<ActionCard> = extra_actions
        .iter()
        .filter(|a| !schema.actions.iter().any(|base| base.op == a.op))
        .cloned()
        .collect();
    for a in &mut owned_extras {
        canonicalize_action_fields(a);
    }

    let mut all_actions: Vec<&ActionCard> = schema.actions.iter().collect();
    all_actions.extend(owned_extras.iter());

    let mut num_alts: Vec<String> = lexed.numbers.iter().map(|n| gbnf_str(n)).collect();
    if !lexed.numbers.iter().any(|n| n == "0") {
        num_alts.push("\"0\"".to_owned());
    }
    if lexed.numbers.is_empty() {
        num_alts.push("\"1\"".to_owned());
    }
    rules.push(format!("num-lit ::= {}", num_alts.join(" | ")));

    let mut limit_vals: BTreeSet<u32> = [1, 3, 5, 10].into_iter().collect();
    for n in &lexed.numbers {
        if !n.contains('.')
            && let Ok(v) = n.parse::<u32>()
            && (1..=50).contains(&v)
        {
            limit_vals.insert(v);
        }
    }
    let limit_alts: Vec<String> = limit_vals
        .into_iter()
        .map(|v| gbnf_str(&v.to_string()))
        .collect();
    rules.push(format!("limit-lit ::= {}", limit_alts.join(" | ")));

    let money_alts: Vec<String> = if lexed.money.is_empty() {
        vec!["num-lit".to_owned()]
    } else {
        let mut v: Vec<String> = lexed
            .money
            .iter()
            .map(|m| gbnf_str(&format!("'{m}'")))
            .collect();
        v.push("num-lit".to_owned());
        v
    };
    rules.push(format!("money-lit ::= {}", money_alts.join(" | ")));

    if !lexed.phones.is_empty() {
        let p_alts: Vec<String> = lexed
            .phones
            .iter()
            .map(|p| gbnf_str(&format!("'{p}'")))
            .collect();
        rules.push(format!("phone-lit ::= {}", p_alts.join(" | ")));
    }
    if !lexed.emails.is_empty() {
        let e_alts: Vec<String> = lexed
            .emails
            .iter()
            .map(|e| gbnf_str(&format!("'{e}'")))
            .collect();
        rules.push(format!("email-lit ::= {}", e_alts.join(" | ")));
    }

    rules.push(gbnf_temporal_rules_with_nums(&lexed.numbers));
    push_during_lit_rules(lexed, &mut rules);
    rules.push(r#"sql-str ::= "'" ([^'\n\r\\{}] | "''")+ "'""#.to_owned());
    rules.push(r#"str-list ::= "[" sql-str (", " sql-str)* "]""#.to_owned());
    rules.push(r#"ref-str ::= "ref(" sql-str ")""#.to_owned());
    rules.push(r#"at-expr ::= "at(" at-temporal-lit ")""#.to_owned());
    rules.push(r#"bool-lit ::= "true" | "false""#.to_owned());
    rules.push(r#"cmp-eq ::= " = " | " != ""#.to_owned());
    rules.push(r#"cmp-ord ::= " = " | " != " | " < " | " <= " | " > " | " >= ""#.to_owned());

    let phys_unit_alts: Vec<String> = crate::math::DimUnit::ALL_PHYSICAL_CANONICAL
        .iter()
        .map(|u| gbnf_str(u))
        .collect();
    rules.push(format!("src-unit ::= {}", phys_unit_alts.join(" | ")));
    rules.push(r#"dst-unit ::= "%" | src-unit"#.to_owned());

    let sel_prefix = gbnf_str(centraid_domain::chat_dialect::SELECT_PREFIX);
    rules.push(format!(
        r#"free-at-select ::= {sel_prefix} ("free_at(" during-lit ")" | "clashes_at(" during-lit ")")"#,
    ));

    let mut table_select_alts = Vec::new();
    let mut bind_select_alts = Vec::new();
    let mut subquery_alts = Vec::new();
    let mut enum_pool = BTreeSet::new();

    for table in &schema.tables {
        let tid = &table.name;
        if tid == "measurement" {
            push_measurement_select_rules(table, lexed, &mut rules);
            table_select_alts.push("select-measurement".to_owned());
            bind_select_alts.push("bselect-measurement".to_owned());
            continue;
        }
        let rid = gbnf_rule_id(tid);
        let sel_cols = build_select_cols_rule(table);
        let where_rules = build_where_rules(
            table,
            lexed,
            &mut enum_pool,
            focus_kind,
            matches,
            prev_results,
            &mut pools,
        );
        rules.extend(where_rules);
        rules.push(format!("cols-{rid} ::= {sel_cols}"));

        let sort_cols: Vec<_> = table
            .columns
            .iter()
            .filter(|c| c.order.is_some())
            .map(|c| gbnf_str(&c.name))
            .collect();
        let order = if sort_cols.is_empty() {
            String::new()
        } else {
            rules.push(format!("order-{rid} ::= {}", sort_cols.join(" | ")));
            format!(r#" (" ORDER BY " order-{rid} (" ASC" | " DESC"))?"#)
        };
        let source = if table.records() {
            format!(r#"" FROM {tid}" (" WHERE " or-{rid})?"#)
        } else {
            format!(r#"" FROM {tid}" " WHERE " or-{rid}"#)
        };
        let limit = r#" (" LIMIT " limit-lit)?"#;
        let mut rows = vec![format!(
            "cols-{rid} {source}{order}{}",
            if table.records() { limit } else { "" }
        )];
        let mut bindings = Vec::new();
        if table.records() {
            let aggregates = build_aggregate_rule(table, false);
            rules.push(format!("agg-{rid} ::= {aggregates}"));
            rows.push(format!("agg-{rid} {source}"));
            let bound = build_aggregate_rule(table, true);
            let bind_rule = if bound == aggregates {
                format!("agg-{rid}")
            } else {
                rules.push(format!("bagg-{rid} ::= {bound}"));
                format!("bagg-{rid}")
            };
            bindings.push(format!("{bind_rule} {source}"));
        }
        let scalar_cols: Vec<_> = table
            .columns
            .iter()
            .filter(|c| c.scalar)
            .map(|c| gbnf_str(&c.name))
            .collect();
        if !scalar_cols.is_empty() {
            rules.push(format!("bcols-{rid} ::= {}", scalar_cols.join(" | ")));
            bindings.push(format!("bcols-{rid} {source}{order}{limit}"));
        }
        let mut grouped = Vec::new();
        for column in &table.columns {
            let key = gbnf_str(&column.name);
            for group in column.groups {
                let reduction = gbnf_str(&format!("{}({})", group.op, group.field.unwrap_or("*")));
                let order_key = gbnf_str(group.order());
                grouped.push(format!(
                    r#"({key} ", ")? {reduction} {source} " GROUP BY " {key} (" ORDER BY " {order_key} (" ASC" | " DESC"))?{limit}"#
                ));
            }
        }
        if !grouped.is_empty() {
            rules.push(format!("group-{rid} ::= {}", grouped.join(" | ")));
            rows.push(format!("group-{rid}"));
        }
        let rname = format!("select-{rid}");
        rules.push(format!("{rname} ::= {sel_prefix} ({})", rows.join(" | ")));
        table_select_alts.push(rname);
        if !bindings.is_empty() {
            let bname = format!("bselect-{rid}");
            rules.push(format!(
                "{bname} ::= {sel_prefix} ({})",
                bindings.join(" | ")
            ));
            bind_select_alts.push(bname);
        }

        if table.columns.iter().any(|c| c.name == "id") {
            let sub_name = format!("subq-{rid}");
            let subq_prefix = gbnf_str(&format!(
                "{}{tid}",
                centraid_domain::chat_dialect::SUBQUERY_ID_PREFIX
            ));
            rules.push(format!(
                "{sub_name} ::= {subq_prefix} (\" WHERE \" or-{rid})? \")\""
            ));
            subquery_alts.push(sub_name);
        }
    }

    for (ename, vals) in enum_pool {
        let lits: Vec<String> = vals.iter().map(|v| gbnf_str(&format!("'{v}'"))).collect();
        rules.push(format!("{ename} ::= {}", lits.join(" | ")));
    }

    rules.push(format!(
        "table-select ::= {}",
        table_select_alts.join(" | ")
    ));
    rules.push("select-stmt ::= table-select | free-at-select".to_owned());
    root_alts.push("select-stmt");

    let r0: &[&str] = if has_prev_val { &["\"$prev\""] } else { &[] };
    push_eval_expr_rules("0", r0, &mut rules);
    if !bind_select_alts.is_empty() {
        let r1: &[&str] = if has_prev_val {
            &["\"$1\"", "\"$prev\""]
        } else {
            &["\"$1\""]
        };
        let r2: &[&str] = if has_prev_val {
            &["\"$1\"", "\"$2\"", "\"$prev\""]
        } else {
            &["\"$1\"", "\"$2\""]
        };
        rules.push(format!("bind-select ::= {}", bind_select_alts.join(" | ")));
        push_eval_expr_rules("1", r1, &mut rules);
        push_eval_expr_rules("2", r2, &mut rules);
        let eval_kw = gbnf_str(centraid_domain::chat_dialect::EVAL_PREFIX);
        rules.push(format!(
            "eval-stmt ::= (\"$1 = \" bind-select \"; \" (\"$2 = \" bind-select \"; \" {eval_kw} eval-expr-2 | {eval_kw} eval-expr-1)) | ({eval_kw} eval-expr-0)"
        ));
    } else {
        let eval_kw = gbnf_str(centraid_domain::chat_dialect::EVAL_PREFIX);
        rules.push(format!("eval-stmt ::= {eval_kw} eval-expr-0"));
    }
    root_alts.push("eval-stmt");

    if !subquery_alts.is_empty() {
        rules.push(format!("id-subquery ::= {}", subquery_alts.join(" | ")));
    }

    // Action rules
    if !all_actions.is_empty() {
        let mut s1_alts = Vec::new();
        let mut s2_alts = Vec::new();
        let mut s3_alts = Vec::new();
        for (idx, card) in all_actions.iter().enumerate() {
            if card.op == "measurement.add" {
                continue;
            }
            for (f_idx, f) in card.fields.iter().enumerate() {
                if let FieldType::Enum(vals) = &f.field_type
                    && !vals.is_empty()
                {
                    let contact = card.op == "person.save_contact_point" && f.name == "kind";
                    let erule = if contact {
                        "contact-point-kind".to_owned()
                    } else {
                        format!("aenum-{idx}-{f_idx}")
                    };
                    let alts: Vec<String> = vals
                        .iter()
                        .map(|v| {
                            if contact {
                                gbnf_str(&format!("'{v}'"))
                            } else {
                                gbnf_str(v)
                            }
                        })
                        .collect();
                    rules.push(format!("{erule} ::= {}", alts.join(" | ")));
                }
            }
        }
        for (idx, card) in all_actions.iter().enumerate() {
            let has_ref = card
                .fields
                .iter()
                .any(|f| matches!(f.field_type, FieldType::EntityRef));
            let bulk = supports_bulk_subquery(&card.op) && !subquery_alts.is_empty();
            if has_ref {
                let r1 = format!("do-s1-{idx}");
                let r2 = format!("do-s2-{idx}");
                let r3 = format!("do-s3-{idx}");
                build_do_rule_indexed(
                    &r1,
                    idx,
                    card,
                    0,
                    bulk,
                    lexed,
                    focus_kind,
                    matches,
                    prev_results,
                    &mut pools,
                    &mut rules,
                );
                build_do_rule_indexed(
                    &r2,
                    idx,
                    card,
                    1,
                    bulk,
                    lexed,
                    focus_kind,
                    matches,
                    prev_results,
                    &mut pools,
                    &mut rules,
                );
                build_do_rule_indexed(
                    &r3,
                    idx,
                    card,
                    2,
                    bulk,
                    lexed,
                    focus_kind,
                    matches,
                    prev_results,
                    &mut pools,
                    &mut rules,
                );
                s1_alts.push(r1);
                s2_alts.push(r2);
                s3_alts.push(r3);
            } else {
                let r = format!("do-op-{idx}");
                build_do_rule_indexed(
                    &r,
                    idx,
                    card,
                    0,
                    bulk,
                    lexed,
                    focus_kind,
                    matches,
                    prev_results,
                    &mut pools,
                    &mut rules,
                );
                s1_alts.push(r.clone());
                s2_alts.push(r.clone());
                s3_alts.push(r);
            }
        }

        rules.push(format!("do-step-1 ::= {}", s1_alts.join(" | ")));
        rules.push(format!("do-step-2 ::= {}", s2_alts.join(" | ")));
        rules.push(format!("do-step-3 ::= {}", s3_alts.join(" | ")));
        rules.push(
            r#"do-call ::= "do(" do-step-1 (", " do-step-2 (", " do-step-3)?)? ")""#.to_owned(),
        );
        root_alts.push("do-call");
    }

    let guide_alts: Vec<String> = schema
        .guides
        .iter()
        .map(|g| gbnf_str(&format!("OPEN(\"{}\")", g.id)))
        .collect();
    if !guide_alts.is_empty() {
        rules.push(format!("open-call ::= {}", guide_alts.join(" | ")));
        root_alts.push("open-call");
    }

    rules.extend(pools.rules);
    root_alts.push(r#""MORE()""#);
    root_alts.push(r#""CHAT()""#);
    root_alts.push(r#""CLARIFY()""#);
    root_alts.push(r#""UNDO()""#);
    root_alts.push(r#""CANCEL()""#);

    rules.push(format!("root ::= {}", root_alts.join(" | ")));
    rules.join("\n")
}

fn push_during_lit_rules(lexed: &LexedTurn, rules: &mut Vec<String>) {
    if lexed.months.is_empty() || lexed.other_time_words {
        rules.push("during-lit ::= temporal-lit".to_owned());
        return;
    }
    let months: Vec<String> = lexed
        .months
        .iter()
        .map(|m| gbnf_str(month_name_for_num(*m)))
        .collect();
    rules.push(format!("during-month ::= {}", months.join(" | ")));
    let head = if lexed.has_since {
        "\"'\" (\"since \")? during-month"
    } else {
        "\"'\" during-month"
    };
    let mut body = vec![head.to_owned()];
    for (rule, values) in [
        ("during-day", quoted_numbers(&lexed.month_days)),
        ("during-year", quoted_numbers(&lexed.month_years)),
    ] {
        if !values.is_empty() {
            rules.push(format!("{rule} ::= {}", values.join(" | ")));
            body.push(format!("(\" \" {rule})?"));
        }
    }
    body.push(r#"(" " (temporal-pod | temporal-hhmm))?"#.to_owned());
    body.push("\"'\"".to_owned());
    rules.push(format!("during-lit ::= {}", body.join(" ")));
}

fn quoted_numbers<T: ToString>(values: &[T]) -> Vec<String> {
    values.iter().map(|v| gbnf_str(&v.to_string())).collect()
}

fn build_select_cols_rule(table: &crate::schema::TableDef) -> String {
    let items = table
        .columns
        .iter()
        .filter(|c| c.ty != ColType::Id)
        .map(|c| gbnf_str(&c.name))
        .collect::<Vec<_>>()
        .join(" | ");
    format!(r#""*" | ({items}) (", " ({items}))?"#)
}

fn build_aggregate_rule(table: &crate::schema::TableDef, binding: bool) -> String {
    let mut alts = vec![gbnf_str("count(*)")];
    for column in &table.columns {
        if binding && !column.bind_reduction {
            continue;
        }
        for op in column.reductions {
            alts.push(gbnf_str(&format!("{op}({})", column.name)));
        }
    }
    alts.join(" | ")
}

fn push_eval_expr_rules(suffix: &str, regs: &[&str], rules: &mut Vec<String>) {
    let mut atom_alts = Vec::new();
    atom_alts.extend(regs.iter().map(|r| (*r).to_owned()));
    atom_alts.push(format!("\"(\" eval-expr-{suffix} \")\""));
    atom_alts.push("\"today()\"".to_owned());
    atom_alts.push("\"date(\" temporal-point-lit \")\"".to_owned());
    atom_alts.push("\"days(\" during-lit \")\"".to_owned());
    atom_alts.push(format!(
        "\"weekday(\" (temporal-point-lit | eval-expr-{suffix}) \")\""
    ));
    atom_alts.push("num-lit \"%\"".to_owned());
    atom_alts.push("num-lit \" \" src-unit".to_owned());
    atom_alts.push("num-lit".to_owned());
    rules.push(format!("eval-atom-{suffix} ::= {}", atom_alts.join(" | ")));
    rules.push(format!("eval-unary-{suffix} ::= \"-\"? eval-atom-{suffix}"));
    rules.push(format!(
        "eval-mul-{suffix} ::= eval-unary-{suffix} ((\" * \" | \" / \") eval-unary-{suffix})*"
    ));
    rules.push(format!(
        "eval-add-{suffix} ::= eval-mul-{suffix} ((\" + \" | \" - \") eval-mul-{suffix})*"
    ));
    rules.push(format!(
        "eval-expr-{suffix} ::= eval-add-{suffix} (\" in \" dst-unit)?"
    ));
}

fn field_numbers(lexed: &LexedTurn, name: &str) -> String {
    if name == "priority" {
        let allowed: BTreeSet<&str> = lexed
            .converted_numbers("priority")
            .chain(lexed.numbers.iter().map(String::as_str))
            .filter(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_digit())
            .collect();
        if !allowed.is_empty() {
            return format!(
                "({})",
                allowed.into_iter().map(gbnf_str).collect::<Vec<_>>().join(" | ")
            );
        }
        return "[0-9]".to_owned();
    }
    let values: Vec<_> = lexed.converted_numbers(name).map(gbnf_str).collect();
    if values.is_empty() {
        "num-lit".to_owned()
    } else {
        format!("(num-lit | {})", values.join(" | "))
    }
}

fn push_measurement_select_rules(
    table: &crate::schema::TableDef,
    lexed: &LexedTurn,
    rules: &mut Vec<String>,
) {
    let prefix = gbnf_str(centraid_domain::chat_dialect::SELECT_PREFIX);
    let choices = |sum: bool| {
        centraid_domain::chat::CHAT_HEALTH_METRICS
            .iter()
            .filter(|code| {
                !sum || centraid_domain::chat::chat_metric(code)
                    .is_some_and(|metric| metric.additive())
            })
            .map(|code| gbnf_str(&format!("'{code}'")))
            .collect::<Vec<_>>()
            .join(" | ")
    };
    let columns = table
        .columns
        .iter()
        .map(|column| gbnf_str(&column.name))
        .collect::<Vec<_>>()
        .join(" | ");
    let number = field_numbers(lexed, "value");
    rules.extend([
        format!("cols-measurement ::= \"*\" | ({columns}) (\", \" ({columns}))?"),
        format!("measurement-code ::= {}", choices(false)),
        format!("measurement-additive ::= {}", choices(true)),
        r#"order-measurement ::= "day" | "value""#.to_owned(),
        r#"measurement-during ::= "during(" during-lit ")""#.to_owned(),
        r#"measurement-days ::= measurement-during | "(" measurement-during " OR " measurement-during (" OR " measurement-during)? ")""#.to_owned(),
        format!(r#"atom-measurement ::= "metric" " = " measurement-code | "day" cmp-ord at-expr | "value" cmp-ord {number} | measurement-days"#),
        format!(r#"measurement-filter ::= "day" cmp-ord at-expr | "value" cmp-ord {number} | measurement-days"#),
        r#"measurement-rest ::= (" AND " measurement-filter (" AND " measurement-filter (" AND " measurement-filter)?)?)?"#.to_owned(),
        r#"measurement-scope ::= " WHERE " "metric" " = " measurement-code measurement-rest"#.to_owned(),
        r#"measurement-where ::= (" WHERE " atom-measurement measurement-rest)?"#.to_owned(),
        r#"measurement-rows ::= (measurement-scope (" ORDER BY " order-measurement (" ASC" | " DESC"))? | measurement-where (" ORDER BY day " ("ASC" | "DESC"))?) (" LIMIT " limit-lit)?"#.to_owned(),
        r#"measurement-agg ::= "count(*)" " FROM measurement" measurement-where | ("min(value)" | "max(value)" | "avg(value)") " FROM measurement" measurement-scope | "sum(value)" " FROM measurement" " WHERE " "metric" " = " measurement-additive measurement-rest"#.to_owned(),
        format!(r#"select-measurement ::= {prefix} (cols-measurement " FROM measurement" measurement-rows | measurement-agg)"#),
        format!(r#"bselect-measurement ::= {prefix} ("value" " FROM measurement" measurement-rows | measurement-agg)"#),
    ]);
}

fn build_where_rules(
    table: &crate::schema::TableDef,
    lexed: &LexedTurn,
    enum_pool: &mut BTreeSet<(String, Vec<String>)>,
    focus_kind: Option<&str>,
    matches: &[VaultMatch],
    prev_results: &[VaultMatch],
    pools: &mut HandlePools,
) -> Vec<String> {
    let rid = gbnf_rule_id(&table.name);
    let mut atoms = Vec::new();
    if table.records() && table.primary_date.is_some() {
        atoms.push("\"during(\" during-lit \")\"".to_owned());
    }
    if table.records() && table.searchable {
        let about_handles =
            matching_handles_with_prev(matches, prev_results, |mk| about_accepts(table, mk));
        let about_rule = pools.intern_about(about_handles);
        atoms.push(format!("\"about(\" {about_rule} \")\""));
        atoms.push(format!("\"NOT about(\" {about_rule} \")\""));
    }
    if table.records() && table.supports_ref() {
        let tbl_handles = matching_handles_with_prev(matches, prev_results, |mk| mk == table.name);
        let tbl_allow_it = focus_kind.is_some_and(|fk| fk == table.name);
        let tbl_ref_rule = pools.intern_ref(tbl_handles, tbl_allow_it);
        atoms.push(tbl_ref_rule.clone());
        atoms.push(format!("\"NOT \" {tbl_ref_rule}"));
    }
    for col in &table.columns {
        let comparison = match col.filter {
            FilterOps::None => continue,
            FilterOps::Equal => r#"" = ""#,
            FilterOps::Equality => "cmp-eq",
            FilterOps::Range => "cmp-ord",
        };
        if col.null_test {
            atoms.push(format!(
                "{} (\" IS NULL\" | \" IS NOT NULL\")",
                gbnf_str(&col.name)
            ));
        }
        match col.ty {
            ColType::Id => {}
            ColType::Enum(vals) if !vals.is_empty() => {
                let erule = format!("col-enum-{rid}-{}", gbnf_rule_id(&col.name));
                let vec_vals: Vec<String> = vals.iter().map(|v| (*v).to_owned()).collect();
                enum_pool.insert((erule.clone(), vec_vals));
                atoms.push(format!("{} {comparison} {erule}", gbnf_str(&col.name)));
            }
            ColType::Bool => {
                atoms.push(format!("{} {comparison} bool-lit", gbnf_str(&col.name)));
            }
            ColType::Date => {
                atoms.push(format!("{} {comparison} at-expr", gbnf_str(&col.name)));
            }
            ColType::Money => {
                atoms.push(format!("{} {comparison} money-lit", gbnf_str(&col.name)));
            }
            ColType::Number => {
                atoms.push(format!(
                    "{} {comparison} {}",
                    gbnf_str(&col.name),
                    field_numbers(lexed, &col.name)
                ));
            }
            ColType::Text => {
                atoms.push(format!("{} {comparison} sql-str", gbnf_str(&col.name)));
            }
            ColType::LinkRef(targets) => {
                let accepts = |kind: &str| targets.contains(&kind);
                let link_handles = matching_handles_with_prev(matches, prev_results, accepts);
                let link_allow_it = focus_kind.is_some_and(accepts);
                let link_ref_rule = pools.intern_ref(link_handles, link_allow_it);
                atoms.push(format!("{} \" = \" {link_ref_rule}", gbnf_str(&col.name)));
            }
            ColType::Enum(_) => {}
        }
    }

    if !table.records() {
        return vec![
            format!("atom-{rid} ::= {}", atoms.join(" | ")),
            format!(r#"name-{rid} ::= "about(" sql-str ")" | ref-str"#),
            format!(
                r#"or-{rid} ::= "during(" during-lit ")" | name-{rid} (" AND " atom-{rid})? | atom-{rid} " AND " name-{rid}"#
            ),
        ];
    }
    let atom_rule = format!(
        "atom-{rid} ::= {} | \"(\" or-{rid} \")\"",
        atoms.join(" | ")
    );
    let and_rule = format!(
        "and-{rid} ::= atom-{rid} (\" AND \" atom-{rid})? (\" AND \" atom-{rid})? (\" AND \" atom-{rid})?"
    );
    let or_rule = format!("or-{rid} ::= and-{rid} (\" OR \" and-{rid})? (\" OR \" and-{rid})?");
    vec![atom_rule, and_rule, or_rule]
}

#[allow(clippy::too_many_arguments)]
fn build_do_rule_indexed(
    rule_name: &str,
    card_idx: usize,
    card: &ActionCard,
    step_idx: usize,
    bulk: bool,
    lexed: &LexedTurn,
    focus_kind: Option<&str>,
    matches: &[VaultMatch],
    prev_results: &[VaultMatch],
    pools: &mut HandlePools,
    rules: &mut Vec<String>,
) {
    if card.fields.is_empty() {
        rules.push(format!(
            "{rule_name} ::= {}",
            gbnf_str(&format!("{}()", card.op))
        ));
        return;
    }

    if card.op == "measurement.add" {
        let choices = |timed| {
            centraid_domain::chat::CHAT_HEALTH_METRICS
                .iter()
                .filter(|code| {
                    centraid_domain::chat::chat_metric(code)
                        .is_some_and(|metric| metric.timed == timed)
                })
                .map(|code| gbnf_str(code))
                .collect::<Vec<_>>()
                .join(" | ")
        };
        for (timed, field) in [(false, "day"), (true, "at")] {
            rules.push(format!(
                r#"{rule_name}-{field} ::= ({}) ", " "value" "=" {} (", " "{field}" "=" at-expr)?"#,
                choices(timed),
                field_numbers(lexed, "value")
            ));
        }
        rules.push(format!(
            r#"{rule_name} ::= "measurement.add(" "metric" "=" ({rule_name}-day | {rule_name}-at) ")""#
        ));
        return;
    }

    let argument_rule = argument_rule(&card.op);
    let mut req_parts = Vec::new();
    let mut opt_parts = Vec::new();
    let mut standalone = None;
    for (f_idx, f) in card.fields.iter().enumerate() {
        let val_rule = do_field_value_rule(
            &card.op,
            card_idx,
            f_idx,
            f,
            step_idx,
            bulk,
            lexed,
            focus_kind,
            matches,
            prev_results,
            pools,
        );
        let pair = format!("{} \"=\" {val_rule}", gbnf_str(&f.name));
        if matches!(argument_rule, ArgumentRule::Standalone(key) if f.name == key) {
            standalone = Some(pair.clone());
        }
        if f.required {
            req_parts.push(pair);
        } else {
            opt_parts.push((f.name.as_str(), pair));
        }
    }

    let mut suffix = None;
    let mut needed = None;
    for (j, (key, pair)) in opt_parts.iter().enumerate().rev() {
        let choice = match &suffix {
            Some(rest) => format!("{pair} (\", \" {rest})?"),
            None => pair.clone(),
        };
        if let ArgumentRule::AtLeastOne(keys) = argument_rule {
            let branch = if keys.contains(key) {
                Some(choice.clone())
            } else {
                needed.as_ref().map(|next| format!("{pair} \", \" {next}"))
            };
            if let Some(branch) = branch {
                let rule = format!("{rule_name}-need-{j}");
                let either = match &needed {
                    Some(next) => format!("{branch} | {next}"),
                    None => branch,
                };
                rules.push(format!("{rule} ::= {either}"));
                needed = Some(rule);
            }
        }
        let rule = format!("{rule_name}-opt-{j}");
        let either = match &suffix {
            Some(next) => format!("{choice} | {next}"),
            None => choice,
        };
        rules.push(format!("{rule} ::= {either}"));
        suffix = Some(rule);
    }

    let open = gbnf_str(&format!("{}(", card.op));
    let mut body = req_parts.join(" \", \" ");
    if let Some(needed) = needed {
        body = format!("{body} \", \" {needed}");
    } else if let Some(suffix) = suffix {
        body = if body.is_empty() {
            format!("({suffix})?")
        } else {
            format!("{body} (\", \" {suffix})?")
        };
    }
    if let Some(alternative) = standalone {
        body = format!("({body} | {alternative})");
    }
    rules.push(format!("{rule_name} ::= {open} {body} \")\""));
}

#[allow(clippy::too_many_arguments)]
fn do_field_value_rule(
    op: &str,
    card_idx: usize,
    f_idx: usize,
    field: &crate::manifest::FieldCard,
    step_idx: usize,
    bulk: bool,
    lexed: &LexedTurn,
    focus_kind: Option<&str>,
    matches: &[VaultMatch],
    prev_results: &[VaultMatch],
    pools: &mut HandlePools,
) -> String {
    if centraid_domain::chat::accepts_interval(op, &field.name) {
        return "(at-expr | interval-lit)".to_owned();
    }
    if op == "person.save_contact_point" && field.name == "kind" {
        return "contact-point-kind".to_owned();
    }
    match &field.field_type {
        FieldType::Enum(vals) => {
            if vals.is_empty() {
                "sql-str".to_owned()
            } else {
                format!("aenum-{card_idx}-{f_idx}")
            }
        }
        FieldType::Date => "at-expr".to_owned(),
        FieldType::Money => "money-lit".to_owned(),
        FieldType::Number => field_numbers(lexed, &field.name),
        FieldType::Bool => "bool-lit".to_owned(),
        FieldType::Text => "sql-str".to_owned(),
        FieldType::Phone => {
            if lexed.phones.is_empty() {
                "sql-str".to_owned()
            } else {
                "phone-lit".to_owned()
            }
        }
        FieldType::Email => {
            if lexed.emails.is_empty() {
                "sql-str".to_owned()
            } else {
                "email-lit".to_owned()
            }
        }
        FieldType::ContactValue => {
            let mut alts = vec!["sql-str"];
            if !lexed.phones.is_empty() {
                alts.push("phone-lit");
            }
            if !lexed.emails.is_empty() {
                alts.push("email-lit");
            }
            format!("({})", alts.join(" | "))
        }
        FieldType::TextList(_) => "str-list".to_owned(),
        FieldType::RefList(_) | FieldType::Splits(_) => {
            let key = if matches!(field.field_type, FieldType::Splits(_)) {
                "category_id"
            } else {
                &field.name
            };
            let handles = matching_handles_with_prev(matches, prev_results, |kind| {
                reference_accepts(op, key, kind)
            });
            let allow_it = focus_kind.is_some_and(|kind| reference_accepts(op, key, kind));
            let reference = pools.intern_ref(handles, allow_it);
            let row = if matches!(field.field_type, FieldType::Splits(_)) {
                format!(
                    r#""{{category_id=" {reference} ", amount=" num-lit ", flow=" ("in" | "out") (", memo=" sql-str)? "}}""#
                )
            } else {
                reference
            };
            format!(r#""[" {row} (", " {row})* "]""#)
        }
        FieldType::EntityRef | FieldType::Set => {
            if field.name == "section_id" {
                return "ref-str".to_owned();
            }
            let handles = matching_handles_with_prev(matches, prev_results, |mk| {
                reference_accepts(op, &field.name, mk)
            });
            let allow_it = focus_kind.is_some_and(|fk| reference_accepts(op, &field.name, fk));
            let ref_rule = pools.intern_ref(handles, allow_it);
            let mut alts = vec![ref_rule];
            if step_idx >= 1 {
                alts.push("\"$1\"".to_owned());
            }
            if step_idx >= 2 {
                alts.push("\"$2\"".to_owned());
            }
            if bulk && (field.name == "id" || field.name == "ids") {
                alts.push("id-subquery".to_owned());
            }
            if alts.len() == 1 {
                alts.pop().unwrap()
            } else {
                format!("({})", alts.join(" | "))
            }
        }
    }
}

pub(crate) fn gbnf_rule_id(s: &str) -> String {
    s.replace('_', "-")
}

pub(crate) fn gbnf_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gbnf_compiles_with_valid_rules_and_root() {
        let schema = AssistSchema::compiled();
        let lexed = LexedTurn::extract("what is 18 percent of 2450", &[], None);
        let matches = vec![
            VaultMatch {
                handle: "@m1".to_owned(),
                kind: "person".to_owned(),
                entity_id: "p1".to_owned(),
                title: "Ada".to_owned(),
                detail: String::new(),
                overlap_words: Vec::new(),
            },
            VaultMatch {
                handle: "@m2".to_owned(),
                kind: "album".to_owned(),
                entity_id: "a1".to_owned(),
                title: "Goa".to_owned(),
                detail: String::new(),
                overlap_words: Vec::new(),
            },
        ];
        let gbnf = compile_gbnf(schema, &lexed, &[], None, &matches);
        assert!(gbnf.contains("root ::="));
        assert!(gbnf.contains("select-task ::="));
        assert!(gbnf.contains("eval-stmt ::="));
        assert!(gbnf.contains("do-call ::="));
        assert!(gbnf.contains("temporal-lit ::="));
        assert!(gbnf.contains("interval-lit ::="));
        assert!(gbnf.contains("limit-lit ::="));
        assert!(gbnf.contains("clashes_at("));
        assert!(gbnf.contains("\" IS NULL\" | \" IS NOT NULL\""));
        assert!(gbnf.contains("\"NOT about(\" about-s"));
        assert!(gbnf.contains("\"@m1\""));
        assert!(gbnf.contains("\"@m2\""));
        assert!(gbnf.contains("\"18\""));
        assert!(gbnf.contains("\"2450\""));
        assert!(
            gbnf.contains(
                r#"contact-point-kind ::= "'phone'" | "'email'" | "'address'" | "'url'" | "'handle'" | "'social'" | "'im'""#
            ),
            "{gbnf}"
        );
        assert!(gbnf.contains(r#""kind" "=" contact-point-kind"#), "{gbnf}");
        assert!(
            gbnf.contains(r#""splits" "=" "[" "{category_id=""#),
            "{gbnf}"
        );
    }

    #[test]
    fn since_month_and_in_future_free_at_gbnf() {
        let schema = AssistSchema::compiled();
        let since_lex = LexedTurn::extract("how much have i spent since november", &[], None);
        let since_gbnf = compile_gbnf(schema, &since_lex, &[], None, &[]);
        assert!(
            since_gbnf.contains(r#"during-lit ::= "'" ("since ")? during-month"#),
            "{since_gbnf}"
        );
        assert!(
            since_gbnf.contains(r#"during-month ::= "november""#),
            "{since_gbnf}"
        );

        let plain_lex = LexedTurn::extract("how much did i spend in november", &[], None);
        let plain_gbnf = compile_gbnf(schema, &plain_lex, &[], None, &[]);
        assert!(
            plain_gbnf.contains(r#"during-lit ::= "'" during-month"#),
            "{plain_gbnf}"
        );
        assert!(!plain_gbnf.contains(r#"("since ")?"#), "{plain_gbnf}");

        let in_lex = LexedTurn::extract("am i free in 2 hours", &[], None);
        let in_gbnf = compile_gbnf(schema, &in_lex, &[], None, &[]);
        assert!(in_gbnf.contains("temporal-in-future"), "{in_gbnf}");
        assert!(
            in_gbnf.contains("temporal-rolling | temporal-since | temporal-in-future |"),
            "{in_gbnf}"
        );
    }

    #[test]
    fn prev_results_prev_val_and_locker_wall_in_gbnf() {
        let schema = AssistSchema::compiled();
        let lexed = LexedTurn::extract("mark it done and add 10%", &[], None);
        let prev_results = vec![VaultMatch {
            handle: "@r1".to_owned(),
            kind: "task".to_owned(),
            entity_id: "t1".to_owned(),
            title: "Pay rent".to_owned(),
            detail: String::new(),
            overlap_words: Vec::new(),
        }];
        let gbnf = compile_gbnf_with_prev(schema, &lexed, &[], None, &[], &prev_results, true);
        assert!(gbnf.contains("\"@r1\""), "{gbnf}");
        assert!(gbnf.contains("\"$prev\""), "{gbnf}");
        assert!(gbnf.contains("OPEN(\\\"locker.wall\\\")"), "{gbnf}");

        let no_prev = compile_gbnf(schema, &lexed, &[], None, &[]);
        assert!(!no_prev.contains("\"$prev\""), "{no_prev}");
        assert!(!no_prev.contains("\"@r1\""), "{no_prev}");
    }

    #[test]
    fn read_and_write_numbers_use_only_conversions_for_the_current_field() {
        let lexed = LexedTurn::extract("ran 5 km in 25 min", &[], None);
        let grammar = compile_gbnf(AssistSchema::compiled(), &lexed, &[], None, &[]);
        for (field, value) in [("distance_m", "5000"), ("moving_s", "1500")] {
            for operator in [r#""=""#, "cmp-ord"] {
                let expected = format!(r#""{field}" {operator} (num-lit | "{value}")"#);
                assert!(grammar.contains(&expected), "{expected}");
            }
            let numbers = grammar
                .lines()
                .find(|line| line.starts_with("num-lit ::="))
                .unwrap();
            assert!(!numbers.contains(value));
        }
    }

    #[test]
    fn grammar_keeps_each_write_inside_its_field_set() {
        let schema = AssistSchema::compiled();
        let lexed = LexedTurn::extract("change a reminder", &[], None);
        let grammar = compile_gbnf(schema, &lexed, &[], None, &[]);
        let lines_for = |op: &str| {
            let open = format!(" ::= \"{op}(\"");
            let rule = grammar
                .lines()
                .find_map(|line| line.split_once(&open).map(|(head, _)| head))
                .unwrap();
            grammar
                .lines()
                .filter(|line| {
                    line.strip_prefix(rule)
                        .is_some_and(|s| s.starts_with(" ::=") || s.starts_with('-'))
                })
                .collect::<Vec<_>>()
                .join("\n")
        };
        for (table, key) in [
            ("account", "balance"),
            ("budget", "spent"),
            ("budget", "remaining"),
            ("txn", "transfer"),
            ("task", "repeating"),
            ("event", "repeating"),
            ("person", "last_touch_at"),
        ] {
            assert!(build_select_cols_rule(schema.table(table).unwrap()).contains(&gbnf_str(key)));
            let mut checked = 0;
            for card in schema
                .actions
                .iter()
                .filter(|a| a.op.split_once('.').is_some_and(|(kind, _)| kind == table))
            {
                assert!(
                    !lines_for(&card.op).contains(&format!("{} \"=\"", gbnf_str(key))),
                    "{}.{key}",
                    card.op
                );
                checked += 1;
            }
            assert!(checked > 0, "{table}");
        }
        for op in ["txn.add", "txn.edit"] {
            assert!(lines_for(op).contains(r#""flow" "=""#));
        }
        for action in &schema.actions {
            let own = lines_for(&action.op);
            for field in &action.fields {
                assert!(
                    own.contains(&format!("{} \"=\"", gbnf_str(&field.name))),
                    "{}.{}",
                    action.op,
                    field.name
                );
            }
        }
        assert!(!lines_for("note.edit").contains("\"body\""));
        assert!(lines_for("note.add").contains("\"body\""));
        assert!(!lines_for("task.add").contains("\"shift\""));
        assert!(!lines_for("task.edit").contains("\"shift\""));
        assert!(!lines_for("task.add").contains("interval-lit"));
        assert!(lines_for("task.edit").contains("interval-lit"));
        assert!(lines_for("event.edit").contains("interval-lit"));
        assert!(lines_for("budget.set").contains("-need-"));
    }

    #[test]
    fn priority_field_numbers_restrict_to_grounded_digits() {
        let low = LexedTurn::extract("low priority tasks", &[], None);
        assert_eq!(field_numbers(&low, "priority"), "(\"7\")");
        let clear = LexedTurn::extract("clear priority on dentist", &[], None);
        assert_eq!(field_numbers(&clear, "priority"), "(\"0\")");
        let open = LexedTurn::extract("show my open reminders", &[], None);
        assert_eq!(field_numbers(&open, "priority"), "[0-9]");
    }
}
