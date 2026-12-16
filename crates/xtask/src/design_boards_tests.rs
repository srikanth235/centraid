use std::path::{Path, PathBuf};

use super::*;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

const SHELL: &str = "<!doctype html>\n<html><head><title>T</title></head><body><x-dc>\n<helmet>\n<link rel=\"stylesheet\" href=\"./tokens.css\">\n<link href=\"https://fonts.googleapis.com/css2?family=Geist:wght@400;500;600;700&amp;display=swap\" rel=\"stylesheet\">\n</helmet>\n";

fn board(body: &str) -> String {
    format!("{SHELL}<div style=\"width: 390px;\">\n{body}\n</div>\n</x-dc></body></html>\n")
}

/// `boards.json` for these files: parts on `parts`, every other board on `light`, one group each.
fn manifest(files: &[&str]) -> serde_json::Value {
    let entry =
        |name: &&str| serde_json::json!({"name": name.trim_end_matches(".dc.html"), "title": name});
    let (parts, light): (Vec<&str>, Vec<&str>) = files.iter().partition(|n| n.starts_with("Part"));
    serde_json::json!({"pages": [
        {"id": "parts", "name": "Parts", "groups": [{"title": "Parts", "boards": parts.iter().map(entry).collect::<Vec<_>>()}]},
        {"id": "light", "name": "Light", "groups": [{"title": "Screens", "boards": light.iter().map(entry).collect::<Vec<_>>()}]}
    ]})
}

