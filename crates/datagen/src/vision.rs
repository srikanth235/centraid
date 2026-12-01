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

    let width = 320u32;
    let height = 180u32;
    let (bg, header, ink) = kind.palette();
    let mut img: RgbImage = ImageBuffer::from_pixel(width, height, bg);

    // Header band
    for y in 0..28 {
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

    // Draw deterministic glyph stripes for title in header and each OCR line in body.
    draw_text_stripes(&mut img, title, 12, 10, Rgb([250, 250, 250]));
    for (idx, line) in ocr_lines.iter().take(6).enumerate() {
        let y = 40 + (idx as u32) * 20;
        draw_text_stripes(&mut img, line, 14, y, ink);
    }

    img.save(path)
        .map_err(|e| format!("save PNG {}: {e}", path.display()))
}

fn draw_text_stripes(img: &mut RgbImage, text: &str, x0: u32, y0: u32, color: Rgb<u8>) {
    let mut x = x0;
    for b in text.bytes() {
        if x + 6 >= img.width() - 8 {
            break;
        }
        if b == b' ' {
            x += 5;
            continue;
        }
        // Deterministic 4x7 micro-glyph derived from byte value so identical text renders identically.
        let pattern = u32::from(b).wrapping_mul(2654435761);
        for dy in 0..7u32 {
            for dx in 0..4u32 {
                let bit = (pattern >> ((dy * 4 + dx) % 32)) & 1;
                if bit == 1 || dy == 6 {
                    let px = x + dx;
                    let py = y0 + dy;
                    if px < img.width() && py < img.height() {
                        img.put_pixel(px, py, color);
                    }
                }
            }
        }
        x += 6;
    }
}
