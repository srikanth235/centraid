use std::borrow::Cow;

use centraid_assist::ast::DoValue;
use centraid_assist::ground::VaultMatch;
use centraid_assist::manifest::ActionCard;
use centraid_assist::math::{Decimal, DimUnit};
use centraid_assist::schema::{AssistSchema, canonicalize_action_fields, validate_arguments};
use centraid_domain::chat::write_field;

use super::{ArgSpec, TargetSpec, sq};
use crate::worlds::SeededWorld;

pub(super) fn items<const N: usize>(entries: [&str; N]) -> String {
    DoValue::StrList(entries.map(str::to_owned).into()).to_string()
}

impl ArgSpec {
    fn field(&self) -> &'static str {
        match self {
            Self::Raw(field, _)
            | Self::Measured(field, ..)
            | Self::EntityRef { field, .. }
            | Self::ListRef { field, .. } => field,
        }
    }

    fn value(&self, op: &str, matches: &[VaultMatch]) -> Result<Cow<'_, str>, String> {
        let (kind, item, fallback) = match self {
            Self::Raw(_, value) => return Ok(Cow::Borrowed(value)),
            Self::Measured(field, value, unit) => {
                let target = write_field(op, field)
                    .and_then(|f| f.unit)
                    .and_then(DimUnit::parse)
                    .ok_or_else(|| format!("missing physical unit on {op}.{field}"))?;
                let input = Decimal::from_u64(u64::try_from(*value).map_err(|e| e.to_string())?);
                let converted = unit.convert_value(input, target)?;
                let whole = converted
                    .checked_i64_rounded()
                    .filter(|n| Decimal::from_i64(*n) == converted)
                    .ok_or_else(|| format!("inexact integer on {op}.{field}"))?;
                return Ok(Cow::Owned(whole.to_string()));
            }
            Self::EntityRef {
                kind,
                item,
                fallback_name,
                ..
            } => (kind, item, fallback_name.as_deref()),
            Self::ListRef {
                kind,
                item,
                fallback_name,
                ..
            } => (kind, item, Some(fallback_name.as_str())),
        };
        SeededWorld::find_match_handle(matches, kind, item)
            .map(|handle| format!("ref({handle})"))
            .or_else(|| fallback.map(|name| format!("ref({})", sq(name))))
            .map(Cow::Owned)
            .ok_or_else(|| format!("unresolved_match:{op}"))
    }
}

fn bind(card: &ActionCard, args: &mut [ArgSpec]) -> Result<(), String> {
    let mut next = 0;
    for field in &card.fields {
        if let Some(index) = args[next..]
            .iter()
            .position(|arg| arg.field() == field.name)
        {
            args.swap(next, next + index);
            next += 1;
        }
    }
    if let Some(arg) = args.get(next) {
        return Err(format!(
            "{} unknown or duplicate field {}",
            card.op,
            arg.field()
        ));
    }
    validate_arguments(card, &args.iter().map(ArgSpec::field).collect())
}

fn action<'a>(schema: &'a AssistSchema, op: &str) -> Result<&'a ActionCard, String> {
    schema
        .action(op)
        .ok_or_else(|| format!("missing action {op} in AssistSchema"))
}

pub(super) fn prepare(schema: &AssistSchema, target: &mut TargetSpec) -> Result<(), String> {
    match target {
        TargetSpec::Do { op, args } => bind(action(schema, op)?, args)?,
        TargetSpec::MultiDo(steps) => {
            for step in steps {
                bind(action(schema, step.op)?, &mut step.args)?;
            }
        }
        TargetSpec::Fixed(_) | TargetSpec::SelectMatch { .. } => {}
    }
    Ok(())
}

pub(super) fn emit_call(
    op: &str,
    args: &[ArgSpec],
    matches: &[VaultMatch],
) -> Result<String, String> {
    let mut call = format!("{op}(");
    for (position, arg) in args.iter().enumerate() {
        let value = arg.value(op, matches)?;
        if position > 0 {
            call.push_str(", ");
        }
        call.push_str(arg.field());
        call.push('=');
        if write_field(op, arg.field())
            .is_some_and(|f| matches!(f.ty, centraid_domain::action::SemanticType::RefList(_)))
        {
            call.push('[');
            call.push_str(&value);
            call.push(']');
        } else {
            call.push_str(&value);
        }
    }
    call.push(')');
    Ok(call)
}

