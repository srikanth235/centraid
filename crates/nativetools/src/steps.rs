use jiff::ToSpan;
use jiff::civil::Date;
use serde_json::{Value, json};

use crate::seed::Seeder;
use crate::vaultio::millis_of;

pub fn relative(value: &mut Value, today: Date) {
    match value {
        Value::String(text) => {
            if text.starts_with("today")
                && let Some(date) = token(text, today)
            {
                *text = date;
            } else if text.contains("{today") || text.contains("{month") {
                *text = embedded(text, today);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| relative(item, today)),
        Value::Object(fields) => fields.values_mut().for_each(|item| relative(item, today)),
        _ => {}
    }
}

fn embedded(text: &str, today: Date) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(open) = ["{today", "{month"]
        .iter()
        .filter_map(|opener| rest.find(opener))
        .min()
    {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after
            .find('}')
            .and_then(|close| token(&after[..close], today).map(|date| (close, date)))
        {
            Some((close, date)) => {
                out.push_str(&date);
                rest = &after[close + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

fn token(text: &str, today: Date) -> Option<String> {
    if let Some(rest) = text.strip_prefix("month") {
        let months: i64 = if rest.is_empty() {
            0
        } else {
            rest.parse().ok()?
        };
        let first = today.first_of_month().checked_add(months.months()).ok()?;
        return Some(format!("{:04}-{:02}", first.year(), first.month()));
    }
    let rest = text.strip_prefix("today")?;
    let (rest, time) = match rest.split_once('T') {
        Some((head, time)) => (head, Some(time)),
        None => (rest, None),
    };
    let (rest, year) = match rest.split_once('~') {
        Some((head, year)) => (head, Some(year.parse::<i16>().ok()?)),
        None => (rest, None),
    };
    let days: i64 = if rest.is_empty() {
        0
    } else {
        rest.parse().ok()?
    };
    let mut date = today.checked_add(days.days()).ok()?;
    if let Some(year) = year {
        date = date
            .with()
            .year(year)
            .build()
            .or_else(|_| date.with().year(year).day(28).build())
            .ok()?;
    }
    match time {
        Some(time) if time.len() == 5 && time.as_bytes()[2] == b':' => {
            Some(format!("{date}T{time}"))
        }
        Some(_) => None,
        None => Some(date.to_string()),
    }
}

fn is_key(text: &str) -> Option<&str> {
    let name = text.strip_prefix('@')?;
    (!name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'))
    .then_some(name)
}

fn refs(seeder: &Seeder, value: &mut Value) -> Result<(), String> {
    match value {
        Value::String(text) => {
            if let Some(name) = is_key(text) {
                *text = seeder.reference(name)?;
            }
        }
        Value::Array(items) => {
            for item in items {
                refs(seeder, item)?;
            }
        }
        Value::Object(fields) => {
            for item in fields.values_mut() {
                refs(seeder, item)?;
            }
        }
        _ => {}
    }
    Ok(())
}

struct Made {
    hash: String,
    size: i64,
    media_type: &'static str,
    dims: Option<(u32, u32)>,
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
    let mut pixels = image::RgbImage::new(width, height);
    for (x, y, pixel) in pixels.enumerate_pixels_mut() {
        let across = f64::from(x) / f64::from(width);
        let down = f64::from(y) / f64::from(height);
        let mix = (across * 0.4 + down * 0.6).clamp(0.0, 1.0);
        let near = ((across - glow).powi(2) + (down - 0.35).powi(2)).sqrt();
        let light = (0.55 + 0.4 * (1.0 - near * 1.6).max(0.0)).min(1.0);
        *pixel = image::Rgb(hsv(from + (to - from) * mix, 0.55, light));
    }
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 82)
        .encode_image(&pixels)
        .map_err(|error| error.to_string())?;
    Ok((bytes, (width, height)))
}

fn padded(head: &str, tail: &str, size: usize, filler: u8) -> Vec<u8> {
    let mut bytes = head.as_bytes().to_vec();
    let room = size.saturating_sub(bytes.len() + tail.len());
    for index in 0..room {
        bytes.push(if (index + 1) % 80 == 0 { b'\n' } else { filler });
    }
    bytes.extend_from_slice(tail.as_bytes());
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

fn make(seeder: &Seeder, spec: &Value) -> Result<Made, String> {
    let (bytes, media_type, dims) = if let Some(image) = spec.get("image") {
        let (bytes, dims) = gradient(image)?;
        (bytes, "image/jpeg", Some(dims))
    } else if let Some(pdf_spec) = spec.get("pdf") {
        (pdf(pdf_spec), "application/pdf", None)
    } else if let Some(text) = spec.get("text").and_then(Value::as_str) {
        let size = unit(spec, "size", 0.0) as usize;
        (
            padded(text, "", size.max(text.len()), b' '),
            "text/plain",
            None,
        )
    } else if let Some(fill) = spec.get("fill") {
        let size = unit(fill, "size", 1024.0) as usize;
        let kind = fill.get("media_type").and_then(Value::as_str);
        let label = fill.get("label").and_then(Value::as_str).unwrap_or("demo");
        let media_type = match kind {
            Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
            Some("m4a") => "audio/mp4",
            _ => "application/octet-stream",
        };
        (
            padded(&format!("centraid demo {label}\n"), "", size, b'.'),
            media_type,
            None,
        )
    } else {
        return Err(format!("a $blob is image, pdf, text or fill: {spec}"));
    };
    let (hash, size) = seeder.handle.keep(&bytes)?;
    Ok(Made {
        hash,
        size,
        media_type,
        dims,
    })
}

/// A followed file's bytes: `records[].fields.blob` may be a `$blob`, and the record's size, media
/// type and stat follow from the bytes made.
fn record_blobs(seeder: &Seeder, input: &mut Value) -> Result<(), String> {
    let Some(records) = input.get_mut("records").and_then(Value::as_array_mut) else {
        return Ok(());
    };
    for record in records {
        let Some(spec) = record.pointer("/fields/blob/$blob").cloned() else {
            continue;
        };
        let made = make(seeder, &spec)?;
        record["size"] = json!(made.size);
        let fields = &mut record["fields"];
        fields["blob"] = json!(made.hash);
        if fields.get("media_type").is_none() {
            fields["media_type"] = json!(made.media_type);
        }
        if fields.get("stat").is_none() {
            fields["stat"] = json!(format!("{}:1", made.size));
        }
    }
    Ok(())
}

/// A statement line's category is the member's, never stated: `records[].category_id` is taken
/// out before the pass and filed after it with `txn.categorize`.
fn take_categories(input: &mut Value) -> Vec<(String, String)> {
    let Some(records) = input.get_mut("records").and_then(Value::as_array_mut) else {
        return Vec::new();
    };
    records
        .iter_mut()
        .filter_map(|record| {
            let category = record.as_object_mut()?.remove("category_id")?;
            let external = record.get("external_id")?.as_str()?.to_owned();
            Some((external, category.as_str()?.to_owned()))
        })
        .collect()
}

fn blobs(seeder: &Seeder, command: &str, input: &mut Value) -> Result<(), String> {
    if command == "follow.files" {
        return record_blobs(seeder, input);
    }
    let Some(object) = input.as_object_mut() else {
        return Ok(());
    };
    let spec = object
        .get("blob")
        .and_then(|blob| blob.get("$blob"))
        .cloned();
    let Some(spec) = spec else {
        return Ok(());
    };
    let made = make(seeder, &spec)?;
    object.insert("blob".to_owned(), json!(made.hash));
    object
        .entry("media_type")
        .or_insert_with(|| json!(made.media_type));
    if matches!(command, "photo.add" | "document.add" | "document.replace") {
        object.entry("size").or_insert_with(|| json!(made.size));
    }
    if command == "photo.add"
        && let Some((width, height)) = made.dims
    {
        object.entry("width").or_insert_with(|| json!(width));
        object.entry("height").or_insert_with(|| json!(height));
    }
    Ok(())
}

fn order_pair(input: &mut Value) {
    let (Some(a), Some(b)) = (
        input.get("a").and_then(Value::as_str).map(str::to_owned),
        input.get("b").and_then(Value::as_str).map(str::to_owned),
    ) else {
        return;
    };
    if a > b {
        input["a"] = json!(b);
        input["b"] = json!(a);
    }
}

pub fn run(seeder: &mut Seeder, step: &Value) -> Result<(), String> {
    let command = step
        .get("run")
        .and_then(Value::as_str)
        .ok_or_else(|| format!("a step needs run: {step}"))?;
    match step.get("at").and_then(Value::as_str) {
        Some(text) => {
            let stamp = crate::dates::Stamp::parse(text)
                .ok_or_else(|| format!("\"{text}\" is not YYYY-MM-DD[THH:MM]"))?;
            seeder.cursor = millis_of(stamp.at());
        }
        None => seeder.cursor += 60_000,
    }
    seeder.handle.clock.set(seeder.cursor);
    let mut input = step.get("input").cloned().unwrap_or_else(|| json!({}));
    refs(seeder, &mut input)?;
    blobs(seeder, command, &mut input)?;
    let categories = if command == "follow.statement" {
        take_categories(&mut input)
    } else {
        Vec::new()
    };
    if command == "link.add" {
        order_pair(&mut input);
    }
    let key = step.get("key").and_then(Value::as_str);
    let id_field = step.get("id_field").and_then(Value::as_str).unwrap_or("id");
    let bound = step.get("bind").and_then(Value::as_str);
    let minted = (key.is_some() && bound.is_none()).then(|| seeder.mint());
    if let Some(id) = &minted {
        input[id_field] = json!(id);
    }
    let output = seeder.run(command, input)?;
    for (external, category) in categories {
        let id = seeder.handle.followed(&external)?;
        seeder.run(
            "txn.categorize",
            json!({"ids": [id], "category_id": category}),
        )?;
    }
    if let Some(key) = key {
        let id = match (&minted, bound) {
            (Some(id), _) => id.clone(),
            (None, Some(pointer)) => output
                .pointer(pointer)
                .and_then(Value::as_str)
                .ok_or_else(|| format!("{command} answered nothing at {pointer}: {output}"))?
                .to_owned(),
            (None, None) => unreachable!("a key binds from a minted id or a pointer"),
        };
        seeder.bind(key, step.get("as").and_then(Value::as_str), id)?;
    }
    Ok(())
}
