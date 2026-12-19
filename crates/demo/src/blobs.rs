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

fn pdf(spec: &Value) -> Vec<u8> {
    let title = spec
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("Document");
    let size = unit(spec, "size", 4096.0) as usize;
    let text = title.replace(['(', ')', '\\'], " ");
    let content = format!("BT /F1 28 Tf 72 700 Td ({text}) Tj ET\n");
    let first = "%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>\nendobj\n";
    let tail_objects = "endstream\nendobj\n5 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n";
    let fixed = first.len() + tail_objects.len() + 200;
    let pad = size.saturating_sub(fixed + content.len());
    let stream = format!("{content}{}", " ".repeat(pad));
    let head = format!(
        "{first}4 0 obj\n<< /Length {} >>\nstream\n{stream}",
        stream.len()
    );
    let mut body = format!("{head}{tail_objects}").into_bytes();
    let xref = body.len();
    body.extend_from_slice(
        format!("xref\n0 6\n0000000000 65535 f \ntrailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n")
            .as_bytes(),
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
