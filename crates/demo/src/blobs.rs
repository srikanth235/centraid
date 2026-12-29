use serde_json::{Value, json};

pub struct Made {
    pub bytes: Vec<u8>,
    pub media_type: &'static str,
    pub dims: Option<(u32, u32)>,
}

fn unit(value: &Value, name: &str, default: f64) -> f64 {
    value.get(name).and_then(Value::as_f64).unwrap_or(default)
}

fn hsv(hue: f64, saturation: f64, value: f64) -> [u8; 3] {
    let hue = hue.rem_euclid(360.0) / 60.0;
    let chroma = value * saturation;
    let x = chroma * (1.0 - (hue % 2.0 - 1.0).abs());
    let (r, g, b) = match hue as u8 {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        2 => (0.0, chroma, x),
        3 => (0.0, x, chroma),
        4 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    let lift = value - chroma;
    [r, g, b].map(|channel| ((channel + lift) * 255.0).round().clamp(0.0, 255.0) as u8)
}

fn gradient(spec: &Value) -> Result<(Vec<u8>, (u32, u32)), String> {
    let width = unit(spec, "w", 1200.0) as u32;
    let height = unit(spec, "h", 900.0) as u32;
    let (from, to) = (unit(spec, "hue", 210.0), unit(spec, "hue2", 260.0));
    let glow = unit(spec, "glow", 0.5);
    let saturation = unit(spec, "sat", 0.55);
    let mut pixels = image::RgbImage::new(width, height);
    for (x, y, pixel) in pixels.enumerate_pixels_mut() {
        let across = f64::from(x) / f64::from(width);
        let down = f64::from(y) / f64::from(height);
        let mix = (across * 0.4 + down * 0.6).clamp(0.0, 1.0);
        let near = ((across - glow).powi(2) + (down - 0.35).powi(2)).sqrt();
        let light = (0.55 + 0.4 * (1.0 - near * 1.6).max(0.0)).min(1.0);
        *pixel = image::Rgb(hsv(from + (to - from) * mix, saturation, light));
    }
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 82)
        .encode_image(&pixels)
        .map_err(|error| error.to_string())?;
    Ok((bytes, (width, height)))
}

fn padded(head: &str, size: usize, filler: u8) -> Vec<u8> {
    let mut bytes = head.as_bytes().to_vec();
    for index in 0..size.saturating_sub(bytes.len()) {
        bytes.push(if (index + 1) % 80 == 0 { b'\n' } else { filler });
    }
    bytes
}

fn pdf_text(text: &str) -> String {
    text.replace(['(', ')', '\\'], " ")
}

fn pdf_lines(lines: &[&str]) -> String {
    let mut y = 720.0;
    let mut content = String::new();
    for (at, line) in lines.iter().enumerate() {
        let (size, step) = if at == 0 { (28, 44.0) } else { (14, 24.0) };
        content.push_str(&format!(
            "BT /F1 {size} Tf 64 {y} Td ({}) Tj ET\n",
            pdf_text(line)
        ));
        y -= step;
    }
    content
}

