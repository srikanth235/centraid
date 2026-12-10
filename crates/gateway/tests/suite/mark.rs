//! The mark `pair` prints above the QR code: four rooms around an open heart in colour on a terminal, nothing otherwise.

use std::ffi::OsStr;

use centraid_gateway::mark::{color_enabled, lines};

fn strip(line: &str) -> String {
    let mut plain = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            for end in chars.by_ref() {
                if end == 'm' {
                    break;
                }
            }
        } else {
            plain.push(c);
        }
    }
    plain
}

#[test]
fn colour_is_for_a_terminal_without_no_color() {
    assert!(color_enabled(true, None));
    assert!(color_enabled(true, Some(OsStr::new(""))));
    assert!(!color_enabled(true, Some(OsStr::new("1"))));
    assert!(!color_enabled(false, None));
    assert!(!color_enabled(false, Some(OsStr::new("1"))));
}

#[test]
fn plain_output_carries_no_mark() {
    assert!(lines(false).is_empty());
}

#[test]
fn the_mark_is_seven_rows_of_fourteen_columns_and_a_blank_line() {
    let mark = lines(true);
    assert_eq!(mark.len(), 8);
    assert_eq!(mark[7], "");
    for row in &mark[..7] {
        assert_eq!(strip(row).chars().count(), 14, "{row:?}");
        assert!(row.ends_with("\x1b[0m"));
    }
}

#[test]
fn the_four_rooms_sit_clockwise_around_an_open_heart() {
    let mark = lines(true);
    let shapes: Vec<String> = mark[..7].iter().map(|row| strip(row)).collect();
    assert_eq!(
        shapes,
        [
            "▀▀▀▀▀▀▀▀▀ ▀▀▀▀",
            "▀▀▀▀▀▀▀▀▀ ▀▀▀▀",
            "▄▄▄▄      ▀▀▀▀",
            "▀▀▀▀      ▀▀▀▀",
            "▀▀▀▀      ▀▀▀▀",
            "▀▀▀▀ ▀▀▀▀▀▀▀▀▀",
            "▀▀▀▀ ▀▀▀▀▀▀▀▀▀",
        ]
    );
}

#[test]
fn each_room_has_its_brand_colour_in_its_corner() {
    let mark = lines(true);
    let teal = mark[0].find("38;2;0;206;190").expect("teal on top");
    let violet = mark[0]
        .find("38;2;120;60;255")
        .expect("violet on the right");
    assert!(teal < violet);
    let rose = mark[3].find("38;2;255;45;108").expect("rose on the left");
    let violet_below = mark[3].find("38;2;120;60;255").expect("violet continues");
    assert!(rose < violet_below);
    let gold = mark[6].find("38;2;255;184;0").expect("gold on the bottom");
    let rose_bottom = mark[6]
        .find("38;2;255;45;108")
        .expect("rose reaches the bottom");
    assert!(rose_bottom < gold);
    assert!(!mark[3].contains("38;2;0;206;190"), "the heart is open");
}
