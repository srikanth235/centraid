use centraid_assist::ground::VaultMatch;
use centraid_assist_eval::Slice;
use centraid_domain::chat_dialect::select_where;

use super::{
    ArgSpec, CATS, Candidate, MONTHS, NEW_TASKS_TRAIN, SeededRng, SeededWorld, Split, StepSpec,
    TargetSpec, WEEKDAYS, corpus, fill, pick, sample, sq,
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
    for _ in 0..rounds {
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
                format!("flow = 'out' AND transfer = false AND during('{period}')"),
            ),
            (
                "read_category_month",
                "sum(amount)",
                format!(
                    "flow = 'out' AND category_id = ref({}) AND during('{period}')",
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
            let target = TargetSpec::Fixed(select_where(cols, "transaction", &filter));
            candidates.push(sample(rng, Slice::S3, wi, text, target, family));
        }
        let payment = pick(&w.entities.unique_txn_ids, rng);
        for (family, op, id, key, reference) in [
            (
                "mt_transaction_account",
                "transaction.edit",
                "id",
                "account_id",
                account.title.as_str(),
            ),
            (
                "mt_transaction_category",
                "transaction.categorize",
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
                    "transaction",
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
        if a == b {
            continue;
        }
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
