//! `cargo xtask design --structure [Board…]` (#1301): each board that names a room snapshot in
//! `design/board-rooms.toml` is compared with that snapshot's header, tabs, controls, sections and
//! rows. Data (titles, snippets, names, dates) is ignored; blocks, order and fixed copy are not.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::design_boards::{MOCKUPS, Node, nodes, parse_open};

const ROOMS: &str = "design/board-rooms.toml";
const SNAPSHOTS: &str = "crates/screens/tests/rooms";

#[derive(Clone, Copy)]
enum Slot {
    Data,
    Field(&'static str),
    Lead(&'static str),
}

use Slot::{Data, Field, Lead};

type SlotMap = (&'static str, &'static str, &'static [(&'static str, Slot)]);

const SLOTS: &[SlotMap] = &[
    (
        "Row",
        "snippet",
        &[
            ("t0", Data),
            ("t1", Field("trailing")),
            ("t2", Field("snippet")),
            ("t3", Lead("Edited")),
        ],
    ),
    ("Row", "reference-chip", &[("t0", Field("chips"))]),
    (
        "Row",
        "plain",
        &[("t0", Data), ("t1", Data), ("t2", Field("meta_accent"))],
    ),
    ("Row", "check", &[("t0", Data)]),
    ("Row", "swipe", &[("t0", Data), ("t1", Field("meta"))]),
    (
        "Row",
        "neutral-initials",
        &[("t0", Data), ("t1", Data), ("t2", Field("meta"))],
    ),
    (
        "Row",
        "initials",
        &[
            ("t0", Data),
            ("t1", Data),
            ("t2", Field("meta")),
            ("t3", Field("chips")),
        ],
    ),
    (
        "Row",
        "initials-compromised",
        &[
            ("t0", Data),
            ("t1", Data),
            ("t2", Field("meta")),
            ("t3", Field("chips")),
        ],
    ),
];

const DATA_SECTIONS: &[&str] = &["section/letter/"];
const BAND_LABELS: &[&str] = &["Home", "Search", "More"];

fn is_filter(label: &str) -> bool {
    label.contains("ilter") || label.contains("ort")
}

fn is_chrome(label: &str) -> bool {
    label.starts_with("Back") || BAND_LABELS.contains(&label)
}

#[derive(Default)]
struct BoardFacts {
    title: Option<String>,
    subtitle: Option<String>,
    sections: Vec<String>,
    tabs: Vec<String>,
    controls: Vec<String>,
    rows: Vec<(String, Vec<(String, String)>)>,
}

fn style_has(style: &str, needles: &[&str]) -> bool {
    needles.iter().all(|n| style.contains(n))
}

fn board_facts(html: &str) -> BoardFacts {
    let mut facts = BoardFacts::default();
    let mut capture: Option<(&str, String)> = None;
    let mut body = false;
    for node in nodes(html) {
        match node {
            Node::Comment(text) => {
                if let Some(open) = parse_open(&format!("<!--{text}-->")) {
                    body = true;
                    facts.rows.push((open.name, open.attrs));
                }
            }
            Node::Tag(tag) if tag.closing => {
                if let Some((kind, text)) = capture
                    .take_if(|_| matches!(tag.name.as_str(), "h1" | "h2" | "p" | "div" | "span"))
                {
                    let text = text.trim().to_owned();
                    if text.is_empty() {
                        continue;
                    }
                    match kind {
                        "title" => facts.title = facts.title.take().or(Some(text)),
                        "subtitle" => facts.subtitle = facts.subtitle.take().or(Some(text)),
                        "section" => facts.sections.push(text),
                        _ => facts.tabs.push(text),
                    }
                }
            }
            Node::Tag(tag) => {
                let style = tag.get("style").unwrap_or("");
                capture = match tag.name.as_str() {
                    "h1" => Some(("title", String::new())),
                    "h2" => {
                        body = true;
                        Some(("section", String::new()))
                    }
                    "p" if !body && style.contains("font-size: 13px") => {
                        Some(("subtitle", String::new()))
                    }
                    "div" if style_has(style, &["letter-spacing", "font-size: 12px"]) => {
                        body = true;
                        Some(("section", String::new()))
                    }
                    "span" if style.contains("flex-direction: column") => {
                        Some(("tab", String::new()))
                    }
                    _ => capture,
                };
                if !body
                    && matches!(tag.name.as_str(), "button" | "a")
                    && let Some(label) = tag.get("aria-label")
                {
                    facts.controls.push(label.to_owned());
                }
            }
            Node::Text(text) => {
                if let Some((_, buf)) = capture.as_mut() {
                    buf.push_str(text);
                }
            }
            Node::Raw(_) => {}
        }
    }
    facts
}

