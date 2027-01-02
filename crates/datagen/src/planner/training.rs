use std::collections::BTreeMap;

use centraid_assist::ground::VaultMatch;
use centraid_assist::state::Proposal;
use centraid_assist_eval::Slice;
use centraid_domain::chat_dialect::select_where;

use super::{
    ArgSpec, CATS, Candidate, MONTHS, NEW_EVENTS_TRAIN, NEW_ITEMS, NEW_TASKS_TRAIN, SeededRng,
    SeededWorld, Split, StepSpec, TargetSpec, WEEKDAYS, amt_text, corpus, fill, pick,
    repeat_due_base, sample, sq, writes,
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

        if cf_idx < 35 && w.entities.txn_ids.len() >= 3 {
            let p_id = format!("cf_mt_prev_{cf_idx}");
            let text_mt = question("cf_mt_plural_trash", &[], rng);
            let t1 = &w.entities.txn_ids[0];
            let t2 = &w.entities.txn_ids[1];
            let t3 = &w.entities.txn_ids[2];
            let to_match = |h: &str, item: &crate::worlds::ResolvedItem| VaultMatch {
                handle: h.to_owned(),
                kind: item.kind.clone(),
                entity_id: item.id.clone(),
                title: item.title.clone(),
                detail: "payment".to_owned(),
                overlap_words: vec![],
            };
            let prev_ask = format!("Show payments at {}", t1.title);
            let prev_stmt = select_where("*", "txn", &format!("about({})", sq(&t1.title)));
            candidates.push(Candidate {
                prev_ask: Some(prev_ask.clone()),
                prev_stmt: Some(prev_stmt.clone()),
                prev_results: vec![to_match("@r1", t1)],
                pair: Some(p_id.clone()),
                allow_repeat_text: true,
                ..sample(
                    rng,
                    Slice::S7,
                    wi,
                    text_mt.clone(),
                    TargetSpec::Do {
                        op: "entity.trash",
                        args: vec![ArgSpec::Raw("id", "ref(@r1)".to_owned())],
                    },
                    "cf_mt_single_trash",
                )
            });
            candidates.push(Candidate {
                prev_ask: Some(prev_ask),
                prev_stmt: Some(prev_stmt),
                prev_results: vec![
                    to_match("@r1", t1),
                    to_match("@r2", t2),
                    to_match("@r3", t3),
                ],
                pair: Some(p_id),
                allow_repeat_text: true,
                ..sample(
                    rng,
                    Slice::S8,
                    wi,
                    text_mt,
                    TargetSpec::Fixed("CLARIFY()".to_owned()),
                    "cf_mt_plural_trash",
                )
            });
        }

        if cf_idx < 35 {
            let p_id = format!("cf_pend_val_{cf_idx}");
            let old_val = if w.spec.currency == "INR" { 250 } else { 18 };
            let new_val = if w.spec.currency == "INR" {
                180 + rng.gen_range(900)
            } else {
                12 + rng.gen_range(95)
            };
            let (new_disp, new_clean) = amt_text(&w.spec, new_val, rng);
            let prev_stmt = format!(
                "do(txn.add(title={}, amount={old_val}, flow=out))",
                sq(shop)
            );
            let prev_ask = format!("log {}{old_val} at {shop}", w.spec.currency_sym);
            let pending_txt = format!("Add expense \"{shop}\" {}{old_val}", w.spec.currency_sym);
            let prop = Proposal {
                id: "p_tx".to_owned(),
                op: "txn.add".to_owned(),
                ready: true,
                destructive: false,
                calls: Vec::new(),
                fields: Vec::new(),
                missing_slots: Vec::new(),
                summary_lines: vec![format!(
                    "Add expense {shop} {}{old_val}",
                    w.spec.currency_sym
                )],
                editor_route: None,
                pre_images: BTreeMap::new(),
            };
            candidates.push(Candidate {
                prev_ask: Some(prev_ask.clone()),
                prev_stmt: Some(prev_stmt.clone()),
                pending: Some(pending_txt.clone()),
                pending_proposal: Some(prop.clone()),
                pair: Some(p_id.clone()),
                allow_repeat_text: true,
                ..sample(
                    rng,
                    Slice::S7,
                    wi,
                    format!("actually make the amount {new_disp}"),
                    TargetSpec::Do {
                        op: "txn.add",
                        args: vec![
                            ArgSpec::Raw("title", sq(shop)),
                            ArgSpec::Raw("amount", new_clean),
                            ArgSpec::Raw("flow", "out".to_owned()),
                        ],
                    },
                    "cf_pending_with_val",
                )
            });
            let missing_val_text = question("cf_pending_missing_val", &[], rng);
            candidates.push(Candidate {
                prev_ask: Some(prev_ask),
                prev_stmt: Some(prev_stmt),
                pending: Some(pending_txt),
                pending_proposal: Some(prop),
                pair: Some(p_id),
                allow_repeat_text: true,
                ..sample(
                    rng,
                    Slice::S8,
                    wi,
                    missing_val_text,
                    TargetSpec::Fixed("CLARIFY()".to_owned()),
                    "cf_pending_missing_val",
                )
            });
        }

        if cf_idx < 35
            && let Some(ev_seed) = w.spec.events.iter().find(|e| !e.trashed && !e.cancelled)
        {
            let p_id = format!("cf_read_ref_{cf_idx}");
            let text_r = question("cf_read_missing_ref", &[], rng);
            candidates.push(Candidate {
                focus: Some(("event".to_owned(), ev_seed.title.clone())),
                pair: Some(p_id.clone()),
                allow_repeat_text: true,
                ..sample(
                    rng,
                    Slice::S7,
                    wi,
                    text_r.clone(),
                    TargetSpec::Fixed(select_where("*", "event", "ref(it)")),
                    "cf_read_with_focus",
                )
            });
            candidates.push(Candidate {
                pair: Some(p_id),
                allow_repeat_text: true,
                ..sample(
                    rng,
                    Slice::S8,
                    wi,
                    text_r,
                    TargetSpec::Fixed("CLARIFY()".to_owned()),
                    "cf_read_missing_ref",
                )
            });
        }

        if cf_idx < 65 {
            let mut topics = vec![w.spec.ambiguous_topic.as_str(), w.spec.trip_name.as_str()];
            for t in &w.spec.chat_distractor_topics {
                topics.push(t.as_str());
            }
            let topic = *pick(&topics, rng);
            let text_v = question("read_vault_topic_train", &[("topic", topic)], rng);
            candidates.push(sample(
                rng,
                Slice::S1,
                wi,
                text_v,
                TargetSpec::Fixed(select_where("*", "vault", &format!("about({})", sq(topic)))),
                "read_vault_topic_train",
            ));
        }

        if cf_idx < 35 {
            if !w.entities.rule_ids.is_empty() {
                let rule = w.entities.rule_ids[rng.gen_range(w.entities.rule_ids.len())].clone();
                let text = question("rule_delete", &[("rule", rule.title.as_str())], rng);
                candidates.push(sample(
                    rng,
                    Slice::S4,
                    wi,
                    text,
                    TargetSpec::Do {
                        op: "rule.delete",
                        args: vec![ArgSpec::EntityRef {
                            field: "id",
                            kind: "rule",
                            item: rule.clone(),
                            fallback_name: Some(rule.title),
                        }],
                    },
                    "rule.delete",
                ));
            }
            if w.entities.place_ids.len() >= 2 {
                let i1 = rng.gen_range(w.entities.place_ids.len());
                let i2 = (i1 + 1 + rng.gen_range(w.entities.place_ids.len() - 1))
                    % w.entities.place_ids.len();
                let p_from = w.entities.place_ids[i1].clone();
                let p_into = w.entities.place_ids[i2].clone();
                let text = question(
                    "place_merge",
                    &[
                        ("from", p_from.title.as_str()),
                        ("into", p_into.title.as_str()),
                    ],
                    rng,
                );
                candidates.push(sample(
                    rng,
                    Slice::S4,
                    wi,
                    text,
                    TargetSpec::Do {
                        op: "place.merge",
                        args: vec![
                            ArgSpec::EntityRef {
                                field: "from",
                                kind: "place",
                                item: p_from.clone(),
                                fallback_name: Some(p_from.title),
                            },
                            ArgSpec::EntityRef {
                                field: "into",
                                kind: "place",
                                item: p_into.clone(),
                                fallback_name: Some(p_into.title),
                            },
                        ],
                    },
                    "place.merge",
                ));
            }
            if people.len() >= 2 {
                let i1 = rng.gen_range(people.len());
                let i2 = (i1 + 1 + rng.gen_range(people.len() - 1)) % people.len();
                let p_from = people[i1].clone();
                let p_into = people[i2].clone();
                let text = question(
                    "person_merge_from_first",
                    &[
                        ("from", p_from.title.as_str()),
                        ("into", p_into.title.as_str()),
                    ],
                    rng,
                );
                candidates.push(sample(
                    rng,
                    Slice::S4,
                    wi,
                    text,
                    TargetSpec::Do {
                        op: "person.merge",
                        args: vec![
                            ArgSpec::EntityRef {
                                field: "from",
                                kind: "person",
                                item: p_from.clone(),
                                fallback_name: Some(p_from.title),
                            },
                            ArgSpec::EntityRef {
                                field: "into",
                                kind: "person",
                                item: p_into.clone(),
                                fallback_name: Some(p_into.title),
                            },
                        ],
                    },
                    "person_merge_from_first",
                ));
            }
            let (freq_phrase, rule) = *pick(
                &[
                    ("every Monday", "FREQ=WEEKLY;BYDAY=MO"),
                    ("every Sunday", "FREQ=WEEKLY;BYDAY=SU"),
                    ("every day", "FREQ=DAILY"),
                ],
                rng,
            );
            let due_word = if rule == "FREQ=DAILY" {
                "tomorrow"
            } else {
                repeat_due_base(freq_phrase, rng)
            };
            let title_r = *pick(NEW_TASKS_TRAIN, rng);
            let text_r = if rule == "FREQ=DAILY" {
                format!("Add recurring task {title_r} starting tomorrow {freq_phrase}")
            } else {
                format!("Add recurring task {title_r} {freq_phrase}")
            };
            candidates.push(Candidate {
                allow_repeat_text: true,
                ..sample(
                    rng,
                    Slice::S2,
                    wi,
                    text_r,
                    TargetSpec::Do {
                        op: "task.add",
                        args: vec![
                            ArgSpec::Raw("title", sq(title_r)),
                            ArgSpec::Raw("due", format!("at('{due_word}')")),
                            ArgSpec::Raw("rule", sq(rule)),
                        ],
                    },
                    "task.add_repeat",
                )
            });
            let weekend_text = question("read_events_weekend_after_next", &[], rng);
            candidates.push(Candidate {
                allow_repeat_text: true,
                ..sample(
                    rng,
                    Slice::S2,
                    wi,
                    weekend_text,
                    TargetSpec::Fixed(select_where("*", "event", "during('weekend after next')")),
                    "read_events_weekend_after_next",
                )
            });
            let trivia_text = question("chat_trivia_offline_boundary", &[], rng);
            candidates.push(sample(
                rng,
                Slice::S8,
                wi,
                trivia_text,
                TargetSpec::Fixed("CHAT()".to_owned()),
                "chat_trivia_offline_boundary",
            ));
        }
    }

    extend_optional_write_fields(candidates, worlds, rng, rounds);
}