fn fixed<const N: usize>(
    card: &ActionCard,
    fields: [(&'static str, String); N],
) -> Result<String, String> {
    let mut args = fields.map(|(name, value)| ArgSpec::Raw(name, value));
    bind(card, &mut args)?;
    let call = emit_call(&card.op, &args, &[])?;
    Ok(format!("do({call})"))
}

pub(super) fn write<const N: usize>(
    schema: &AssistSchema,
    op: &str,
    fields: [(&'static str, String); N],
) -> Result<String, String> {
    fixed(action(schema, op)?, fields)
}

pub(super) fn synthetic<const N: usize>(
    text: String,
    mut card: ActionCard,
    fields: [(&'static str, String); N],
) -> Result<(String, ActionCard, String), String> {
    canonicalize_action_fields(&mut card);
    let ir = fixed(&card, fields)?;
    Ok((text, card, ir))
}

#[cfg(test)]
mod tests {
    use centraid_assist::gbnf::compile_gbnf;
    use centraid_assist::lex::LexedTurn;
    use centraid_assist::parse::{parse_statement, validate_statement};

    use super::*;
    use crate::gbnf::gbnf_accepts;
    use crate::planner::{StepSpec, resolve_target_ir};

    #[test]
    fn every_enrolled_write_rejects_a_renamed_field() {
        let schema = AssistSchema::compiled();
        let actions = centraid_domain::chat::writes();
        assert_eq!(schema.actions.len(), actions.len());
        for op in actions {
            let card = action(schema, &op.op).expect("enrolled write");
            assert_eq!(card.command, op.decl.command);
            let mut args: Vec<_> = op
                .fields
                .iter()
                .rev()
                .map(|field| ArgSpec::Raw(field.name, String::new()))
                .collect();
            bind(card, &mut args).expect("declared fields");
            assert_eq!(args.len(), card.fields.len());
            for (index, arg) in args.iter().enumerate() {
                let name = arg.field();
                assert_eq!(name, card.fields[index].name);
                let input = op
                    .decl
                    .input
                    .iter()
                    .find(|f| f.name == name)
                    .expect("a vault field");
                assert!(
                    !input.minted && !input.screen && !name.ends_with("_minor"),
                    "{}.{name}",
                    op.op
                );
                if input.money {
                    assert_eq!(op.fields[index].unit, Some("major"));
                }
                let mut changed = card.clone();
                changed.fields[index].name.push('_');
                assert!(
                    bind(&changed, &mut args.clone()).is_err(),
                    "{}.{name}",
                    op.op
                );
            }
        }
    }

    #[test]
    fn checklist_targets_keep_separate_items_for_every_operation() {
        let schema = AssistSchema::compiled();
        let lexed = LexedTurn::extract("stationery", &[], None);
        let grammar = compile_gbnf(schema, &lexed, &[], None, &[]);
        for op in ["note.append", "note.toggle_item", "note.remove_item"] {
            let ir = write(
                schema,
                op,
                [
                    ("items", items(["Paper, A4", "Gel pens"])),
                    ("id", "ref('Stationery')".into()),
                ],
            )
            .expect("checklist edit");
            assert_eq!(
                ir,
                format!("do({op}(id=ref('Stationery'), items=['Paper, A4', 'Gel pens']))")
            );
            let parsed = parse_statement(&ir).expect("parse");
            validate_statement(&parsed, schema).expect("validate");
            assert!(gbnf_accepts(&grammar, &ir), "{ir}");
            assert!(!gbnf_accepts(
                &grammar,
                &ir.replace("['Paper, A4', 'Gel pens']", "'Paper, A4, Gel pens'")
            ));
        }
    }

    #[test]
    fn workout_targets_use_the_unit_of_each_declared_field() {
        let schema = AssistSchema::compiled();
        let lexed = LexedTurn::extract("today 5 km in 25 minutes", &[], None);
        let grammar = compile_gbnf(schema, &lexed, &[], None, &[]);
        for (op, key, value) in [
            ("workout.add", "starts", "at('today')"),
            ("workout.edit", "id", "ref('Run')"),
        ] {
            let mut target = TargetSpec::Do {
                op,
                args: vec![
                    ArgSpec::Measured("moving_s", 25, DimUnit::Min),
                    ArgSpec::Measured("distance_m", 5, DimUnit::Km),
                    ArgSpec::Raw(key, value.into()),
                ],
            };
            prepare(schema, &mut target).expect("bind");
            let ir = resolve_target_ir(&target, &[]).expect("emit");
            assert_eq!(
                ir,
                format!("do({op}({key}={value}, distance_m=5000, moving_s=1500))")
            );
            validate_statement(&parse_statement(&ir).expect("parse"), schema).expect("validate");
            assert!(gbnf_accepts(&grammar, &ir), "{ir}");
            assert!(!gbnf_accepts(&grammar, &ir.replace("5000", "1500")));
            for wrong in [DimUnit::Min, DimUnit::Cm] {
                assert!(
                    ArgSpec::Measured("distance_m", 1, wrong)
                        .value(op, &[])
                        .is_err()
                );
            }
        }
    }

    #[test]
    fn fixed_and_chained_writes_follow_the_same_schema_order() {
        let schema = AssistSchema::compiled();
        let fields = [
            ("match_text", "'Corner'".to_owned()),
            ("category_id", "ref('Food')".to_owned()),
            ("match_mode", "contains".to_owned()),
        ];
        let target = write(schema, "rule.add", fields.clone()).expect("write");
        assert_eq!(
            target,
            "do(rule.add(category_id=ref('Food'), match_mode=contains, match_text='Corner'))"
        );
        let mut chain = TargetSpec::MultiDo(vec![
            StepSpec {
                op: "rule.add",
                args: fields
                    .into_iter()
                    .map(|(k, v)| ArgSpec::Raw(k, v))
                    .collect(),
            },
            StepSpec {
                op: "rule.edit",
                args: vec![
                    ArgSpec::Raw("enabled", "false".into()),
                    ArgSpec::Raw("id", "$1".into()),
                ],
            },
        ]);
        prepare(schema, &mut chain).expect("bind");
        let chained = resolve_target_ir(&chain, &[]).expect("chain");
        assert_eq!(
            chained,
            "do(rule.add(category_id=ref('Food'), match_mode=contains, match_text='Corner'), rule.edit(id=$1, enabled=false))"
        );
        let mut changed = schema.clone();
        changed
            .actions
            .iter_mut()
            .find(|a| a.op == "rule.add")
            .expect("rule")
            .fields
            .reverse();
        assert_eq!(
            write(
                &changed,
                "rule.add",
                [
                    ("category_id", "ref('Food')".into()),
                    ("match_mode", "contains".into()),
                    ("match_text", "'Corner'".into())
                ]
            )
            .expect("changed order"),
            "do(rule.add(match_text='Corner', match_mode=contains, category_id=ref('Food')))"
        );
    }

    #[test]
    fn generated_targets_satisfy_the_runtime_parser_and_grammar() {
        let schema = AssistSchema::compiled();
        let lexed = LexedTurn::extract("today 10 march 7 Food 3 Coffee", &[], None);
        let grammar = compile_gbnf(schema, &lexed, &[], None, &[]);
        for target in [
            write(schema, "task.add", [("due", "at('today')".into())]),
            write(
                schema,
                "account.edit",
                [
                    ("opening_on", "at('today')".into()),
                    ("opening", "10".into()),
                    ("id", "ref('Checking')".into()),
                ],
            ),
            write(
                schema,
                "budget.set",
                [
                    ("carry", "false".into()),
                    ("month", "at('march')".into()),
                    ("category_id", "ref('Food')".into()),
                ],
            ),
            write(
                schema,
                "checkpoint.add",
                [
                    ("balance", "10".into()),
                    ("account_id", "ref('Checking')".into()),
                ],
            ),
            write(
                schema,
                "photo.edit",
                [
                    ("place_id", "ref('Market')".into()),
                    ("id", "ref('Lunch')".into()),
                ],
            ),
            write(
                schema,
                "txn.split",
                [
                    ("splits", "[{category_id=ref('Food'), amount=7, flow=out}, {category_id=ref('Coffee'), amount=3, flow=out}]".into()),
                    ("id", "ref('Lunch')".into()),
                ],
            ),
        ] {
            let ir = target.expect("write");
            let parsed = parse_statement(&ir).expect("parse");
            validate_statement(&parsed, schema).expect("validate");
            assert!(gbnf_accepts(&grammar, &ir), "{ir}");
        }
    }

    #[test]
    fn money_keeps_decimal_digits_and_names_the_direction() {
        let schema = AssistSchema::compiled();
        let lexed = LexedTurn::extract("Food $10.50", &[], None);
        let grammar = compile_gbnf(schema, &lexed, &[], None, &[]);
        let title = ("title", "'Food'".to_owned());
        let amount = ("amount", "10.50".to_owned());
        for flow in ["in", "out"] {
            let statement = write(
                schema,
                "txn.add",
                [("flow", flow.to_owned()), title.clone(), amount.clone()],
            )
            .expect("txn");
            assert_eq!(
                statement,
                format!("do(txn.add(title='Food', amount=10.50, flow={flow}))")
            );
            validate_statement(&parse_statement(&statement).expect("parse"), schema)
                .expect("validate");
            assert!(gbnf_accepts(&grammar, &statement));
        }
        assert!(write(schema, "txn.add", [title, amount]).is_err());
        let correction = write(
            schema,
            "txn.edit",
            [("amount", "10.50".into()), ("id", "ref('Food')".into())],
        )
        .expect("amount correction keeps the flow");
        assert!(gbnf_accepts(&grammar, &correction));
    }

    #[test]
    fn generated_money_writes_round_trip_through_preview_commit_and_undo() {
        use centraid_assist::model::CancelFlag;
        use centraid_assist::state::SessionState;
        use centraid_assist::turn::{CommitOutcome, TurnEngine, TurnOutcome};
        use centraid_core::api_proto::value::Kind;
        use centraid_vault::{CommandStatus, Ids, SeededIds, commands::money};
        use serde_json::json;

        let world = crate::worlds::seed_world(0).expect("synthetic training vault");
        let ids = SeededIds::new("decimal test");
        for (currency, amount, minor) in [
            ("JPY", "19", 19),
            ("USD", "19.05", 1905),
            ("KWD", "19.005", 19005),
        ] {
            let account = ids.next();
            let title = format!("Travel {currency}");
            let add = world.core.command(
                "account.add",
                &json!({"id": account, "title": title, "type":"checking", "currency":currency, "opening":"0"}),
                &ids.next(),
            ).expect("account");
            assert_eq!(add.status, CommandStatus::Executed);
            let balance = || {
                world
                    .core
                    .with_vault(|vault| {
                        Ok(vault.read(|conn| money::balance_on(conn, &account, "2030-01-01"))?)
                    })
                    .expect("read balance")
                    .expect("account")
            };
            for (flow, verb, expected) in [("in", "received", minor), ("out", "paid", -minor)] {
                let query = format!("I {verb} {amount} for postage on {title} today");
                let ir = write(
                    AssistSchema::compiled(),
                    "txn.add",
                    [
                        ("account_id", format!("ref({})", sq(&title))),
                        ("title", sq("postage")),
                        ("amount", amount.to_owned()),
                        ("flow", flow.to_owned()),
                        ("posted_on", "at('today')".into()),
                    ],
                )
                .expect("write");
                let outcome = TurnEngine::compiled()
                    .run_turn(
                        &crate::planner::StaticModel { text: ir },
                        &world.door,
                        &mut SessionState::default(),
                        &query,
                        &[],
                        None,
                        "UTC",
                        CancelFlag::new(),
                        &mut |_| {},
                    )
                    .expect("route");
                let TurnOutcome::Answered {
                    pending: Some(proposal),
                    ..
                } = outcome
                else {
                    panic!("no preview for {currency} {flow}: {outcome:?}");
                };
                assert!(proposal.ready, "{proposal:?}");
                assert_eq!(balance(), 0);
                let committed = world
                    .door
                    .commit_pending_detailed(&proposal, "UTC")
                    .expect("confirm");
                assert!(matches!(committed.outcome, CommitOutcome::Applied { .. }));
                assert_eq!(balance(), expected);
                assert!(committed.complete_undo);
                assert_eq!(committed.undo.len(), 1);
                let undo = &committed.undo[0];
                assert_eq!(undo.action, "history.restore_many");
                let Some(Kind::Text(items)) = &undo.input["trash_items"].kind else {
                    panic!("missing transaction undo receipt")
                };
                let rows: serde_json::Value = serde_json::from_str(items).expect("undo items");
                let reverted = world
                    .core
                    .command(&undo.action, &json!({"trash_items": rows}), &ids.next())
                    .expect("undo");
                assert_eq!(reverted.status, CommandStatus::Executed);
                assert_eq!(balance(), 0);
            }
        }
    }

    #[test]
    fn invalid_templates_fail_before_sampling() {
        let schema = AssistSchema::compiled();
        let id = ("id", "ref('Checking')".to_owned());
        assert!(write(schema, "unknown.add", []).is_err());
        assert!(write(schema, "account.edit", [("title", "'Other'".into())]).is_err());
        assert!(write(schema, "account.edit", [id.clone(), id.clone()]).is_err());
        assert!(write(schema, "account.edit", [id, ("balance", "10".into())]).is_err());
        assert!(
            write(
                schema,
                "budget.set",
                [
                    ("month", "at('march')".into()),
                    ("category_id", "ref('Food')".into())
                ]
            )
            .is_err()
        );
        let mut target = TargetSpec::MultiDo(vec![
            StepSpec {
                op: "task.add",
                args: vec![ArgSpec::Raw("title", "'Lunch'".into())],
            },
            StepSpec {
                op: "task.edit",
                args: vec![
                    ArgSpec::Raw("id", "$1".into()),
                    ArgSpec::Raw("unknown", "1".into()),
                ],
            },
        ]);
        assert!(prepare(schema, &mut target).is_err());
    }

    #[test]
    fn txn_references_and_split_memos_round_trip_apostrophes() {
        let schema = AssistSchema::compiled();
        let lexed = LexedTurn::extract("Joe's café 7.53 and 2", &[], None);
        let grammar = compile_gbnf(schema, &lexed, &[], None, &[]);
        let statement = "do(txn.split(id=ref('Joe''s café'), splits=[{category_id=ref('Children''s books'), amount=7.53, flow=out, memo='Sam''s book'}, {category_id=ref('Travel'), amount=2, flow=out}]))";
        let parsed = parse_statement(statement).unwrap();
        validate_statement(&parsed, schema).unwrap();
        assert_eq!(parsed.to_string(), statement);
        assert!(gbnf_accepts(&grammar, statement));
        for malformed in ["Joe's", "Joe'''s", "Joe\\'s"] {
            assert!(!gbnf_accepts(
                &grammar,
                &statement.replace("Joe''s", malformed)
            ));
        }
    }

    #[test]
    fn measurement_grammar_pairs_the_date_and_reductions_with_the_metric() {
        use centraid_domain::chat::{CHAT_HEALTH_METRICS, chat_metric};
        use centraid_domain::chat_dialect::{select_cols, select_where};

        let schema = AssistSchema::compiled();
        let lexed = LexedTurn::extract("72 today at 07:30", &[], None);
        let grammar = compile_gbnf(schema, &lexed, &[], None, &[]);
        let check = |statement: &str, expected| {
            let parsed = parse_statement(statement).unwrap();
            assert_eq!(
                validate_statement(&parsed, schema).is_ok(),
                expected,
                "{statement}"
            );
            assert_eq!(gbnf_accepts(&grammar, statement), expected, "{statement}");
        };
        for code in CHAT_HEALTH_METRICS {
            let spec = chat_metric(code).unwrap();
            for (field, time, timed) in [("at", "today 07:30", true), ("day", "today", false)] {
                check(
                    &format!("do(measurement.add(metric={code}, value=72, {field}=at('{time}')))"),
                    timed == spec.timed,
                );
            }
            check(
                &format!("do(measurement.clear(metric={code}))"),
                !spec.timed,
            );
            let query = |cols: &str, extra: &str| {
                select_where(cols, "measurement", &format!("metric = '{code}'{extra}"))
            };
            check(&query("sum(value)", ""), spec.additive());
            check(&query("avg(value)", " AND during('today')"), true);
            check(&query("*", " ORDER BY value DESC LIMIT 1"), true);
            check(&query("day, value", " ORDER BY day ASC"), true);
        }
        for invalid in [
            select_cols("sum(value)", "measurement"),
            select_cols("*", "measurement ORDER BY value ASC"),
            select_where("*", "measurement", "metric = 'blood_pressure'"),
            "do(measurement.add(metric=water_ml, value=72))".to_owned(),
            "do(measurement.add(metric=weight_kg, value=72, day=at('today'), at=at('today 07:30')))".to_owned(),
        ] {
            check(&invalid, false);
        }
    }

    #[test]
    fn weight_readings_ground_undated_and_clock_timed_targets() {
        use centraid_assist::exec::SlotValue;
        use centraid_assist::model::CancelFlag;
        use centraid_assist::state::SessionState;
        use centraid_assist::turn::{TurnEngine, TurnOutcome};

        let schema = AssistSchema::compiled();
        let world = crate::worlds::seed_world(0).expect("synthetic training vault");
        let check = |query: &str, ir: String, expect_at: bool| {
            let parsed = parse_statement(&ir).expect("parse");
            validate_statement(&parsed, schema).expect("validate");
            let lexed = LexedTurn::extract(query, &[], None);
            let grammar = compile_gbnf(schema, &lexed, &[], None, &[]);
            assert!(gbnf_accepts(&grammar, &ir), "{query}: {ir}");
            let outcome = TurnEngine::compiled()
                .run_turn(
                    &crate::planner::StaticModel { text: ir.clone() },
                    &world.door,
                    &mut SessionState::default(),
                    query,
                    &[],
                    None,
                    "UTC",
                    CancelFlag::new(),
                    &mut |_| {},
                )
                .expect("route");
            let TurnOutcome::Answered {
                pending: Some(proposal),
                ..
            } = outcome
            else {
                panic!("no preview for {query} ({ir}): {outcome:?}");
            };
            assert!(proposal.ready, "{proposal:?}");
            assert_eq!(proposal.calls[0].op, "measurement.add");
            if expect_at {
                assert!(
                    matches!(proposal.calls[0].slots.get("at"), Some(SlotValue::Text(s)) if s.ends_with('Z')),
                    "{query}: {:?}",
                    proposal.calls[0].slots.get("at")
                );
            }
        };

        let undated_ir = write(
            schema,
            "measurement.add",
            [("metric", "weight_kg".into()), ("value", "71.8".into())],
        )
        .expect("undated weight");
        check("Enter 71.8 kg for today's weigh-in.", undated_ir, false);

        for (when_txt, when_ir) in crate::planner::WEIGHT_TIMES {
            let query = format!("Record my weight as 72 kg {when_txt}.");
            let timed_ir = write(
                schema,
                "measurement.add",
                [
                    ("metric", "weight_kg".into()),
                    ("value", "72".into()),
                    ("at", format!("at('{when_ir}')")),
                ],
            )
            .expect("timed weight");
            check(&query, timed_ir, true);
        }
    }
}