#[derive(Default)]
struct RoomFacts {
    title: String,
    subtitle: String,
    tabs: Vec<String>,
    more: bool,
    keys: Vec<String>,
    filter: bool,
    sections: Vec<String>,
    rows: Vec<BTreeMap<String, String>>,
}

fn quoted(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix('"')?;
    let end = rest.find('"')?;
    Some((&rest[..end], &rest[end + 1..]))
}

fn words(rest: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut rest = rest.trim_start();
    while !rest.is_empty() {
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '=')
            .unwrap_or(rest.len());
        let (key, after) = rest.split_at(end);
        let (value, tail) = if let Some(value) = after.strip_prefix('=') {
            if let Some((inner, tail)) = quoted(value) {
                let stop = tail.find(char::is_whitespace).unwrap_or(tail.len());
                (inner.to_owned(), &tail[stop..])
            } else {
                let stop = value.find(char::is_whitespace).unwrap_or(value.len());
                (value[..stop].to_owned(), &value[stop..])
            }
        } else {
            (String::new(), after)
        };
        if !key.starts_with('#') && !key.is_empty() {
            out.insert(key.to_owned(), value);
        }
        rest = tail.trim_start();
    }
    out
}

fn room_facts(text: &str) -> RoomFacts {
    let mut room = RoomFacts::default();
    for line in text.lines() {
        let line = line.trim();
        let (head, rest) = line.split_once(' ').unwrap_or((line, ""));
        match head {
            "header" => {
                let at = words(rest);
                room.title = at.get("title").cloned().unwrap_or_default();
                room.subtitle = at.get("subtitle").cloned().unwrap_or_default();
            }
            "key" => {
                if let Some(at) = rest.find(" \"") {
                    room.keys
                        .extend(quoted(&rest[at + 1..]).map(|(label, _)| label.to_owned()));
                }
            }
            "filter" => room.filter = true,
            "band" => room.more = rest.contains("more="),
            "tab" => room
                .tabs
                .extend(quoted(rest).map(|(label, _)| label.to_owned())),
            "section" => {
                let id = rest.split(' ').next().unwrap_or("");
                if !DATA_SECTIONS.iter().any(|d| id.contains(d)) {
                    let label = rest.split_once(' ').and_then(|(_, tail)| quoted(tail));
                    room.sections
                        .extend(label.map(|(label, _)| label.to_owned()));
                }
            }
            "row" => {
                if let Some((_, tail)) = rest.split_once(' ')
                    && let Some((title, tail)) = quoted(tail)
                {
                    let mut at = words(tail);
                    at.insert("title".to_owned(), title.to_owned());
                    room.rows.push(at);
                }
            }
            _ => {}
        }
    }
    room
}

fn slots_of(part: &str, variant: &str) -> Option<&'static [(&'static str, Slot)]> {
    SLOTS
        .iter()
        .find(|(p, v, _)| *p == part && *v == variant)
        .map(|(_, _, slots)| *slots)
}