#[allow(clippy::too_many_lines)]
fn extend_optional_write_fields(
    candidates: &mut Vec<Candidate>,
    worlds: &[SeededWorld],
    rng: &mut SeededRng,
    rounds: usize,
) {
    let core = if rounds > 20 { 12 } else { 3 };
    let tail = if rounds > 20 { 6 } else { 2 };
    let moods = ["calm", "focused", "grateful", "steady", "tired", "bright"];
    let venues = [
        "Harbor Annex",
        "North Clinic",
        "Cedar Studio",
        "Oak Library",
        "River Hall",
        "Pine Hub",
    ];
    let streets = [
        "14 River Lane",
        "28 Cedar Street",
        "9 Market Road",
        "42 Park Avenue",
        "7 Station Way",
        "55 Oak Terrace",
    ];
    let urls = [
        "https://docs.example.org/a",
        "https://docs.example.org/b",
        "https://notes.example.org/c",
        "https://team.example.org/d",
    ];
    let conf_urls = [
        "https://meet.example.org/room-1",
        "https://meet.example.org/room-2",
        "https://meet.example.org/room-3",
        "https://meet.example.org/room-4",
    ];
    let first_names = ["Toby", "Nora", "Tariq", "Mei", "Samir", "Freya"];
    let last_names = ["Patel", "Chen", "Keller", "Osei", "Silva", "Diaz"];
    let nicknames = ["Tob", "Nor", "Riq", "Mimi", "Sam", "Frey"];
    let depts = ["Design", "Ops", "Finance", "Research", "Sales", "Legal"];
    let pets = ["Milo", "Biscuit", "Nori", "Pepper", "Clover", "Pebble"];
    let currencies = ["USD", "EUR", "GBP", "INR"];
    let list_colors = ["indigo", "petrol", "mustard", "violet", "blue", "raspberry"];
    let list_icons = ["Star", "Book", "Pin", "Home", "Flag", "List"];
    let notes_pool = [
        "bring spare receipt",
        "check follow up",
        "great pace today",
        "quick status review",
        "confirm gate code later",
        "pack extra water",
    ];

    for i in 0..core {
        let wi = rng.gen_range(worlds.len());
        let w = &worlds[wi];
        let people: Vec<_> = w
            .spec
            .people
            .iter()
            .filter(|person| !person.trashed && !person.title.starts_with(&w.spec.twin_first))
            .filter_map(|person| w.entities.by_key.get(&person.key).cloned())
            .collect();
        let events: Vec<_> = w
            .spec
            .events
            .iter()
            .filter(|e| !e.trashed && !e.cancelled)
            .filter_map(|e| w.entities.by_key.get(&e.key).cloned())
            .collect();
        let tasks: Vec<_> = w
            .spec
            .tasks
            .iter()
            .filter(|t| !t.trashed && !t.archived && !t.done)
            .filter_map(|t| w.entities.by_key.get(&t.key).cloned())
            .collect();
        let notes: Vec<_> = w
            .spec
            .notes
            .iter()
            .filter(|n| !n.trashed && !n.archived)
            .filter_map(|n| w.entities.by_key.get(&n.key).cloned())
            .collect();
        let docs: Vec<_> = w
            .spec
            .docs
            .iter()
            .filter(|d| !d.trashed)
            .filter_map(|d| w.entities.by_key.get(&d.key).cloned())
            .collect();
        let shop = w.spec.cafe_name.as_str();
        let (cat_disp, cat_canon) = *pick(CATS, rng);
        let mood = moods[i % moods.len()];
        let venue = venues[i % venues.len()];
        let street = streets[i % streets.len()];
        let url = urls[i % urls.len()];
        let conf_url = conf_urls[i % conf_urls.len()];
        let note_txt = notes_pool[i % notes_pool.len()];
        let base_val = if w.spec.currency == "INR" {
            150 + i * 37
        } else {
            14 + i * 7
        };
        let (amt_disp, amt_clean) = amt_text(&w.spec, base_val, rng);

        candidates.push(sample(
            rng,
            Slice::S4,
            wi,
            format!(
                "Add a {amt_disp} expense at {shop} under {cat_disp} with memo {note_txt} #{i}"
            ),
            TargetSpec::Do {
                op: "txn.add",
                args: vec![
                    ArgSpec::Raw("title", sq(shop)),
                    ArgSpec::Raw("amount", amt_clean),
                    ArgSpec::Raw("flow", "out".to_owned()),
                    ArgSpec::Raw("category_id", format!("ref({})", sq(cat_canon))),
                    ArgSpec::Raw("memo", sq(&format!("{note_txt} #{i}"))),
                ],
            },
            "opt_txn_add",
        ));

        if let Some(tx) = w
            .entities
            .unique_txn_ids
            .get(i % w.entities.unique_txn_ids.len())
        {
            let new_title = format!("Shop Entry {i}");
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                format!(
                    "Update transaction {} to title {new_title} dated yesterday as income",
                    tx.title
                ),
                TargetSpec::Do {
                    op: "txn.edit",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "txn",
                            item: tx.clone(),
                            fallback_name: Some(tx.title.clone()),
                        },
                        ArgSpec::Raw("title", sq(&new_title)),
                        ArgSpec::Raw("posted_on", "at('yesterday')".to_owned()),
                        ArgSpec::Raw("flow", "in".to_owned()),
                    ],
                },
                "opt_txn_edit",
            ));
        }

        if let Some(nb) = w.entities.notebook_ids.first() {
            let title = format!("Journal Entry {i}");
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                format!("Create a journal note titled {title} in notebook {} for today with mood {mood}", nb.title),
                TargetSpec::Do {
                    op: "note.add",
                    args: vec![
                        ArgSpec::Raw("title", sq(&title)),
                        ArgSpec::EntityRef {
                            field: "parent_id",
                            kind: "notebook",
                            item: nb.clone(),
                            fallback_name: Some(nb.title.clone()),
                        },
                        ArgSpec::Raw("journal_on", "at('today')".to_owned()),
                        ArgSpec::Raw("mood", sq(mood)),
                    ],
                },
                "opt_note_add",
            ));
        }

        if let Some(nt) = notes.get(i % notes.len()) {
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                format!(
                    "Update note {} as a journal entry for yesterday with mood {mood}",
                    nt.title
                ),
                TargetSpec::Do {
                    op: "note.edit",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "note",
                            item: nt.clone(),
                            fallback_name: Some(nt.title.clone()),
                        },
                        ArgSpec::Raw("journal_on", "at('yesterday')".to_owned()),
                        ArgSpec::Raw("mood", sq(mood)),
                    ],
                },
                "opt_note_edit",
            ));
        }

        if let Some(pl) = w.entities.place_ids.get(i % w.entities.place_ids.len()) {
            let ev_title = format!("Sync Session {i}");
            let travel = 15 + (i % 4) * 5;
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                format!(
                    "Schedule {ev_title} tomorrow at 3pm on Work calendar at {} description {note_txt} status tentative url {url} conference {conf_url} travel {travel} min",
                    pl.title
                ),
                TargetSpec::Do {
                    op: "event.add",
                    args: vec![
                        ArgSpec::Raw("title", sq(&ev_title)),
                        ArgSpec::Raw("starts", "at('tomorrow 15:00')".to_owned()),
                        ArgSpec::Raw("parent_id", "ref('Work')".to_owned()),
                        ArgSpec::EntityRef {
                            field: "place_id",
                            kind: "place",
                            item: pl.clone(),
                            fallback_name: Some(pl.title.clone()),
                        },
                        ArgSpec::Raw("description", sq(note_txt)),
                        ArgSpec::Raw("status", "tentative".to_owned()),
                        ArgSpec::Raw("url", sq(url)),
                        ArgSpec::Raw("conference_url", sq(conf_url)),
                        ArgSpec::Raw("travel_min", travel.to_string()),
                    ],
                },
                "opt_event_add",
            ));
        }

        if let (Some(ev), Some(pl), Some(person)) = (
            events.get(i % events.len()),
            w.entities.place_ids.get(i % w.entities.place_ids.len()),
            people.get(i % people.len()),
        ) {
            let travel = 10 + (i % 3) * 5;
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                format!(
                    "Update event {} starting tomorrow at 2pm ending tomorrow at 4pm location {venue} place {} description {note_txt} repeating every Monday guest {} status confirmed url {url} conference {conf_url} travel {travel} min",
                    ev.title, pl.title, person.title
                ),
                TargetSpec::Do {
                    op: "event.edit",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "event",
                            item: ev.clone(),
                            fallback_name: Some(ev.title.clone()),
                        },
                        ArgSpec::Raw("starts", "at('tomorrow 14:00')".to_owned()),
                        ArgSpec::Raw("ends", "at('tomorrow 16:00')".to_owned()),
                        ArgSpec::Raw("location", sq(venue)),
                        ArgSpec::EntityRef {
                            field: "place_id",
                            kind: "place",
                            item: pl.clone(),
                            fallback_name: Some(pl.title.clone()),
                        },
                        ArgSpec::Raw("description", sq(note_txt)),
                        ArgSpec::Raw("rule", sq("FREQ=WEEKLY;BYDAY=MO")),
                        ArgSpec::ListRef {
                            field: "guests",
                            kind: "person",
                            item: person.clone(),
                            fallback_name: person.title.clone(),
                        },
                        ArgSpec::Raw("status", "confirmed".to_owned()),
                        ArgSpec::Raw("url", sq(url)),
                        ArgSpec::Raw("conference_url", sq(conf_url)),
                        ArgSpec::Raw("travel_min", travel.to_string()),
                    ],
                },
                "opt_event_edit",
            ));
        }

        let tk_title = format!("Prepare brief {i}");
        candidates.push(sample(
            rng,
            Slice::S4,
            wi,
            format!("Add task {tk_title} description {note_txt} location {venue} url {url}"),
            TargetSpec::Do {
                op: "task.add",
                args: vec![
                    ArgSpec::Raw("title", sq(&tk_title)),
                    ArgSpec::Raw("description", sq(note_txt)),
                    ArgSpec::Raw("location_name", sq(venue)),
                    ArgSpec::Raw("url", sq(url)),
                ],
            },
            "opt_task_add",
        ));

        if let Some(tk) = tasks.get(i % tasks.len()) {
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                format!(
                    "Update task {} to repeat every Monday description {note_txt} location {venue} url {url}",
                    tk.title
                ),
                TargetSpec::Do {
                    op: "task.edit",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "task",
                            item: tk.clone(),
                            fallback_name: Some(tk.title.clone()),
                        },
                        ArgSpec::Raw("rule", sq("FREQ=WEEKLY;BYDAY=MO")),
                        ArgSpec::Raw("description", sq(note_txt)),
                        ArgSpec::Raw("location_name", sq(venue)),
                        ArgSpec::Raw("url", sq(url)),
                    ],
                },
                "opt_task_edit",
            ));
        }

        let given = first_names[i % first_names.len()];
        let family = last_names[i % last_names.len()];
        let nick = nicknames[i % nicknames.len()];
        let dept = depts[i % depts.len()];
        let cadence = 14 + (i % 4) * 7;
        let full = format!("{given} {family} {i}");
        candidates.push(sample(
            rng,
            Slice::S4,
            wi,
            format!(
                "Add person {full} first name {given} last name {family} nickname {nick} department {dept} notes {note_txt} check in every {cadence} days"
            ),
            TargetSpec::Do {
                op: "person.add",
                args: vec![
                    ArgSpec::Raw("title", sq(&full)),
                    ArgSpec::Raw("given", sq(given)),
                    ArgSpec::Raw("family", sq(family)),
                    ArgSpec::Raw("nickname", sq(nick)),
                    ArgSpec::Raw("department", sq(dept)),
                    ArgSpec::Raw("notes", sq(note_txt)),
                    ArgSpec::Raw("cadence_days", cadence.to_string()),
                ],
            },
            "opt_person_add",
        ));

        if let Some(person) = people.get(i % people.len()) {
            let renamed = format!("{given} {family}");
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                format!(
                    "Edit person {} rename to {renamed} first name {given} last name {family} nickname {nick} department {dept} met at {venue} notes {note_txt}",
                    person.title
                ),
                TargetSpec::Do {
                    op: "person.edit",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "person",
                            item: person.clone(),
                            fallback_name: Some(person.title.clone()),
                        },
                        ArgSpec::Raw("title", sq(&renamed)),
                        ArgSpec::Raw("given", sq(given)),
                        ArgSpec::Raw("family", sq(family)),
                        ArgSpec::Raw("nickname", sq(nick)),
                        ArgSpec::Raw("department", sq(dept)),
                        ArgSpec::Raw("met", sq(&format!("at {venue}"))),
                        ArgSpec::Raw("notes", sq(note_txt)),
                    ],
                },
                "opt_person_edit",
            ));
        }

        if let Some(pl) = w.entities.place_ids.get(i % w.entities.place_ids.len()) {
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                format!("Update place {} address to {street}", pl.title),
                TargetSpec::Do {
                    op: "place.edit",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "place",
                            item: pl.clone(),
                            fallback_name: Some(pl.title.clone()),
                        },
                        ArgSpec::Raw("address", sq(street)),
                    ],
                },
                "opt_place_edit",
            ));
        }

        if let Some(doc) = docs.get(i % docs.len()) {
            let body = format!("Updated section {i}: {note_txt}");
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                format!("Update document {} text to {body}", doc.title),
                TargetSpec::Do {
                    op: "document.edit",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "document",
                            item: doc.clone(),
                            fallback_name: Some(doc.title.clone()),
                        },
                        ArgSpec::Raw("body_text", sq(&body)),
                    ],
                },
                "opt_document_edit",
            ));
        }

        if let (Some(rule), Some(acct)) = (
            w.entities
                .rule_ids
                .get(i % w.entities.rule_ids.len().max(1)),
            w.entities
                .account_ids
                .get(i % w.entities.account_ids.len().max(1)),
        ) {
            let dname = format!("Merchant Rule {i}");
            let mtxt = format!("Cafe {i}");
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                format!(
                    "Update rule {} display name {dname} match mode is {mtxt} for account {}",
                    rule.title, acct.title
                ),
                TargetSpec::Do {
                    op: "rule.edit",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "rule",
                            item: rule.clone(),
                            fallback_name: Some(rule.title.clone()),
                        },
                        ArgSpec::Raw("display_name", sq(&dname)),
                        ArgSpec::Raw("match_mode", "is".to_owned()),
                        ArgSpec::Raw("match_text", sq(&mtxt)),
                        ArgSpec::EntityRef {
                            field: "account_id",
                            kind: "account",
                            item: acct.clone(),
                            fallback_name: Some(acct.title.clone()),
                        },
                    ],
                },
                "opt_rule_edit",
            ));
        }

        if let (Some(pl), Some(person)) = (
            w.entities.place_ids.get(i % w.entities.place_ids.len()),
            people.get(i % people.len()),
        ) {
            let kcal = 310 + i * 15;
            let bpm = 132 + (i % 15);
            let climb = 80 + i * 10;
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                format!(
                    "Log a run today at 7am ending today at 8am at {} with {} burning {kcal} kcal avg {bpm} bpm climb {climb} m notes {note_txt}",
                    pl.title, person.title
                ),
                TargetSpec::Do {
                    op: "workout.add",
                    args: vec![
                        ArgSpec::Raw("kind", sq("run")),
                        ArgSpec::Raw("starts", "at('today 07:00')".to_owned()),
                        ArgSpec::Raw("ends", "at('today 08:00')".to_owned()),
                        ArgSpec::EntityRef {
                            field: "place_id",
                            kind: "place",
                            item: pl.clone(),
                            fallback_name: Some(pl.title.clone()),
                        },
                        ArgSpec::ListRef {
                            field: "people",
                            kind: "person",
                            item: person.clone(),
                            fallback_name: person.title.clone(),
                        },
                        ArgSpec::Raw("energy_kcal", kcal.to_string()),
                        ArgSpec::Raw("heart_bpm", bpm.to_string()),
                        ArgSpec::Raw("climb_m", climb.to_string()),
                        ArgSpec::Raw("notes", sq(note_txt)),
                    ],
                },
                "opt_workout_add",
            ));
            if let Some(wo) = w
                .entities
                .workout_ids
                .get(i % w.entities.workout_ids.len().max(1))
            {
                candidates.push(sample(
                    rng,
                    Slice::S4,
                    wi,
                    format!(
                        "Update workout {} to ride starting yesterday at 8am ending yesterday at 9am at {} with {} {kcal} kcal {bpm} bpm {climb} m climb notes {note_txt}",
                        wo.title, pl.title, person.title
                    ),
                    TargetSpec::Do {
                        op: "workout.edit",
                        args: vec![
                            ArgSpec::EntityRef {
                                field: "id",
                                kind: "workout",
                                item: wo.clone(),
                                fallback_name: Some(wo.title.clone()),
                            },
                            ArgSpec::Raw("kind", sq("ride")),
                            ArgSpec::Raw("starts", "at('yesterday 08:00')".to_owned()),
                            ArgSpec::Raw("ends", "at('yesterday 09:00')".to_owned()),
                            ArgSpec::EntityRef {
                                field: "place_id",
                                kind: "place",
                                item: pl.clone(),
                                fallback_name: Some(pl.title.clone()),
                            },
                            ArgSpec::ListRef {
                                field: "people",
                                kind: "person",
                                item: person.clone(),
                                fallback_name: person.title.clone(),
                            },
                            ArgSpec::Raw("energy_kcal", kcal.to_string()),
                            ArgSpec::Raw("heart_bpm", bpm.to_string()),
                            ArgSpec::Raw("climb_m", climb.to_string()),
                            ArgSpec::Raw("notes", sq(note_txt)),
                        ],
                    },
                    "opt_workout_edit",
                ));
            }
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                format!(
                    "Log coffee with {} today at 10am ending today at 11am at {} notes {note_txt}",
                    person.title, pl.title
                ),
                TargetSpec::Do {
                    op: "touch.add",
                    args: vec![
                        ArgSpec::Raw("kind", sq("coffee")),
                        ArgSpec::ListRef {
                            field: "people",
                            kind: "person",
                            item: person.clone(),
                            fallback_name: person.title.clone(),
                        },
                        ArgSpec::Raw("starts", "at('today 10:00')".to_owned()),
                        ArgSpec::Raw("ends", "at('today 11:00')".to_owned()),
                        ArgSpec::EntityRef {
                            field: "place_id",
                            kind: "place",
                            item: pl.clone(),
                            fallback_name: Some(pl.title.clone()),
                        },
                        ArgSpec::Raw("notes", sq(note_txt)),
                    ],
                },
                "opt_touch_add",
            ));
            let unique_touches: Vec<_> = w
                .entities
                .touch_ids
                .iter()
                .filter(|(_, p)| w.entities.touch_ids.iter().filter(|(_, q)| q == p).count() == 1)
                .collect();
            if let Some((t_item, p_title)) = unique_touches.get(i % unique_touches.len().max(1)) {
                candidates.push(sample(
                    rng,
                    Slice::S4,
                    wi,
                    format!(
                        "Update catchup with {p_title} to lunch with {} yesterday at 12pm ending yesterday at 1pm at {} notes {note_txt}",
                        person.title, pl.title
                    ),
                    TargetSpec::Do {
                        op: "touch.edit",
                        args: vec![
                            ArgSpec::EntityRef {
                                field: "id",
                                kind: "touch",
                                item: t_item.clone(),
                                fallback_name: None,
                            },
                            ArgSpec::Raw("kind", sq("lunch")),
                            ArgSpec::ListRef {
                                field: "people",
                                kind: "person",
                                item: person.clone(),
                                fallback_name: person.title.clone(),
                            },
                            ArgSpec::Raw("starts", "at('yesterday 12:00')".to_owned()),
                            ArgSpec::Raw("ends", "at('yesterday 13:00')".to_owned()),
                            ArgSpec::EntityRef {
                                field: "place_id",
                                kind: "place",
                                item: pl.clone(),
                                fallback_name: Some(pl.title.clone()),
                            },
                            ArgSpec::Raw("notes", sq(note_txt)),
                        ],
                    },
                    "opt_touch_edit",
                ));
            }
        }
    }

    for i in 0..tail {
        let wi = rng.gen_range(worlds.len());
        let w = &worlds[wi];
        let people: Vec<_> = w
            .spec
            .people
            .iter()
            .filter(|person| !person.trashed && !person.title.starts_with(&w.spec.twin_first))
            .filter_map(|person| w.entities.by_key.get(&person.key).cloned())
            .collect();
        let events: Vec<_> = w
            .spec
            .events
            .iter()
            .filter(|e| !e.trashed && !e.cancelled)
            .filter_map(|e| w.entities.by_key.get(&e.key).cloned())
            .collect();
        let cur = currencies[i % currencies.len()];
        let (cat_disp, cat_canon) = *pick(CATS, rng);
        let amt = 250 + i * 50;

        candidates.push(sample(
            rng,
            Slice::S4,
            wi,
            format!(
                "Add credit card account Ruby Card {i} in {cur} off budget owing {amt} starting today"
            ),
            TargetSpec::Do {
                op: "account.add",
                args: vec![
                    ArgSpec::Raw("title", sq(&format!("Ruby Card {i}"))),
                    ArgSpec::Raw("type", "credit_card".to_owned()),
                    ArgSpec::Raw("currency", sq(cur)),
                    ArgSpec::Raw("on_budget", "false".to_owned()),
                    ArgSpec::Raw("opening", amt.to_string()),
                    ArgSpec::Raw("opening_on", "at('today')".to_owned()),
                    ArgSpec::Raw("opening_owed", "true".to_owned()),
                ],
            },
            "opt_account_add",
        ));

        if let Some(acct) = w.entities.account_ids.get(i % w.entities.account_ids.len()) {
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                format!(
                    "Change account {} to type savings and currency {cur}",
                    acct.title
                ),
                TargetSpec::Do {
                    op: "account.edit",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "account",
                            item: acct.clone(),
                            fallback_name: Some(acct.title.clone()),
                        },
                        ArgSpec::Raw("type", "savings".to_owned()),
                        ArgSpec::Raw("currency", sq(cur)),
                    ],
                },
                "opt_account_edit",
            ));
        }

        candidates.push(sample(
            rng,
            Slice::S4,
            wi,
            format!("Set {cat_disp} budget to {amt} in {cur} for this month"),
            TargetSpec::Do {
                op: "budget.set",
                args: vec![
                    ArgSpec::Raw("category_id", format!("ref({})", sq(cat_canon))),
                    ArgSpec::Raw("month", "at('this month')".to_owned()),
                    ArgSpec::Raw("amount", amt.to_string()),
                    ArgSpec::Raw("currency", sq(cur)),
                ],
            },
            "opt_budget_set",
        ));

        if let Some(parent_cat) = w.entities.custom_cat_ids.first() {
            let sub = format!("Subcat {i}");
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                format!("Add category {sub} under {}", parent_cat.title),
                TargetSpec::Do {
                    op: "category.add",
                    args: vec![
                        ArgSpec::Raw("title", sq(&sub)),
                        ArgSpec::EntityRef {
                            field: "parent_id",
                            kind: "category",
                            item: parent_cat.clone(),
                            fallback_name: Some(parent_cat.title.clone()),
                        },
                    ],
                },
                "opt_category_add",
            ));
        }

        let color = list_colors[i % list_colors.len()];
        let icon = list_icons[i % list_icons.len()];
        let list_title = format!("Errands {i}");
        candidates.push(sample(
            rng,
            Slice::S4,
            wi,
            format!("Add task list {list_title} with color {color} and icon {icon}"),
            TargetSpec::Do {
                op: "container.add",
                args: vec![
                    ArgSpec::Raw("kind", "task_list".to_owned()),
                    ArgSpec::Raw("title", sq(&list_title)),
                    ArgSpec::Raw("color", sq(color)),
                    ArgSpec::Raw("icon", sq(icon)),
                ],
            },
            "opt_container_style",
        ));
        if let Some(folder) = w.entities.folder_ids.first() {
            let sub = format!("Archive {i}");
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                format!("Add folder {sub} inside folder {}", folder.title),
                TargetSpec::Do {
                    op: "container.add",
                    args: vec![
                        ArgSpec::Raw("kind", "folder".to_owned()),
                        ArgSpec::Raw("title", sq(&sub)),
                        ArgSpec::EntityRef {
                            field: "parent_id",
                            kind: "folder",
                            item: folder.clone(),
                            fallback_name: Some(folder.title.clone()),
                        },
                    ],
                },
                "opt_container_parent",
            ));
        }

        let doc_title = format!("Markdown Spec {i}");
        candidates.push(sample(
            rng,
            Slice::S4,
            wi,
            format!("Create text/markdown document {doc_title} with text Draft outline {i}"),
            TargetSpec::Do {
                op: "document.add",
                args: vec![
                    ArgSpec::Raw("title", sq(&doc_title)),
                    ArgSpec::Raw("body_text", sq(&format!("Draft outline {i}"))),
                    ArgSpec::Raw("media_type", "text/markdown".to_owned()),
                ],
            },
            "opt_document_add",
        ));

        let rname = format!("Grocer Rule {i}");
        let mtxt = format!("Mart {i}");
        candidates.push(sample(
            rng,
            Slice::S4,
            wi,
            format!("Create rule named {rname} matching {mtxt} into {cat_disp}"),
            TargetSpec::Do {
                op: "rule.add",
                args: vec![
                    ArgSpec::Raw("display_name", sq(&rname)),
                    ArgSpec::Raw("match_mode", "contains".to_owned()),
                    ArgSpec::Raw("match_text", sq(&mtxt)),
                    ArgSpec::Raw("category_id", format!("ref({})", sq(cat_canon))),
                ],
            },
            "opt_rule_add",
        ));

        if let Some(ev) = events.get(i % events.len()) {
            let gname = format!("Guest {i}");
            let addr = format!("guest{i}@example.org");
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                format!("Add guest {gname} email {addr} to event {}", ev.title),
                TargetSpec::Do {
                    op: "event.add_guest",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "event",
                            item: ev.clone(),
                            fallback_name: Some(ev.title.clone()),
                        },
                        ArgSpec::Raw("name", sq(&gname)),
                        ArgSpec::Raw("address", sq(&addr)),
                    ],
                },
                "opt_event_add_guest",
            ));
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                format!("Respond accepted for {addr} on event {}", ev.title),
                TargetSpec::Do {
                    op: "event.respond",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "event",
                            item: ev.clone(),
                            fallback_name: Some(ev.title.clone()),
                        },
                        ArgSpec::Raw("address", sq(&addr)),
                        ArgSpec::Raw("status", "accepted".to_owned()),
                    ],
                },
                "opt_event_respond",
            ));
        }

        if people.len() >= 2 {
            let p1 = &people[i % people.len()];
            let p2 = &people[(i + 1) % people.len()];
            let pet_name = pets[i % pets.len()];
            let addr = format!("contact{i}@example.org");
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                format!(
                    "Add relationship saying {} has colleague {}",
                    p1.title, p2.title
                ),
                TargetSpec::Do {
                    op: "person.add_relationship",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "person",
                            item: p1.clone(),
                            fallback_name: Some(p1.title.clone()),
                        },
                        ArgSpec::Raw("kind", sq("colleague")),
                        ArgSpec::Raw("name", sq(&p2.title)),
                        ArgSpec::EntityRef {
                            field: "related_id",
                            kind: "person",
                            item: p2.clone(),
                            fallback_name: Some(p2.title.clone()),
                        },
                    ],
                },
                "opt_person_rel_link",
            ));
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                format!("Add pet dog named {pet_name} for {}", p1.title),
                TargetSpec::Do {
                    op: "person.add_relationship",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "person",
                            item: p1.clone(),
                            fallback_name: Some(p1.title.clone()),
                        },
                        ArgSpec::Raw("kind", sq("pet")),
                        ArgSpec::Raw("name", sq(pet_name)),
                        ArgSpec::Raw("pet", sq("dog")),
                    ],
                },
                "opt_person_rel_pet",
            ));
            candidates.push(sample(
                rng,
                Slice::S4,
                wi,
                format!("Save preferred work email {addr} for {}", p1.title),
                TargetSpec::Do {
                    op: "person.save_contact_point",
                    args: vec![
                        ArgSpec::EntityRef {
                            field: "id",
                            kind: "person",
                            item: p1.clone(),
                            fallback_name: Some(p1.title.clone()),
                        },
                        ArgSpec::Raw("kind", "email".to_owned()),
                        ArgSpec::Raw("value", sq(&addr)),
                        ArgSpec::Raw("label", sq("work")),
                        ArgSpec::Raw("preferred", "true".to_owned()),
                    ],
                },
                "opt_person_contact",
            ));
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
