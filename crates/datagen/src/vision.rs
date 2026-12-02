use std::fs;
use std::path::Path;

use image::{ImageBuffer, Rgb, RgbImage};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardKind {
    Receipt,
    BusinessCard,
    AppointmentCard,
    Whiteboard,
}

impl CardKind {
    const fn palette(self) -> (Rgb<u8>, Rgb<u8>, Rgb<u8>) {
        match self {
            // (background, header, ink)
            Self::Receipt => (Rgb([250, 248, 240]), Rgb([45, 48, 55]), Rgb([28, 30, 34])),
            Self::BusinessCard => (Rgb([244, 247, 252]), Rgb([26, 72, 130]), Rgb([20, 28, 40])),
            Self::AppointmentCard => (Rgb([246, 252, 248]), Rgb([28, 110, 74]), Rgb([20, 34, 26])),
            Self::Whiteboard => (Rgb([252, 252, 252]), Rgb([72, 78, 92]), Rgb([30, 44, 88])),
        }
    }
}

/// Deterministically renders a compact synthetic PNG image for S10 vision/OCR training examples.
///
/// # Errors
/// Returns an error if parent directories cannot be created or PNG encoding fails.
pub fn render_synthetic_card_png(
    path: &Path,
    kind: CardKind,
    title: &str,
    ocr_lines: &[String],
) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create dir {}: {e}", parent.display()))?;
    }

    let width = 640u32;
    let height = 264u32;
    let (bg, header, ink) = kind.palette();
    let mut img: RgbImage = ImageBuffer::from_pixel(width, height, bg);

    // Header band
    for y in 0..40 {
        for x in 0..width {
            img.put_pixel(x, y, header);
        }
    }
    // Outer 2px border
    for x in 0..width {
        for y in [0, 1, height - 2, height - 1] {
            img.put_pixel(x, y, header);
        }
    }
    for y in 0..height {
        for x in [0, 1, width - 2, width - 1] {
            img.put_pixel(x, y, header);
        }
    }

    draw_text(&mut img, title, 12, 10, Rgb([250, 250, 250]));
    for (idx, line) in ocr_lines.iter().take(6).enumerate() {
        let y = 52 + (idx as u32) * 32;
        draw_text(&mut img, line, 14, y, ink);
    }

    img.save(path)
        .map_err(|e| format!("save PNG {}: {e}", path.display()))
}

fn draw_text(img: &mut RgbImage, text: &str, x0: u32, y0: u32, color: Rgb<u8>) {
    for (column, ch) in text.chars().enumerate() {
        let x = x0 + column as u32 * 12;
        if x + 10 >= img.width() {
            break;
        }
        for (row, bits) in glyph(ch).iter().enumerate() {
            for bit in 0..5 {
                if bits & (16 >> bit) != 0 {
                    for dy in 0..2 {
                        for dx in 0..2 {
                            img.put_pixel(x + bit * 2 + dx, y0 + row as u32 * 2 + dy, color);
                        }
                    }
                }
            }
        }
    }
}

fn glyph(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [14, 17, 17, 31, 17, 17, 17],
        'B' => [30, 17, 17, 30, 17, 17, 30],
        'C' => [14, 17, 16, 16, 16, 17, 14],
        'D' => [30, 17, 17, 17, 17, 17, 30],
        'E' => [31, 16, 16, 30, 16, 16, 31],
        'F' => [31, 16, 16, 30, 16, 16, 16],
        'G' => [14, 17, 16, 23, 17, 17, 14],
        'H' => [17, 17, 17, 31, 17, 17, 17],
        'I' => [14, 4, 4, 4, 4, 4, 14],
        'J' => [7, 2, 2, 2, 2, 18, 12],
        'K' => [17, 18, 20, 24, 20, 18, 17],
        'L' => [16, 16, 16, 16, 16, 16, 31],
        'M' => [17, 27, 21, 21, 17, 17, 17],
        'N' => [17, 25, 25, 21, 19, 19, 17],
        'O' => [14, 17, 17, 17, 17, 17, 14],
        'P' => [30, 17, 17, 30, 16, 16, 16],
        'Q' => [14, 17, 17, 17, 21, 18, 13],
        'R' => [30, 17, 17, 30, 20, 18, 17],
        'S' => [15, 16, 16, 14, 1, 1, 30],
        'T' => [31, 4, 4, 4, 4, 4, 4],
        'U' => [17, 17, 17, 17, 17, 17, 14],
        'V' => [17, 17, 17, 17, 17, 10, 4],
        'W' => [17, 17, 17, 21, 21, 21, 10],
        'X' => [17, 17, 10, 4, 10, 17, 17],
        'Y' => [17, 17, 10, 4, 4, 4, 4],
        'Z' => [31, 1, 2, 4, 8, 16, 31],
        '0' => [14, 17, 19, 21, 25, 17, 14],
        '1' => [4, 12, 4, 4, 4, 4, 14],
        '2' => [14, 17, 1, 2, 4, 8, 31],
        '3' => [30, 1, 1, 14, 1, 1, 30],
        '4' => [2, 6, 10, 18, 31, 2, 2],
        '5' => [31, 16, 16, 30, 1, 1, 30],
        '6' => [14, 16, 16, 30, 17, 17, 14],
        '7' => [31, 1, 2, 4, 8, 8, 8],
        '8' => [14, 17, 17, 14, 17, 17, 14],
        '9' => [14, 17, 17, 15, 1, 1, 14],
        '$' => [4, 15, 20, 14, 5, 30, 4],
        '@' => [14, 17, 23, 21, 23, 16, 14],
        '.' => [0, 0, 0, 0, 0, 0, 4],
        ',' => [0, 0, 0, 0, 0, 4, 8],
        ':' => [0, 4, 4, 0, 4, 4, 0],
        '-' => [0, 0, 0, 31, 0, 0, 0],
        '/' => [1, 2, 2, 4, 8, 8, 16],
        '+' => [0, 4, 4, 31, 4, 4, 0],
        ' ' => [0; 7],
        _ => [14, 17, 1, 2, 4, 0, 4],
    }
}