fn compare_list(out: &mut Vec<String>, what: &str, board: &[String], room: &[String]) {
    let same = |a: &String, b: &String| a.eq_ignore_ascii_case(b);
    let mut matched = Vec::new();
    let (mut loose_room, mut used) = (Vec::new(), vec![false; board.len()]);
    for want in room {
        let exact = board
            .iter()
            .enumerate()
            .find(|(i, b)| !used[*i] && *b == want);
        let near = board
            .iter()
            .enumerate()
            .find(|(i, b)| !used[*i] && same(b, want));
        match (exact, near) {
            (Some((i, _)), _) => {
                used[i] = true;
                matched.push(i);
            }
            (None, Some((i, b))) => {
                used[i] = true;
                matched.push(i);
                out.push(format!(
                    "case: {what} \"{b}\" on the board, \"{want}\" in the room"
                ));
            }
            _ => loose_room.push(want),
        }
    }
    let loose_board: Vec<&String> = board
        .iter()
        .enumerate()
        .filter(|(i, _)| !used[*i])
        .map(|(_, b)| b)
        .collect();
    let paired = loose_room.len().min(loose_board.len());
    for (b, r) in loose_board.iter().zip(&loose_room) {
        out.push(format!(
            "wording: {what} \"{b}\" on the board, \"{r}\" in the room"
        ));
    }
    for r in &loose_room[paired..] {
        out.push(format!(
            "missing: {what} \"{r}\" is in the room, not on the board"
        ));
    }
    for b in &loose_board[paired..] {
        out.push(format!(
            "extra: {what} \"{b}\" is on the board, not in the room"
        ));
    }
    if matched.windows(2).any(|w| w[0] > w[1]) {
        out.push(format!(
            "order: {what} read {board:?} on the board, {room:?} in the room"
        ));
    }
}

fn count_shape(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_ascii_digit() { 'N' } else { c })
        .fold(String::new(), |mut acc, c| {
            if !(c == 'N' && acc.ends_with('N')) {
                acc.push(c);
            }
            acc
        })
}

/// What the board and the room snapshot disagree about, one line each: `kind: detail`.
#[must_use]
pub fn compare(html: &str, snapshot: &str) -> Vec<String> {
    let board = board_facts(html);
    let room = room_facts(snapshot);
    let mut out = Vec::new();
    match (&board.title, room.title.as_str()) {
        (Some(b), r) if b != r && !r.is_empty() => {
            out.push(format!(
                "wording: title \"{b}\" on the board, \"{r}\" in the room"
            ));
        }
        _ => {}
    }
    match (&board.subtitle, room.subtitle.as_str()) {
        (Some(b), "") => out.push(format!(
            "extra: subtitle \"{b}\" is on the board, not in the room"
        )),
        (None, r) if !r.is_empty() => {
            out.push(format!(
                "missing: subtitle \"{r}\" is in the room, not on the board"
            ));
        }
        (Some(b), r) if count_shape(b) != count_shape(r) => {
            out.push(format!(
                "wording: subtitle \"{b}\" on the board, \"{r}\" in the room"
            ));
        }
        _ => {}
    }
    let mut tabs = room.tabs.clone();
    if room.more {
        tabs.push("More".to_owned());
    }
    compare_list(&mut out, "tab", &board.tabs, &tabs);
    compare_list(&mut out, "section", &board.sections, &room.sections);
    let mut controls: Vec<String> = Vec::new();
    for label in &board.controls {
        if !is_filter(label) && !is_chrome(label) && !controls.contains(label) {
            controls.push(label.clone());
        }
    }
    compare_list(&mut out, "control", &controls, &room.keys);
    match (room.filter, board.controls.iter().any(|l| is_filter(l))) {
        (true, false) => {
            out.push("missing: control filter is in the room, not on the board".to_owned())
        }
        (false, true) => {
            out.push("extra: control filter is on the board, not in the room".to_owned())
        }
        _ => {}
    }
    rows(&mut out, &board, &room);
    out
}

