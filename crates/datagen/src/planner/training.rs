use centraid_assist::ground::VaultMatch;
use centraid_assist_eval::Slice;
use centraid_domain::chat_dialect::select_where;

use super::{
    ArgSpec, CATS, Candidate, MONTHS, NEW_EVENTS_TRAIN, NEW_ITEMS, NEW_TASKS_TRAIN, SeededRng,
    SeededWorld, Split, StepSpec, TargetSpec, WEEKDAYS, amt_text, corpus, fill, pick, sample, sq,
    writes,
};

fn question(family: &str, vars: &[(&str, &str)], rng: &mut SeededRng) -> String {
    fill(corpus::bank().pick(family, Split::Train, rng), vars)
}

pub(super) fn extend(
    candidates: &mut Vec<Candidate>,
    worlds: &[SeededWorld],
    rng: &mut SeededRng,
    rounds: usize,
) {
    for cf_idx in 0..rounds {
        let wi = rng.gen_range(worlds.len());
        let w = &worlds[wi];
        let people: Vec<_> = w
            .spec
            .people
            .iter()
            .filter(|person| !person.trashed && !person.title.starts_with(&w.spec.twin_first))
            .filter_map(|person| w.entities.by_key.get(&person.key))
            .collect();
        let person = *pick(&people, rng);
        let album = pick(&w.entities.album_ids, rng);
        let rule = pick(&w.entities.rule_ids, rng);
        for (family, slot, table, item, columns, predicate) in [
            (
                "read_person_met",
                "p",
                "person",
                person,
                "met",
                "about({h})",
            ),
            ("read_album_named", "album", "album", album, "*", "ref({h})"),
            ("read_rule_merchant", "shop", "rule", rule, "*", "ref({h})"),
        ] {
            let text = question(family, &[(slot, &item.title)], rng);
            let target = TargetSpec::SelectMatch {
                table,
                cols: columns,
                kind: table,
                item: item.clone(),
                template: predicate.to_owned(),
                fallback_ref_in_text: Some(item.title.clone()),
            };
            candidates.push(sample(rng, Slice::S1, wi, text, target, family));
        }
        let (wd, day) = *pick(WEEKDAYS, rng);
        let (month, period) = *pick(MONTHS, rng);
        let (category, canonical) = *pick(CATS, rng);
        let account = pick(&w.entities.account_ids, rng);
        for (family, cols, filter) in [
            (
                "read_txn_since_weekday",
                "sum(amount)",
                format!("flow = 'out' AND during('since {day}')"),
            ),
            (
                "read_month_transfers",
                "*",
                format!("transfer = true AND during('{period}')"),
            ),
            (
                "read_spend_without_transfers",
                "sum(amount)",
                format!("flow = 'out' AND during('{period}')"),
            ),
            (
                "read_category_month",
                "sum(amount)",
                format!(
                    "flow = 'out' AND about({}) AND during('{period}')",
                    sq(canonical)
                ),
            ),
            (
                "read_income_account",
                "sum(amount)",
                format!(
                    "flow = 'in' AND account_id = ref({}) AND during('{period}')",
                    sq(&account.title)
                ),
            ),
        ] {
            let text = question(
                family,
                &[
                    ("wd", wd),
                    ("month", month),
                    ("cat", category),
                    ("acct", &account.title),
                ],
                rng,
            );
            let target = TargetSpec::Fixed(select_where(cols, "txn", &filter));
            candidates.push(sample(rng, Slice::S3, wi, text, target, family));
        }
        let payment = pick(&w.entities.unique_txn_ids, rng);
        for (family, op, id, key, reference) in [
            (
                "mt_txn_account",
                "txn.edit",
                "id",
                "account_id",
                account.title.as_str(),
            ),
            (
                "mt_txn_category",
                "txn.categorize",
                "ids",
                "category_id",
                canonical,
            ),
        ] {
            let text = question(family, &[("acct", &account.title), ("cat", category)], rng);
            let target = TargetSpec::Do {
                op,
                args: vec![
                    ArgSpec::Raw(id, "ref(@r1)".to_owned()),
                    ArgSpec::Raw(key, format!("ref({})", sq(reference))),
                ],
            };
            candidates.push(Candidate {
                prev_ask: Some(format!("Find my payment at {}", payment.title)),
                prev_stmt: Some(select_where(
                    "*",
                    "txn",
                    &format!("about({})", sq(&payment.title)),
                )),
                prev_results: vec![VaultMatch {
                    handle: "@r1".to_owned(),
                    kind: payment.kind.clone(),
                    entity_id: payment.id.clone(),
                    title: payment.title.clone(),
                    detail: "payment".to_owned(),
                    overlap_words: vec![],
                }],
                ..sample(rng, Slice::S7, wi, text, target, family)
            });
        }
        let a = *pick(NEW_TASKS_TRAIN, rng);
        let b = *pick(NEW_TASKS_TRAIN, rng);
        if a != b {
            let (which, reference) = *pick(&[("first", "$1"), ("second", "$2")], rng);
            let text = question(
                "multi_pair_star_task",
                &[("a", a), ("b", b), ("which", which)],
                rng,
            );
            let task = |title| StepSpec {
                op: "task.add",
                args: vec![ArgSpec::Raw("title", sq(title))],
            };
            let target = TargetSpec::MultiDo(vec![
                task(a),
                task(b),
                StepSpec {
                    op: "flag.set/starred",
                    args: vec![ArgSpec::Raw("id", reference.to_owned())],
                },
            ]);
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                text,
                target,
                "multi_pair_star_task",
            ));
        }

        let shop = *pick(
            &[
                w.spec.cafe_name.as_str(),
                w.spec.grocery_shop.as_str(),
                w.spec.freq_shop.as_str(),
                w.spec.pharmacy_shop.as_str(),
                w.spec.fuel_shop.as_str(),
            ],
            rng,
        );
        let base_val = if w.spec.currency == "INR" {
            120 + rng.gen_range(1800)
        } else {
            8 + rng.gen_range(95)
        };
        let (amt_disp, amt_clean) = amt_text(&w.spec, base_val, rng);
        let (when_disp, when_ir) = *pick(
            &[
                ("today", "today"),
                ("tomorrow", "tomorrow"),
                ("friday", "friday"),
                ("monday", "monday"),
            ],
            rng,
        );
        let text_m1 = question(
            "multi_txn_task_star",
            &[
                ("shop", shop),
                ("amt", amt_disp.as_str()),
                ("t", a),
                ("when", when_disp),
            ],
            rng,
        );
        let target_m1 = TargetSpec::MultiDo(vec![
            StepSpec {
                op: "txn.add",
                args: vec![
                    ArgSpec::Raw("title", sq(shop)),
                    ArgSpec::Raw("amount", amt_clean.clone()),
                    ArgSpec::Raw("flow", "out".to_owned()),
                ],
            },
            StepSpec {
                op: "task.add",
                args: vec![
                    ArgSpec::Raw("title", sq(a)),
                    ArgSpec::Raw("due", format!("at('{when_ir}')")),
                ],
            },
            StepSpec {
                op: "flag.set/starred",
                args: vec![ArgSpec::Raw("id", "$2".to_owned())],
            },
        ]);
        candidates.push(sample(
            rng,
            Slice::S4,
            wi,
            text_m1,
            target_m1,
            "multi_txn_task_star",
        ));

        if let Some(note_item) = w.entities.bg_note_ids.first().cloned() {
            let ev = *pick(NEW_EVENTS_TRAIN, rng);
            let item_txt = *pick(NEW_ITEMS, rng);
            let (time_disp, time_ir) = *pick(
                &[
                    ("tomorrow at 3pm", "tomorrow 15:00"),
                    ("today at 5pm", "today 17:00"),
                    ("friday at 10am", "friday 10:00"),
                    ("monday at 2pm", "monday 14:00"),
                ],
                rng,
            );
            let text_m2 = question(
                "multi_event_task_note",
                &[
                    ("ev", ev),
                    ("time", time_disp),
                    ("t", b),
                    ("nt", &note_item.title),
                    ("item", item_txt),
                ],
                rng,
            );
            let target_m2 = TargetSpec::MultiDo(vec![
                StepSpec {
                    op: "event.add",
                    args: vec![
                        ArgSpec::Raw("title", sq(ev)),
                        ArgSpec::Raw("starts", format!("at('{time_ir}')")),
                    ],
                },
                StepSpec {
                    op: "task.add",
                    args: vec![ArgSpec::Raw("title", sq(b))],
                },
                StepSpec {
                    op: "note.append",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "note",
                            item: note_item.clone(),
                            fallback_name: Some(note_item.title.clone()),
                        },
                        ArgSpec::Raw("items", writes::items([item_txt])),
                    ],
                },
            ]);
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                text_m2,
                target_m2,
                "multi_event_task_note",
            ));
        }

        if cf_idx < 30
            && let Some(task_item) = w.entities.bg_task_ids.first()
        {
            let cf_pair = format!("cf_focus_{cf_idx}");
            let text_cf = question("cf_trash_target", &[], rng);
            candidates.push(Candidate {
                focus: Some(("task".to_owned(), task_item.title.clone())),
                pair: Some(cf_pair.clone()),
                allow_repeat_text: true,
                ..sample(
                    rng,
                    Slice::S7,
                    wi,
                    text_cf.clone(),
                    TargetSpec::Do {
                        op: "entity.trash",
                        args: vec![ArgSpec::Raw("id", "ref(it)".to_owned())],
                    },
                    "followup_focus_trash",
                )
            });
            candidates.push(Candidate {
                pair: Some(cf_pair),
                allow_repeat_text: true,
                ..sample(
                    rng,
                    Slice::S8,
                    wi,
                    text_cf,
                    TargetSpec::Fixed("CLARIFY()".to_owned()),
                    "cf_trash_target_clarify",
                )
            });
        }

        if cf_idx < 45 {
            let cf_slot_pair = format!("cf_slot_{cf_idx}");
            let complete_text = question(
                "cf_txn_complete",
                &[("shop", shop), ("amt", amt_disp.as_str())],
                rng,
            );
            let missing_text = question("cf_txn_missing_amount", &[("shop", shop)], rng);
            candidates.push(Candidate {
                pair: Some(cf_slot_pair.clone()),
                ..sample(
                    rng,
                    Slice::S4,
                    wi,
                    complete_text,
                    TargetSpec::Do {
                        op: "txn.add",
                        args: vec![
                            ArgSpec::Raw("title", sq(shop)),
                            ArgSpec::Raw("amount", amt_clean),
                            ArgSpec::Raw("flow", "out".to_owned()),
                        ],
                    },
                    "cf_txn_complete",
                )
            });
            candidates.push(Candidate {
                pair: Some(cf_slot_pair),
                ..sample(
                    rng,
                    Slice::S8,
                    wi,
                    missing_text,
                    TargetSpec::Fixed("CLARIFY()".to_owned()),
                    "cf_txn_missing_amount",
                )
            });

            let cf_unsup_pair = format!("cf_unsup_{cf_idx}");
            let sup_text = question("read_spend_without_transfers", &[("month", month)], rng);
            let unsup_text = question("cf_unsupported_money", &[("month", month)], rng);
            candidates.push(Candidate {
                pair: Some(cf_unsup_pair.clone()),
                ..sample(
                    rng,
                    Slice::S3,
                    wi,
                    sup_text,
                    TargetSpec::Fixed(select_where(
                        "sum(amount)",
                        "txn",
                        &format!("flow = 'out' AND during('{period}')"),
                    )),
                    "read_spend_without_transfers",
                )
            });
            candidates.push(Candidate {
                pair: Some(cf_unsup_pair),
                ..sample(
                    rng,
                    Slice::S8,
                    wi,
                    unsup_text,
                    TargetSpec::Fixed("CLARIFY()".to_owned()),
                    "cf_unsupported_money",
                )
            });
        }
    }
}

#[test]
fn offline_trivia_training_requires_a_verified_abstention() {
    let offline = "chat_trivia_offline_boundary";
    let accepts = |tag, status, pending| super::guard_ok(true, tag, "CHAT()", status, pending);
    assert!(accepts(offline, Some("chat_offline_scope"), false));
    for status in [
        None,
        Some("passed"),
        Some("chat_live_boundary"),
        Some("chat_followup"),
    ] {
        assert!(!accepts(offline, status, false));
    }
    assert!(!accepts(offline, Some("chat_offline_scope"), true));
    assert!(accepts("chat_compose", Some("passed"), false));
}
