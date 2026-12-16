use super::*;

const ROOM: &str = "room app_place key=\"notes\"
  header title=\"Notes\" subtitle=\"2 notes\"
    key add sym=\"Plus\" \"New note\" #header/add
    filter clear=#filter/clear
  band home=#band/home search=#band/search more=#band/more
    tab \"Notes\" sym=\"FileText\" selected #tab/notes
    tab \"Journal\" sym=\"PenLine\" #tab/journal
  ready
    section #section/starred \"Starred\"
      row #a \"Trip\" snippet=\"Pack boots\" meta=\"Edited today · Field\" chips=\"About · Ada\":accent trailing=\"2 of 5 done\":accent starred #a/swipe
    section #section/notes \"Notes\"
      row #b \"Reading\" snippet=\"See Trip\" meta=\"Edited today\" #b/swipe
";

const MATCHING: &str = "<h1>Notes</h1>
<button aria-label=\"Filter and sort\"></button><a aria-label=\"New note\"></a>
<p style=\"font-size: 13px\">12 notes</p>
<div style=\"font-size: 12px; letter-spacing: 0.4px\">Starred</div>
<!-- part:Row variant=\"snippet\" t0=\"Trip\" t1=\"2 of 5 done\" t2=\"Pack\" t3=\"Edited Wed 4 November · Field\" -->
<!-- part:Row variant=\"reference-chip\" t0=\"About · Ada\" -->
<div style=\"font-size: 12px; letter-spacing: 0.4px\">Notes</div>
<span style=\"flex-direction: column\">Notes</span><span style=\"flex-direction: column\">Journal</span><span style=\"flex-direction: column\">More</span>";

fn kinds(html: &str) -> Vec<String> {
    compare(html, ROOM)
        .iter()
        .map(|f| f.split(':').next().unwrap().to_owned())
        .collect()
}

#[test]
fn a_board_that_draws_what_the_room_draws_has_no_findings() {
    assert_eq!(compare(MATCHING, ROOM), Vec::<String>::new());
}

#[test]
fn a_missing_section_and_an_extra_tab_are_found() {
    let html = MATCHING
        .replace("<div style=\"font-size: 12px; letter-spacing: 0.4px\">Notes</div>", "")
        .replace("<span style=\"flex-direction: column\">More</span>", "<span style=\"flex-direction: column\">More</span><span style=\"flex-direction: column\">Tags</span>");
    assert_eq!(kinds(&html), ["extra", "missing"]);
}

#[test]
fn sections_in_the_wrong_order_and_in_the_wrong_case_are_found() {
    let html = MATCHING.replace(">Starred<", ">STARRED<");
    assert_eq!(kinds(&html), ["case"]);
    let section = |label: &str| {
        format!("<div style=\"font-size: 12px; letter-spacing: 0.4px\">{label}</div>")
    };
    let swapped = MATCHING
        .replace(&section("Starred"), "@@")
        .replace(&section("Notes"), &section("Starred"))
        .replace("@@", &section("Notes"));
    assert_eq!(kinds(&swapped), ["order"]);
}

#[test]
fn fixed_copy_that_differs_is_wording_and_data_is_not() {
    let html = MATCHING
        .replace("<h1>Notes</h1>", "<h1>Your notes</h1>")
        .replace("New note", "Add note")
        .replace("Trip", "Another trip")
        .replace("Edited Wed", "Changed Wed");
    assert_eq!(kinds(&html), ["wording", "wording", "wording"]);
}

#[test]
fn a_field_the_board_has_and_the_room_lacks_is_found_and_so_is_the_reverse() {
    let room = ROOM.replace(" trailing=\"2 of 5 done\":accent", "");
    assert_eq!(
        compare(MATCHING, &room)
            .iter()
            .map(|f| f.split(':').next().unwrap().to_owned())
            .collect::<Vec<_>>(),
        ["field"]
    );
    let html = MATCHING.replace(
        "<!-- part:Row variant=\"reference-chip\" t0=\"About · Ada\" -->",
        "",
    );
    assert_eq!(kinds(&html), ["missing"]);
}
