use std::fs::{self, File};
use std::io::BufWriter;
use std::path::Path;

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ColorType, ImageBuffer, ImageEncoder, Rgb, RgbImage};

use crate::rng::SeededRng;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardKind {
    Receipt,
    BusinessCard,
    AppointmentCard,
    Whiteboard,
    Ticket,
    NoteCard,
}

impl CardKind {
    const fn palette(self) -> (Rgb<u8>, Rgb<u8>, Rgb<u8>) {
        match self {
            Self::Receipt => (Rgb([250, 248, 240]), Rgb([45, 48, 55]), Rgb([28, 30, 34])),
            Self::BusinessCard => (Rgb([244, 247, 252]), Rgb([26, 72, 130]), Rgb([20, 28, 40])),
            Self::AppointmentCard => (Rgb([246, 252, 248]), Rgb([28, 110, 74]), Rgb([20, 34, 26])),
            Self::Whiteboard => (Rgb([252, 252, 252]), Rgb([72, 78, 92]), Rgb([30, 44, 88])),
            Self::Ticket => (Rgb([253, 246, 238]), Rgb([152, 64, 32]), Rgb([36, 24, 18])),
            Self::NoteCard => (Rgb([254, 252, 232]), Rgb([124, 96, 24]), Rgb([42, 36, 18])),
        }
    }
}

/// Injects realistic OCR noise while preserving dates, amounts, phone numbers, and emails.
#[must_use]
pub fn inject_ocr_noise(line: &str, rng: &mut SeededRng) -> String {
    let mode = rng.gen_range(5);
    match mode {
        0 => line.to_owned(),
        1 => format!("  {line}  "),
        2 => line.replace(": ", " : "),
        3 => line.replace(" - ", " -- "),
        _ => {
            if let Some((label, rest)) = line.split_once(':') {
                let noisy_label = label.replace('O', "0").replace("  ", " ");
                format!("{noisy_label}:{rest}")
            } else {
                format!("{line} .")
            }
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

    let width = 480u32;
    let height = 224u32;
    let (bg, header, ink) = kind.palette();
    let mut img: RgbImage = ImageBuffer::from_pixel(width, height, bg);

    for y in 0..34 {
        for x in 0..width {
            img.put_pixel(x, y, header);
        }
    }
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

    let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
    for b in title.bytes() {
        seed = seed.wrapping_mul(31).wrapping_add(u64::from(b));
    }
    for line in ocr_lines {
        for b in line.bytes() {
            seed = seed.wrapping_mul(31).wrapping_add(u64::from(b));
        }
    }
    let mut rng = SeededRng::new(seed);
    for _ in 0..90 {
        let nx = (rng.gen_range((width - 6) as usize) as u32) + 3;
        let ny = (rng.gen_range((height - 40) as usize) as u32) + 36;
        let p = img.get_pixel_mut(nx, ny);
        p[0] = p[0].saturating_sub(14);
        p[1] = p[1].saturating_sub(14);
        p[2] = p[2].saturating_sub(14);
    }

    draw_text(&mut img, title, 10, 9, Rgb([250, 250, 250]));
    for (idx, line) in ocr_lines.iter().take(6).enumerate() {
        let y = 44 + (idx as u32) * 28;
        draw_text(&mut img, line, 12, y, ink);
    }

    let file = File::create(path).map_err(|e| format!("create PNG {}: {e}", path.display()))?;
    let writer = BufWriter::new(file);
    let encoder = PngEncoder::new_with_quality(writer, CompressionType::Fast, FilterType::NoFilter);
    encoder
        .write_image(img.as_raw(), width, height, ColorType::Rgb8.into())
        .map_err(|e| format!("encode PNG {}: {e}", path.display()))
}

fn draw_text(img: &mut RgbImage, text: &str, x0: u32, y0: u32, color: Rgb<u8>) {
    for (column, ch) in text.chars().enumerate() {
        let x = x0 + column as u32 * 10;
        if x + 10 >= img.width() {
            break;
        }
        for (row, bits) in glyph(ch).iter().enumerate() {
            for bit in 0..5 {
                if bits & (16 >> bit) != 0 {
                    for dy in 0..2 {
                        for dx in 0..2 {
                            let px = x + bit * 2 + dx;
                            let py = y0 + row as u32 * 2 + dy;
                            if px < img.width() && py < img.height() {
                                img.put_pixel(px, py, color);
                            }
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