/// A scratch tree: `design/mockups/<files>`, the wording table, and `boards.json` listing every board.
fn tree(files: &[(&str, String)]) -> PathBuf {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let root = std::env::temp_dir().join(format!(
        "xtask-boards-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let dir = root.join(MOCKUPS);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(root.join(".agents/skills/design")).unwrap();
    std::fs::write(
        root.join(WORDING),
        "| Say | Never |\n| --- | --- |\n| backup device | gateway, laptop |\n| try again | Retry |\n",
    )
    .unwrap();
    for (name, text) in files {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let names: Vec<&str> = files.iter().map(|(n, _)| *n).collect();
    std::fs::write(dir.join(MANIFEST), manifest(&names).to_string()).unwrap();
    root
}

fn problems(files: &[(&str, String)]) -> Vec<String> {
    let root = tree(files);
    let tokens = Tokens::load(&repo()).unwrap();
    let generated = generate(&root, &tokens).unwrap();
    let _ = std::fs::remove_dir_all(&root);
    generated.problems
}

#[test]
fn boards_json_and_the_board_files_must_agree() {
    let root = tree(&[
        ("A.dc.html", board("<p>a</p>")),
        ("Unlisted.dc.html", board("<p>u</p>")),
    ]);
    let dir = root.join(MOCKUPS);
    let mut listed = manifest(&["A.dc.html", "Deleted.dc.html", "A.dc.html"]);
    listed["pages"][1]["id"] = "dark".into();
    std::fs::write(dir.join(MANIFEST), listed.to_string()).unwrap();
    let generated = generate(&root, &Tokens::load(&repo()).unwrap()).unwrap();
    let problems = generated.problems.join("\n");
    for expect in [
        "boards.json: Deleted has no board file",
        "boards.json: A is listed twice",
        "boards.json: page dark is not one of",
        "Unlisted.dc.html: a board file with no entry in boards.json",
    ] {
        assert!(problems.contains(expect), "{expect}: {problems}");
    }
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn entries_keep_the_order_page_and_group_of_boards_json() {
    let root = tree(&[
        ("B.dc.html", board("<p>b</p>")),
        ("A.dc.html", board("<p>a</p>")),
        ("PartRow.dc.html", board("<p>r</p>")),
    ]);
    let list = entries(&root.join(MOCKUPS)).unwrap();
    let seen: Vec<(&str, &str, &str)> = list
        .iter()
        .map(|e| (e.name.as_str(), e.page.as_str(), e.group.as_str()))
        .collect();
    assert_eq!(
        seen,
        [
            ("PartRow", "parts", "Parts"),
            ("B", "light", "Screens"),
            ("A", "light", "Screens")
        ]
    );
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_dark_twin_on_disk_is_stale_and_a_board_may_not_set_its_theme() {
    let root = tree(&[
        ("A.dc.html", board("<p>a</p>")),
        ("ADark.dc.html", board("<p>a</p>")),
        ("B.dc.html", board("<p data-theme=\"dark\">b</p>")),
    ]);
    let dir = root.join(MOCKUPS);
    std::fs::write(
        dir.join(MANIFEST),
        manifest(&["A.dc.html", "B.dc.html"]).to_string(),
    )
    .unwrap();
    let generated = generate(&root, &Tokens::load(&repo()).unwrap()).unwrap();
    assert_eq!(generated.stale, [format!("{MOCKUPS}/ADark.dc.html")]);
    let problems = generated.problems.join("\n");
    assert!(
        problems.contains("B.dc.html: sets data-theme"),
        "{problems}"
    );
    assert!(!problems.contains("ADark"), "{problems}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_frame_states_the_board_size() {
    assert_eq!(frame_size(&board("<p>x</p>")), Some((390, None)));
    let fixed = SHELL.to_owned()
        + "<main style=\"width:412px;height:915px;margin:auto\"><div style=\"width: 10px; height: 10px;\"></div></main>";
    assert_eq!(frame_size(&fixed), Some((412, Some(915))));
    let grows = SHELL.to_owned() + "<div style=\"width:1280px;min-height:1480px\"></div>";
    assert_eq!(frame_size(&grows), Some((1280, Some(1480))));
    let classed = SHELL.to_owned() + "<div class=\"page\"></div>";
    assert_eq!(frame_size(&classed), None);
    assert!(
        problems(&[("A.dc.html", classed)])
            .iter()
            .any(|p| p.contains("A.dc.html: the board frame")),
    );
}

#[test]
fn a_board_that_loads_no_face_is_found() {
    let bare = "<!doctype html>\n<html><head><title>T</title></head><body><x-dc>\n<helmet>\n<link rel=\"stylesheet\" href=\"./tokens.css\">\n</helmet>\n<div style=\"width: 390px;\"><p>x</p></div>\n</x-dc></body></html>\n";
    assert!(!loads_face(bare));
    assert!(loads_face(&board("<p>x</p>")));
    assert!(loads_face(&bare.replace(
        "width: 390px;",
        "width: 390px; font-family: var(--font-sans);"
    )));
    assert!(loads_face(&bare.replace(
        "</helmet>",
        "<link href=\"https://fonts.googleapis.com/css2?family=Roboto+Flex\" rel=\"stylesheet\">\n</helmet>"
    )));
    assert!(!loads_face(&bare.replace(
        "width: 390px;",
        "width: 390px; font-family: Geist, system-ui, sans-serif;"
    )));
    assert!(
        problems(&[("A.dc.html", bare.to_owned())])
            .iter()
            .any(|p| p.starts_with("A.dc.html: does not load Geist")),
    );
    assert!(
        !problems(&[("A.dc.html", board("<p>x</p>"))])
            .iter()
            .any(|p| p.contains("does not load Geist")),
    );
}

#[test]
fn a_raw_colour_is_found_wherever_it_is_written() {
    for raw in [
        "color: #1C1B19",
        "background: rgba(0,0,0,0.5)",
        "border: 1px solid white",
        "box-shadow: 0 1px 2px rgb(0 0 0 / 10%)",
        "background: linear-gradient(red, var(--a))",
    ] {
        assert!(writes_raw_colour(raw), "{raw}");
    }
    for clean in [
        "color: var(--text-ink)",
        "background: transparent",
        "white-space: nowrap",
        "font-family: 'Geist Mono', monospace",
        "background: url(\"data:image/svg+xml,%23fff\")",
        "content: \"#fff\"",
        "fill: currentColor",
    ] {
        assert!(!writes_raw_colour(clean), "{clean}");
    }
}

#[test]
fn a_raw_colour_fails_unless_its_element_is_kept() {
    let found = problems(&[(
        "A.dc.html",
        board(
            "<div style=\"color: #FFF\"></div>\n<div data-keep style=\"background: #123456\"><i style=\"color: red\"></i></div>",
        ),
    )]);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("raw colour"), "{found:?}");
}

#[test]
fn a_link_to_no_board_and_a_button_in_a_link_fail_and_data_next_waits() {
    let found = problems(&[
        (
            "A.dc.html",
            board(
                "<a href=\"Nowhere.dc.html\"><button>Go</button></a>\n<a data-next=\"Later\">x</a>\n<a href=\"B.dc.html\">b</a>",
            ),
        ),
        ("B.dc.html", board("<a data-next=\"A\">a</a>")),
    ]);
    let all = found.join("\n");
    assert!(
        all.contains("A.dc.html: a link to Nowhere.dc.html, which is no board"),
        "{all}"
    );
    assert!(all.contains("a <button> inside a board link"), "{all}");
    assert!(
        all.contains("B.dc.html: data-next=\"A\" names a board that exists now"),
        "{all}"
    );
    assert!(!all.contains("Later"), "{all}");
}

#[test]
fn the_retired_words_and_every_never_word_fail_but_the_command_a_member_types_does_not() {
    let found = problems(&[(
        "A.dc.html",
        board(
            "<p>Agenda</p><p>What Docs may read</p><p aria-label=\"Retry\">x</p><p>Run centraid-gateway pair</p><p>A gateway, a laptop</p>",
        ),
    )]);
    let all = found.join("\n");
    assert!(all.contains("the retired word \"Agenda\""), "{all}");
    assert!(all.contains("\"What … may read\" row"), "{all}");
    assert!(all.contains("\"Retry\""), "{all}");
    assert!(all.contains("\"gateway\""), "{all}");
    assert!(all.contains("\"laptop\""), "{all}");
    let clean = problems(&[("A.dc.html", board("<p>Run centraid-gateway pair</p>"))]);
    assert!(clean.is_empty(), "{clean:?}");
}

#[test]
fn unicode_windows_and_matches_stay_on_character_boundaries() {
    let boundary_split = format!("what {}— may read", "a".repeat(64));
    assert!(!what_may_read(&boundary_split));
    assert!(what_may_read("what Café may read"));
    assert!(find_word("aé é", "é"));
}

#[test]
fn a_comment_is_a_problem_but_a_part_marker_is_not() {
    let found = problems(&[("A.dc.html", board("<!-- history -->\n<p>x</p>"))]);
    assert!(
        found.iter().any(|p| p.contains("HTML comment")),
        "{found:?}"
    );
    let marker = problems(&[("A.dc.html", part(&[("light", "<p>x</p>")]))]);
    assert!(
        !marker.iter().any(|p| p.contains("HTML comment")),
        "{marker:?}"
    );
}

fn part(variants: &[(&str, &str)]) -> String {
    let body: String = variants
        .iter()
        .map(|(name, html)| format!("<!-- variant:{name} -->\n{html}\n<!-- /variant -->\n"))
        .collect();
    board(&body)
}

#[test]
fn a_part_marker_fills_the_variant_and_its_slots_and_a_hand_edit_names_the_part_file() {
    let row = part(&[
        (
            "plain",
            "<div class=\"row\"><span data-slot=\"title\">Title</span></div>",
        ),
        (
            "dimmed",
            "<div class=\"row dim\"><span data-slot=\"title\">Title</span></div>",
        ),
    ]);
    let ok = board(
        "  <!-- part:Row variant=\"dimmed\" title=\"Dentist\" -->\n  <div class=\"row dim\"><span data-slot=\"title\">Dentist</span></div>\n  <!-- /part -->",
    );
    let hand_edited = board(
        "  <!-- part:Row variant=\"dimmed\" title=\"Dentist\" -->\n  <div class=\"row\"><span data-slot=\"title\">Dentist</span></div>\n  <!-- /part -->",
    );
    assert!(problems(&[("PartRow.dc.html", row.clone()), ("A.dc.html", ok)]).is_empty());
    let found = problems(&[("PartRow.dc.html", row), ("A.dc.html", hand_edited)]);
    assert!(
        found.iter().any(|p| p.contains("A.dc.html: part Row is not what the generator writes; edit PartRow.dc.html, not A.dc.html")),
        "{found:?}"
    );
}

#[test]
fn an_unknown_an_unclosed_and_a_stray_part_marker_fail() {
    let row = part(&[("plain", "<p>x</p>")]);
    for (body, expect) in [
        ("<!-- part:Nope -->\n<!-- /part -->", "unknown part Nope"),
        ("<!-- part:Row -->\n<p>x</p>", "no closing"),
        ("<p>x</p>\n<!-- /part -->", "no opening marker"),
        (
            "<!-- part:Row variant=\"none\" -->\n<!-- /part -->",
            "no variant none",
        ),
    ] {
        let found = problems(&[("PartRow.dc.html", row.clone()), ("A.dc.html", board(body))]);
        assert!(
            found.iter().any(|p| p.contains(expect)),
            "{expect}: {found:?}"
        );
    }
}

#[test]
fn the_never_column_is_read_from_the_wording_table() {
    let table = "| Say | Never |\n| --- | --- |\n| backup device | gateway, laptop, NAS |\n| photo | photograph |\n\nprose";
    assert_eq!(
        never_words(table),
        ["gateway", "laptop", "NAS", "photograph"]
    );
}

#[test]
fn the_committed_tokens_css_has_every_role_in_both_schemes() {
    let tokens = Tokens::load(&repo()).unwrap();
    let css = tokens_css(&tokens);
    let (light, dark) = css.split_once("[data-theme=\"dark\"]").unwrap();
    for role in css_roles(&tokens) {
        assert!(
            light.contains(&format!("--{}: {};", role.name, role.light)),
            "{}",
            role.name
        );
        assert!(
            dark.contains(&format!("--{}: {};", role.name, role.dark)),
            "{}",
            role.name
        );
    }
}
