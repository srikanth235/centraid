use serde_json::json;

use super::room_support::{command, open, phone, status_of, tap, text};

const BANNER: &str = "to review";

fn seeded(handle: &centraid_core::Handle) -> String {
    let account = command(
        handle,
        "account.add",
        json!({ "title": "Checking", "type": "checking", "currency": "USD" }),
        "add-account",
    )["id"]
        .as_str()
        .expect("new account id")
        .to_owned();
    command(
        handle,
        "transaction.add",
        json!({ "account_id": account, "posted_on": "2026-11-14", "amount": "18.40", "flow": "out", "title": "Corner shop" }),
        "add-hand",
    );
    command(
        handle,
        "follow.statement",
        json!({
            "origin": { "ref": "match-ref", "label": "Checking", "fills": account },
            "records": [{ "external_id": "csv:market", "fields": {
                "title": "Market Stall", "posted_on": "2026-11-14", "amount": "18.40", "flow": "out"} }],
        }),
        "statement",
    );
    account
}

#[test]
fn the_banner_counts_the_queue_and_each_answer_is_reversible() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-review");
    seeded(&handle);

    let activity = text(&open(&handle, "money", true));
    assert!(activity.contains(&format!("3 {BANNER}")), "{activity}");

    let review = open(&handle, "money/review", false);
    let rendered = text(&review);
    for drawn in [
        "Need a category",
        "Same payment?",
        "Corner shop",
        "Market Stall",
    ] {
        assert!(rendered.contains(drawn), "{drawn}:\n{rendered}");
    }
    assert!(!rendered.contains("Marked different"), "{rendered}");
    let note = rendered
        .lines()
        .find(|line| line.contains("Same keeps the statement line"))
        .expect("the note");
    assert!(note.contains("small"), "{note}");

    let different = rendered
        .split('#')
        .find_map(|part| {
            part.split_whitespace()
                .next()
                .filter(|id| id.starts_with("review/different/"))
        })
        .expect("a Different key")
        .to_owned();
    let response = tap(&handle, review.instance, &different);
    let undo = status_of(&response.shown[0])
        .expect("an Undo")
        .action_selector_id
        .clone();
    assert!(!undo.is_empty());
    let rendered = text(&response.shown[0]);
    assert!(!rendered.contains("Same payment?"), "{rendered}");
    assert!(rendered.contains("Marked different · 1"), "{rendered}");
    let undone = tap(&handle, review.instance, &undo);
    assert!(text(&undone.shown[0]).contains("Same payment?"));
    let review = open(&handle, "money/review", false);
    let different = text(&review)
        .split('#')
        .find_map(|part| {
            part.split_whitespace()
                .next()
                .filter(|id| id.starts_with("review/different/"))
                .map(str::to_owned)
        })
        .expect("a Different key");
    tap(&handle, review.instance, &different);

    let activity = text(&open(&handle, "money", true));
    assert!(activity.contains(&format!("2 {BANNER}")), "{activity}");

    let listed = open(&handle, "money/review/different", false);
    let rendered = text(&listed);
    let row = rendered
        .split('#')
        .find_map(|part| {
            part.split_whitespace()
                .next()
                .filter(|id| id.starts_with("different/"))
        })
        .expect("a dismissed pair");
    let back = format!("{row}/back");
    tap(&handle, listed.instance, &back);
    let activity = text(&open(&handle, "money", true));
    assert!(activity.contains(&format!("3 {BANNER}")), "{activity}");

    let review = open(&handle, "money/review", false);
    let same = text(&review)
        .split('#')
        .find_map(|part| {
            part.split_whitespace()
                .next()
                .filter(|id| id.starts_with("review/same/"))
                .map(str::to_owned)
        })
        .expect("a Same key");
    let asked = tap(&handle, review.instance, &same);
    let rendered = text(&asked.shown[0]);
    assert!(rendered.contains("cannot be undone"), "{rendered}");
    let confirm = rendered
        .split('#')
        .find_map(|part| {
            part.split_whitespace()
                .next()
                .filter(|id| id.contains("confirm"))
                .map(str::to_owned)
        })
        .expect("a confirm key");
    let response = tap(&handle, review.instance, &confirm);
    let rendered = text(&response.shown[0]);
    assert!(!rendered.contains("Same payment?"), "{rendered}");
}

#[test]
fn a_question_takes_the_page_without_the_message_of_the_answer_before_it() {
    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-review-two");
    let account = seeded(&handle);
    command(
        &handle,
        "transaction.add",
        json!({ "account_id": account, "posted_on": "2026-11-12", "amount": "9.05", "flow": "out", "title": "Bakery" }),
        "add-second",
    );
    command(
        &handle,
        "follow.statement",
        json!({
            "origin": { "ref": "match-ref", "label": "Checking", "fills": account },
            "records": [{ "external_id": "csv:bakery", "fields": {
                "title": "Old Mill", "posted_on": "2026-11-12", "amount": "9.05", "flow": "out"} }],
        }),
        "second-statement",
    );
    let key = |page: &str, prefix: &str| {
        page.split('#')
            .filter_map(|part| part.split_whitespace().next())
            .find(|id| id.starts_with(prefix))
            .unwrap_or_else(|| panic!("no {prefix}:\n{page}"))
            .to_owned()
    };

    let review = open(&handle, "money/review", false);
    let first = key(&text(&review), "review/different/");
    let answered = tap(&handle, review.instance, &first);
    assert!(status_of(&answered.shown[0]).is_some());
    let next = key(&text(&answered.shown[0]), "review/same/");
    let asked = tap(&handle, review.instance, &next);
    assert!(text(&asked.shown[0]).contains("cannot be undone"));
    assert!(status_of(&asked.shown[0]).is_none());
}

#[test]
fn a_new_transaction_takes_the_payees_category_and_keeps_a_chosen_one() {
    use super::room_support::change_text_seq;

    let dir = tempfile::tempdir().expect("temporary directory");
    let handle = phone(dir.path(), "money-payee-category");
    let account = seeded(&handle);
    let category = command(
        &handle,
        "category.add",
        json!({ "title": "Eating out" }),
        "add-category",
    );
    let category = category["id"].as_str().expect("category id").to_owned();
    command(
        &handle,
        "transaction.add",
        json!({ "account_id": account, "posted_on": "2026-11-10", "amount": "6.00", "flow": "out", "title": "Third Wave", "category_id": category }),
        "add-coffee",
    );

    let form = open(&handle, "money/new", false);
    let drawn = text(&form);
    assert!(
        drawn
            .lines()
            .any(|line| line.trim().starts_with("form") && line.contains("stacked")),
        "{drawn}"
    );
    let typed = change_text_seq(&handle, form.instance, "field/title", 1, "third wave");
    let rendered = text(&typed.shown[0]);
    let chosen = |page: &str| {
        page.lines()
            .find(|line| line.contains("#field/category"))
            .unwrap_or_else(|| panic!("no category row:\n{page}"))
            .to_owned()
    };
    assert!(chosen(&rendered).contains("\"Eating out\""), "{rendered}");

    let list = tap(&handle, form.instance, "field/category")
        .shown
        .remove(0);
    tap(&handle, list.instance, "pick/none");
    let typed = change_text_seq(&handle, form.instance, "field/title", 2, "Third Wave");
    let rendered = text(&typed.shown[0]);
    assert!(chosen(&rendered).contains("\"No category\""), "{rendered}");
}
