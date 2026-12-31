use centraid_core::Handle;
use centraid_domain::apps::health::food as reads;
use centraid_domain::read::Args;
use centraid_vault::clock::{Ids as _, SeededIds};
use serde_json::{Value, json};

use super::room_support::{
    change_flag, change_option, change_text_seq, command, first, key_of, open, phone, reader,
    shown_at, status_of, tap, text,
};

const TODAY: &str = "2026-11-26";
const YESTERDAY: &str = "2026-11-25";
const FOOD: &str = "health/food";

fn ate(handle: &Handle, day: &str, meal: &str, name: &str, more: Value) -> String {
    let id = SeededIds::new(format!("{day}{meal}{name}")).next();
    let mut input = json!({ "id": id, "day": day, "meal": meal, "title": name });
    for (field, value) in more.as_object().expect("fields") {
        input[field] = value.clone();
    }
    command(handle, "food_entry.add", input, &id);
    id
}

fn eaten(handle: &Handle) -> Vec<(String, String, Option<f64>)> {
    reader(handle)
        .run(&reads::DAY, &Args::new().day("day", TODAY))
        .expect("today's food")
        .rows
        .into_iter()
        .map(|food| (food.entry.meal, food.entry.title, food.entry.kcal))
        .collect()
}

#[test]
fn the_day_says_what_its_total_leaves_out_and_invents_no_zero() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "food-day");
    let empty = text(&open(&handle, FOOD, false));
    assert!(empty.contains("Nothing recorded today."), "{empty}");
    assert!(!empty.contains("kcal"), "{empty}");

    ate(&handle, TODAY, "snacks", "Samosa", json!({}));
    let page = text(&open(&handle, FOOD, false));
    assert!(!page.contains("so far"), "{page}");
    assert!(page.contains("No figure"), "{page}");

    ate(
        &handle,
        TODAY,
        "lunch",
        "Dal and rice",
        json!({ "amount": "1 plate", "kcal": 560, "protein_g": 18 }),
    );
    ate(&handle, TODAY, "lunch", "Curd", json!({ "kcal": 90 }));
    let page = text(&open(&handle, FOOD, false));
    assert!(page.contains("650 kcal so far"), "{page}");
    assert!(page.contains("18 g"), "{page}");
    assert!(!page.contains("Carbs"), "{page}");
    assert!(
        page.contains("1 item has no figure, so it is not in the total."),
        "{page}"
    );
    let (lunch, snacks) = (page.find("Lunch"), page.find("Snacks"));
    assert!(lunch < snacks, "{page}");
}

#[test]
fn a_new_food_needs_only_its_name() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "food-new");
    let page = open(&handle, FOOD, false);
    let sheet = shown_at(&tap(&handle, page.instance, "key/add"), "health/food/new");
    change_option(&handle, sheet.instance, "meal", "dinner");
    change_text_seq(&handle, sheet.instance, "field/search", 1, "Paneer wrap");
    change_text_seq(&handle, sheet.instance, "field/kcal", 1, "lots");
    let refused = first(tap(&handle, sheet.instance, "form/save"));
    assert_eq!(key_of(&refused), "health/food/new");
    assert!(eaten(&handle).is_empty());
    change_text_seq(&handle, sheet.instance, "field/kcal", 2, "");
    let page = first(tap(&handle, sheet.instance, "form/save"));
    assert_eq!(key_of(&page), FOOD);
    assert_eq!(
        status_of(&page).expect("a line").sentence,
        "Paneer wrap added to dinner"
    );
    assert_eq!(
        eaten(&handle),
        [("dinner".to_owned(), "Paneer wrap".to_owned(), None)]
    );
}

#[test]
fn a_food_eaten_often_is_one_tap_with_its_last_figures() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "food-often");
    ate(
        &handle,
        "2026-11-23",
        "lunch",
        "Dal",
        json!({ "kcal": 500 }),
    );
    ate(
        &handle,
        "2026-11-24",
        "lunch",
        "dal",
        json!({ "kcal": 560 }),
    );
    ate(&handle, "2026-11-24", "lunch", "Pizza", json!({}));
    let page = open(&handle, "health/food/new", false);
    let said = text(&page);
    assert!(said.contains("You eat often"), "{said}");
    assert!(said.contains("560 kcal"), "{said}");
    assert!(!said.contains("Pizza"), "{said}");
    let row = |said: &str| {
        let at = said.find("#add/").expect("a food to add") + 1;
        said[at..]
            .split_whitespace()
            .next()
            .expect("an id")
            .to_owned()
    };
    tap(&handle, page.instance, &row(&said));
    assert_eq!(eaten(&handle).len(), 1);
    assert_eq!(eaten(&handle)[0].2, Some(560.0));

    let found = first(change_text_seq(
        &handle,
        page.instance,
        "field/search",
        1,
        "piz",
    ));
    let said = text(&found);
    assert!(
        said.contains("Pizza") && !said.contains("560 kcal"),
        "{said}"
    );
}

#[test]
fn yesterdays_meal_comes_back_whole_and_one_undo_takes_it_away() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "food-yesterday");
    ate(&handle, YESTERDAY, "dinner", "Roti", json!({ "kcal": 240 }));
    ate(
        &handle,
        YESTERDAY,
        "dinner",
        "Sabzi",
        json!({ "kcal": 180 }),
    );
    ate(&handle, YESTERDAY, "lunch", "Rice", json!({}));
    let sheet = open(&handle, "health/food/new", false);
    let dinner = first(change_option(&handle, sheet.instance, "meal", "dinner"));
    let said = text(&dinner);
    assert!(said.contains("Same as yesterday’s dinner"), "{said}");
    assert!(said.contains("2 foods · 420 kcal"), "{said}");
    let added = first(tap(&handle, sheet.instance, "yesterday"));
    assert_eq!(
        status_of(&added).expect("a line").sentence,
        "2 foods added to dinner"
    );
    assert_eq!(eaten(&handle).len(), 2);
    tap(&handle, sheet.instance, "status/undo");
    assert!(eaten(&handle).is_empty());
}

#[test]
fn an_entry_is_edited_in_place() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "food-edit");
    let id = ate(
        &handle,
        TODAY,
        "lunch",
        "Curd",
        json!({ "kcal": 90, "fat_g": 4.5 }),
    );
    let page = open(&handle, FOOD, false);
    let form = first(tap(&handle, page.instance, &format!("food/{id}")));
    assert!(text(&form).contains("4.5"), "{}", text(&form));
    change_text_seq(&handle, form.instance, "field/kcal", 1, "");
    change_option(&handle, form.instance, "meal", "breakfast");
    let page = first(tap(&handle, form.instance, "form/save"));
    assert_eq!(key_of(&page), FOOD);
    assert_eq!(
        eaten(&handle),
        [("breakfast".to_owned(), "Curd".to_owned(), None)]
    );
}

#[test]
fn protein_carbs_and_fat_open_on_request() {
    let dir = tempfile::tempdir().expect("tempdir");
    let handle = phone(dir.path(), "food-more");
    let sheet = open(&handle, "health/food/new", false);
    assert!(!text(&sheet).contains("#field/protein_g"));
    let more = first(change_flag(&handle, sheet.instance, "field/more", true));
    assert!(text(&more).contains("#field/protein_g"), "{}", text(&more));
}