fn rows(out: &mut Vec<String>, board: &BoardFacts, room: &RoomFacts) {
    let mut drawn: Vec<&str> = Vec::new();
    let mut seen = Vec::new();
    let mut with_map = false;
    for (name, attrs) in &board.rows {
        let variant = attrs
            .iter()
            .find(|(k, _)| k == "variant")
            .map_or("", |(_, v)| v.as_str());
        let Some(slots) = slots_of(name, variant).filter(|_| name == "Row") else {
            continue;
        };
        with_map = true;
        for (slot, kind) in slots {
            let value = attrs
                .iter()
                .find(|(k, _)| k == slot)
                .map_or("", |(_, v)| v.as_str());
            if value.is_empty() {
                continue;
            }
            match *kind {
                Data => {}
                Field(field) => {
                    drawn.push(field);
                    let tag = format!("{variant}/{slot}");
                    if !room.rows.iter().any(|r| r.contains_key(field)) && !seen.contains(&tag) {
                        out.push(format!(
                            "field: Row {variant} {slot} \"{value}\" has no field {field} in the room's rows"
                        ));
                        seen.push(tag);
                    }
                }
                Lead(lead) => {
                    drawn.push("meta");
                    let metas = room.rows.iter().filter_map(|r| r.get("meta"));
                    if !value.starts_with(lead) || metas.clone().any(|m| !m.starts_with(lead)) {
                        let theirs = metas.clone().next().map_or("", String::as_str);
                        out.push(format!(
                            "wording: Row {variant} {slot} \"{value}\" on the board, \"{theirs}\" in the room"
                        ));
                    }
                }
            }
        }
    }
    if !with_map {
        return;
    }
    let mapped = SLOTS
        .iter()
        .flat_map(|(_, _, slots)| slots.iter())
        .filter_map(|(_, kind)| match kind {
            Field(field) => Some(*field),
            Lead(_) => Some("meta"),
            Data => None,
        });
    let mut told = Vec::new();
    for field in mapped {
        if told.contains(&field) || drawn.contains(&field) {
            continue;
        }
        if let Some(row) = room.rows.iter().find(|r| r.contains_key(field)) {
            told.push(field);
            let example = row[field].clone();
            out.push(format!(
                "missing: the room's rows draw {field} (\"{example}\"), no row on the board does"
            ));
        }
    }
}

fn snapshot_path(root: &Path, name: &str) -> std::path::PathBuf {
    if name.contains('/') {
        root.join(name)
    } else {
        root.join(SNAPSHOTS)
            .join(format!("{}.txt", name.trim_end_matches(".txt")))
    }
}

/// The boards that name a snapshot: `(board, snapshot name)`, in `board-rooms.toml` order.
///
/// # Errors
/// An unreadable or malformed `board-rooms.toml`.
pub fn mapped(root: &Path) -> Result<Vec<(String, String)>> {
    let text =
        std::fs::read_to_string(root.join(ROOMS)).with_context(|| format!("read {ROOMS}"))?;
    let table: toml::Table = text.parse().with_context(|| format!("parse {ROOMS}"))?;
    let table = table
        .get("boards")
        .and_then(toml::Value::as_table)
        .unwrap_or(&table);
    Ok(table
        .iter()
        .filter_map(|(board, entry)| {
            let snapshot = entry.get("snapshot")?.as_str()?;
            Some((board.clone(), snapshot.to_owned()))
        })
        .collect())
}

/// Print every finding for `only` (or every mapped board) and fail when there is one.
///
/// # Errors
/// A finding, or a board or snapshot that cannot be read.
pub fn run(root: &Path, only: &[String]) -> Result<()> {
    let mut findings = 0;
    let mut boards = 0;
    for (board, snapshot) in mapped(root)? {
        let short = board.trim_end_matches(".dc.html");
        if !only.is_empty() && !only.iter().any(|o| o.trim_end_matches(".dc.html") == short) {
            continue;
        }
        let html = std::fs::read_to_string(root.join(MOCKUPS).join(format!("{short}.dc.html")))
            .with_context(|| format!("read board {short}"))?;
        let path = snapshot_path(root, &snapshot);
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("read snapshot {}", path.display()))?;
        boards += 1;
        for line in compare(&html, &text) {
            println!("{short}: {line}");
            findings += 1;
        }
    }
    println!("design structure: {findings} finding(s) in {boards} board(s) with a snapshot");
    if findings > 0 {
        bail!("{findings} structure finding(s)");
    }
    Ok(())
}

#[cfg(test)]
#[path = "design_structure_tests.rs"]
mod tests;