/// One form field as its widget: a line of text, a tick or a list. `at` is its box on the page.
fn pdf_field(field: &Value, page: usize) -> String {
    let said = |name: &str| pdf_text(field.get(name).and_then(Value::as_str).unwrap_or_default());
    let at: Vec<String> = field["at"]
        .as_array()
        .into_iter()
        .flatten()
        .map(Value::to_string)
        .collect();
    let kind = match field.get("kind").and_then(Value::as_str) {
        Some("tick") => {
            "/FT /Btn /V /Off /AS /Off /AP << /N << /Yes 4 0 R /Off 5 0 R >> >>".to_owned()
        }
        Some("choice") => {
            let options: String = field["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|option| format!("({})", pdf_text(option)))
                .collect();
            format!(
                "/FT /Ch /Ff 131072 /Opt [{options}] /V ({}) /DA (/F1 13 Tf 0 g)",
                said("value")
            )
        }
        _ => format!("/FT /Tx /V ({}) /DA (/F1 13 Tf 0 g)", said("value")),
    };
    let name = said("name");
    format!(
        "<< /Type /Annot /Subtype /Widget /F 4 /P {page} 0 R /T ({name}) /TU ({name}) /Rect [{}] {kind} >>",
        at.join(" ")
    )
}

/// A PDF of one page that says its title, or of `pages`, each a list of lines, with `fields` on the first.
fn pdf(spec: &Value) -> Vec<u8> {
    let title = spec
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("Document");
    let size = unit(spec, "size", 4096.0) as usize;
    let pages: Vec<Vec<&str>> = spec.get("pages").and_then(Value::as_array).map_or_else(
        || vec![vec![title]],
        |pages| {
            pages
                .iter()
                .map(|lines| {
                    lines
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .collect()
                })
                .collect()
        },
    );
    let fields = spec
        .get("fields")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let stream = |head: &str, content: String| {
        format!(
            "<< {head}/Length {} >>\nstream\n{content}\nendstream",
            content.len() + 1
        )
    };
    let first_page = 6;
    let first_field = first_page + pages.len() * 2;
    let refs = |ids: &mut dyn Iterator<Item = usize>| {
        ids.map(|id| format!("{id} 0 R"))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let widgets = refs(&mut (first_field..first_field + fields.len()));
    let form = if fields.is_empty() {
        String::new()
    } else {
        format!(" /AcroForm << /Fields [{widgets}] /DR << /Font << /F1 3 0 R >> >> >>")
    };
    let mark = "/Type /XObject /Subtype /Form /BBox [0 0 16 16] ";
    let mut objects = vec![
        format!("<< /Type /Catalog /Pages 2 0 R{form} >>"),
        format!(
            "<< /Type /Pages /Kids [{}] /Count {} >>",
            refs(&mut (0..pages.len()).map(|at| first_page + at * 2)),
            pages.len()
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
        stream(mark, "2 w 3 8 m 7 4 l 13 12 l S".to_owned()),
        stream(mark, String::new()),
    ];
    for (at, lines) in pages.iter().enumerate() {
        let id = first_page + at * 2;
        let annots = if at == 0 && !fields.is_empty() {
            format!(" /Annots [{widgets}]")
        } else {
            String::new()
        };
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents {} 0 R /Resources << /Font << /F1 3 0 R >> >>{annots} >>",
            id + 1
        ));
        objects.push(stream("", pdf_lines(lines)));
    }
    objects.extend(fields.iter().map(|field| pdf_field(field, first_page)));

    let mut body = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    let held: usize = objects.iter().map(|object| object.len() + 24).sum();
    let filler = size.saturating_sub(held + 300);
    objects.push(stream("", " ".repeat(filler)));
    for (at, object) in objects.iter().enumerate() {
        offsets.push(body.len());
        body.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", at + 1).as_bytes());
    }
    let xref = body.len();
    let count = objects.len() + 1;
    body.extend_from_slice(format!("xref\n0 {count}\n0000000000 65535 f \n").as_bytes());
    for offset in offsets {
        body.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    body.extend_from_slice(
        format!("trailer\n<< /Size {count} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
    );
    body
}

const CLIP: &[u8] = include_bytes!("../assets/clip.mp4");

pub fn make(spec: &Value) -> Result<Made, String> {
    if spec.get("video").is_some() {
        return Ok(Made {
            bytes: CLIP.to_vec(),
            media_type: "video/mp4",
            dims: Some((160, 120)),
        });
    }
    if let Some(image) = spec.get("image") {
        let (bytes, dims) = gradient(image)?;
        return Ok(Made {
            bytes,
            media_type: "image/jpeg",
            dims: Some(dims),
        });
    }
    if let Some(pdf_spec) = spec.get("pdf") {
        return Ok(Made {
            bytes: pdf(pdf_spec),
            media_type: "application/pdf",
            dims: None,
        });
    }
    if let Some(text) = spec.get("text").and_then(Value::as_str) {
        let size = unit(spec, "size", 0.0) as usize;
        return Ok(Made {
            bytes: padded(text, size.max(text.len()), b' '),
            media_type: "text/plain",
            dims: None,
        });
    }
    if let Some(fill) = spec.get("fill") {
        let size = unit(fill, "size", 1024.0) as usize;
        let label = fill.get("label").and_then(Value::as_str).unwrap_or("demo");
        let media_type = match fill.get("media_type").and_then(Value::as_str) {
            Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            Some("m4a") => "audio/mp4",
            Some("mp4") => "video/mp4",
            _ => "application/octet-stream",
        };
        return Ok(Made {
            bytes: padded(&format!("centraid demo {label}\n"), size, b'.'),
            media_type,
            dims: None,
        });
    }
    Err(format!(
        "a $blob is image, video, pdf, text or fill: {spec}"
    ))
}

pub fn dims_json(dims: (u32, u32)) -> (Value, Value) {
    (json!(dims.0), json!(dims.1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_video_blob_is_a_real_mp4_the_phone_can_decode() {
        let made = make(&json!({ "video": {} })).expect("a video");
        assert_eq!(made.media_type, "video/mp4");
        assert_eq!(&made.bytes[4..8], b"ftyp");
        assert!(made.bytes.windows(4).any(|box_type| box_type == b"moov"));
    }
}
