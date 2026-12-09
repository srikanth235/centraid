//! The Centraid mark as terminal colour blocks, printed above the pairing QR.
//!
//! The geometry is the app's mark on a 120 grid: four rooms around an open
//! heart, one terminal pixel per 6 units, so 14 columns by 14 pixel rows, drawn
//! as 7 rows of half blocks. The brand colours do not change with the terminal.

use std::ffi::OsStr;

type Rgb = (u8, u8, u8);

const SIZE: usize = 14;
const RESET: &str = "\x1b[0m";

const TEAL: Rgb = (0x00, 0xCE, 0xBE);
const VIOLET: Rgb = (0x78, 0x3C, 0xFF);
const GOLD: Rgb = (0xFF, 0xB8, 0x00);
const ROSE: Rgb = (0xFF, 0x2D, 0x6C);

/// The room each pixel belongs to, as `(first column, last column, first row,
/// last row, colour)`: A top, B right, C bottom, D left.
const ROOMS: [(usize, usize, usize, usize, Rgb); 4] = [
    (0, 8, 0, 3, TEAL),
    (10, 13, 0, 8, VIOLET),
    (5, 13, 10, 13, GOLD),
    (0, 3, 5, 13, ROSE),
];

/// Whether the terminal is told to draw colour: stdout is a terminal and
/// `NO_COLOR` is unset or empty (no-color.org).
#[must_use]
pub fn color_enabled(stdout_is_terminal: bool, no_color: Option<&OsStr>) -> bool {
    stdout_is_terminal && no_color.is_none_or(OsStr::is_empty)
}

/// The mark's lines followed by one blank line, or nothing when `is_color` is
/// false, so piped and `NO_COLOR` output stays exactly what it was.
#[must_use]
pub fn lines(is_color: bool) -> Vec<String> {
    if !is_color {
        return Vec::new();
    }
    let mut rows: Vec<String> = (0..SIZE / 2).map(row).collect();
    rows.push(String::new());
    rows
}

fn pixel(column: usize, row: usize) -> Option<Rgb> {
    ROOMS
        .iter()
        .find(|(left, right, top, bottom, _)| {
            (*left..=*right).contains(&column) && (*top..=*bottom).contains(&row)
        })
        .map(|room| room.4)
}

fn foreground((red, green, blue): Rgb) -> String {
    format!("\x1b[38;2;{red};{green};{blue}m")
}

fn background((red, green, blue): Rgb) -> String {
    format!("\x1b[48;2;{red};{green};{blue}m")
}

fn row(text_row: usize) -> String {
    let mut line = String::new();
    for column in 0..SIZE {
        let top = pixel(column, text_row * 2);
        let bottom = pixel(column, text_row * 2 + 1);
        match (top, bottom) {
            (None, None) => line.push_str(&format!("{RESET} ")),
            (Some(upper), None) => line.push_str(&format!("{RESET}{}▀", foreground(upper))),
            (None, Some(lower)) => line.push_str(&format!("{RESET}{}▄", foreground(lower))),
            (Some(upper), Some(lower)) => {
                line.push_str(&format!("{}{}▀", foreground(upper), background(lower)));
            }
        }
    }
    line.push_str(RESET);
    line
}
