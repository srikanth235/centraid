use super::{Error, MAX_BYTES, MAX_DEPTH, MAX_OBJECTS, Result, attr};
use flate2::{Decompress, FlushDecompress, Status};
use lopdf::xref::XrefEntry;
use lopdf::{Dictionary, Document, LoadOptions, Object, ObjectId, Stream, dictionary};
use std::collections::BTreeSet;
use std::io::{self, Write};

const STREAM: usize = 4 << 20;
const DECODED: usize = 32 << 20;
const OBJECT_STREAM: usize = 128 << 10;
const TOKENS: usize = 160_000;

fn delimiter(b: u8) -> bool {
    b.is_ascii_whitespace() || b"\0()<>[]{}/%".contains(&b)
}

fn preflight(bytes: &[u8]) -> Result<()> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::Large);
    }
    if !bytes.starts_with(b"%PDF-") || !bytes.trim_ascii_end().ends_with(b"%%EOF") {
        return Err(Error::Damaged);
    }
    scan(bytes, true)
}

fn scan(bytes: &[u8], file: bool) -> Result<()> {
    let (mut at, mut depth, mut objects, mut tokens) = (0, 0_usize, 0, 0);
    let mut structural_streams = 0;
    let mut stream_limit = STREAM;
    while at < bytes.len() {
        let byte = bytes[at];
        at += 1;
        match byte {
            b'%' => {
                while at < bytes.len() && !matches!(bytes[at], b'\r' | b'\n') {
                    at += 1;
                }
            }
            b'(' => {
                let mut level = 1;
                while level > 0 {
                    match bytes.get(at).ok_or(Error::Damaged)? {
                        b'\\' => at += 1,
                        b'(' => level += 1,
                        b')' => level -= 1,
                        _ => {}
                    }
                    if level > MAX_DEPTH {
                        return Err(Error::Large);
                    }
                    at += 1;
                }
                tokens += 1;
            }
            b'<' if bytes.get(at) != Some(&b'<') => {
                at += bytes[at..]
                    .iter()
                    .position(|b| *b == b'>')
                    .ok_or(Error::Damaged)?
                    + 1;
                tokens += 1;
            }
            b'<' | b'[' => {
                at += usize::from(byte == b'<');
                depth += 1;
                tokens += 1;
            }
            b'>' | b']' => {
                at += usize::from(byte == b'>');
                depth = depth.checked_sub(1).ok_or(Error::Damaged)?;
            }
            b'/' => {
                let start = at;
                while at < bytes.len() && !delimiter(bytes[at]) {
                    at += 1;
                }
                let name = &bytes[start..at];
                if name.len() > 512 {
                    return Err(Error::Large);
                }
                let decoded;
                let name = if name.contains(&b'#') {
                    decoded = decode_name(name)?;
                    decoded.as_slice()
                } else {
                    name
                };
                match name {
                    b"Encrypt" => return Err(Error::Locked),
                    b"ByteRange" | b"DocMDP" => return Err(Error::Signed),
                    b"ObjStm" | b"XRef" => {
                        stream_limit = OBJECT_STREAM;
                        structural_streams += 1;
                        if structural_streams > 16 {
                            return Err(Error::Large);
                        }
                    }
                    _ => {}
                }
                tokens += 1;
            }
            b if delimiter(b) => {}
            _ => {
                let start = at - 1;
                while at < bytes.len() && !delimiter(bytes[at]) {
                    at += 1;
                }
                match &bytes[start..at] {
                    b"obj" | b"stream" if !file => return Err(Error::Damaged),
                    b"obj" => objects += 1,
                    b"endobj" => stream_limit = STREAM,
                    b"stream" => {
                        let size = bytes[at..]
                            .windows(9)
                            .position(|s| s == b"endstream")
                            .ok_or(Error::Damaged)?;
                        if size > stream_limit + 4 {
                            return Err(Error::Large);
                        }
                        at += size + 9;
                    }
                    _ => {}
                }
                tokens += 1;
            }
        }
        if depth > MAX_DEPTH || objects > MAX_OBJECTS || tokens > TOKENS {
            return Err(Error::Large);
        }
    }
    if depth != 0 || (file && objects == 0) || tokens == 0 {
        return Err(Error::Damaged);
    }
    Ok(())
}

fn decode_name(mut name: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(name.len());
    while let Some((&first, rest)) = name.split_first() {
        if first == b'#' {
            let pair = rest.get(..2).ok_or(Error::Damaged)?;
            let mut byte = [0];
            hex::decode_to_slice(pair, &mut byte).map_err(|_| Error::Damaged)?;
            out.push(byte[0]);
            name = &rest[2..];
        } else {
            out.push(first);
            name = rest;
        }
    }
    Ok(out)
}

fn flate_size(bytes: &[u8]) -> Result<usize> {
    let mut decoder = Decompress::new(true);
    let mut block = [0_u8; 8192];
    loop {
        let used = decoder.total_in() as usize;
        let written = decoder.total_out() as usize;
        let state = decoder
            .decompress(&bytes[used..], &mut block, FlushDecompress::None)
            .map_err(|_| Error::Damaged)?;
        let size = decoder.total_out() as usize;
        if size > STREAM {
            return Err(Error::Large);
        }
        if state == Status::StreamEnd {
            if !bytes[decoder.total_in() as usize..].trim_ascii().is_empty() {
                return Err(Error::Damaged);
            }
            return Ok(size);
        }
        if used == decoder.total_in() as usize && written == size {
            return Err(Error::Damaged);
        }
    }
}

fn check_members(stream: &Stream) -> Result<()> {
    let members = usize::try_from(stream.dict.get(b"N")?.as_i64()?).map_err(|_| Error::Damaged)?;
    let first =
        usize::try_from(stream.dict.get(b"First")?.as_i64()?).map_err(|_| Error::Damaged)?;
    if members > MAX_OBJECTS / 16 || first > OBJECT_STREAM {
        return Err(Error::Large);
    }
    let bytes = stream.get_plain_content_with_limit(OBJECT_STREAM)?;
    let (header, body) = bytes.split_at_checked(first).ok_or(Error::Damaged)?;
    let mut offsets = Vec::with_capacity(members + 1);
    let mut parts = std::str::from_utf8(header)
        .map_err(|_| Error::Damaged)?
        .split_ascii_whitespace();
    let mut ids = BTreeSet::new();
    let mut take = || {
        parts
            .next()
            .and_then(|v| v.parse::<usize>().ok())
            .ok_or(Error::Damaged)
    };
    for _ in 0..members {
        let id = take()?;
        let offset = take()?;
        if id == 0 || id > MAX_OBJECTS * 4 || !ids.insert(id) || offset >= body.len() {
            return Err(Error::Damaged);
        }
        offsets.push(offset);
    }
    if parts.next().is_some() {
        return Err(Error::Damaged);
    }
    offsets.push(body.len());
    for pair in offsets.windows(2) {
        scan(body.get(pair[0]..pair[1]).ok_or(Error::Damaged)?, false)?;
    }
    Ok(())
}

fn checked_object(id: ObjectId, object: &mut Object) -> Option<(ObjectId, Object)> {
    if let Object::Stream(stream) = object {
        if stream.start_position.is_some()
            || stream.content.len() > STREAM
            || (stream.dict.has_type(b"ObjStm") && check_members(stream).is_err())
        {
            return None;
        }
        return Some((id, Object::Null));
    }
    Some((id, object.clone()))
}

fn stream_size(doc: &Document, stream: &Stream) -> Result<usize> {
    if stream.content.len() > STREAM {
        return Err(Error::Large);
    }
    if deref_length(doc, &stream.dict)? != stream.content.len() || stream.dict.has(b"F") {
        return Err(Error::Damaged);
    }
    if !stream.dict.has(b"Filter") {
        return Ok(stream.content.len());
    }
    let filters = stream.filters()?;
    if filters.len() > 3 {
        return Err(Error::Large);
    }
    if matches!(filters.as_slice(), [b"DCTDecode"] | [b"DCT"]) {
        if !stream.content.starts_with(&[0xff, 0xd8]) || !stream.content.ends_with(&[0xff, 0xd9]) {
            return Err(Error::Damaged);
        }
        let pixels = image::ImageReader::with_format(
            std::io::Cursor::new(&stream.content),
            image::ImageFormat::Jpeg,
        )
        .into_dimensions()
        .map_err(|_| Error::Damaged)?;
        if stream.dict.get_deref(b"Width", doc)?.as_i64()? != i64::from(pixels.0)
            || stream.dict.get_deref(b"Height", doc)?.as_i64()? != i64::from(pixels.1)
        {
            return Err(Error::Damaged);
        }
        let size = u64::from(pixels.0) * u64::from(pixels.1);
        if size > 8_000_000 {
            return Err(Error::Large);
        }
        return Ok(stream.content.len());
    }
    match filters.as_slice() {
        [b"FlateDecode" | b"Fl"] => {
            let size = flate_size(&stream.content)?;
            if !stream.dict.has(b"DecodeParms") {
                return Ok(size);
            }
        }
        [b"ASCII85Decode" | b"A85", b"FlateDecode" | b"Fl"] => {
            if !stream.content.trim_ascii_end().ends_with(b"~>") {
                return Err(Error::Damaged);
            }
            let wrapped = Stream::new(
                dictionary! {"Filter"=>"ASCII85Decode"},
                stream.content.clone(),
            );
            let size = flate_size(&wrapped.decompressed_content_with_limit(STREAM)?)?;
            if !stream.dict.has(b"DecodeParms") {
                return Ok(size);
            }
        }
        [b"ASCIIHexDecode" | b"AHx"] if stream.content.trim_ascii_end().ends_with(b">") => {}
        [b"ASCII85Decode" | b"A85"] if stream.content.trim_ascii_end().ends_with(b"~>") => {}
        _ => return Err(Error::Unsupported),
    }
    Ok(stream.decompress_to_writer(&mut io::sink(), STREAM)?)
}

fn deref_length(doc: &Document, dict: &Dictionary) -> Result<usize> {
    let value = dict.get_deref(b"Length", doc)?.as_i64()?;
    usize::try_from(value).map_err(|_| Error::Damaged)
}

#[derive(Default)]
struct Check {
    seen: BTreeSet<ObjectId>,
    path: Vec<ObjectId>,
    tokens: usize,
    decoded: usize,
}

impl Check {
    fn dictionary(&mut self, doc: &Document, dict: &Dictionary, depth: usize) -> Result<()> {
        if dict.has(b"ByteRange")
            || dict.has(b"DocMDP")
            || matches!(attr(doc,dict,b"Type")?, Some(Object::Name(n)) if n == b"Sig" || n == b"DocTimeStamp")
            || matches!(attr(doc,dict,b"FT")?, Some(Object::Name(n)) if n == b"Sig")
            || attr(doc, dict, b"SigFlags")?.is_some_and(|v| v.as_i64().unwrap_or(1) != 0)
        {
            return Err(Error::Signed);
        }
        if dict.has(b"Encrypt") {
            return Err(Error::Locked);
        }
        if dict.has(b"XFA")
            || dict.has(b"JS")
            || dict.has(b"JavaScript")
            || dict.has(b"AA")
            || dict.has(b"EmbeddedFiles")
            || matches!(attr(doc,dict,b"S")?, Some(Object::Name(n)) if matches!(n.as_slice(), b"Launch"|b"ImportData"|b"SubmitForm"|b"JavaScript"))
        {
            return Err(Error::Unsupported);
        }
        for (key, val) in dict.iter() {
            if matches!(key.as_slice(), b"Parent" | b"P" | b"Prev")
                && let Object::Reference(id) = val
            {
                if !doc.has_object(*id) || self.path.last() == Some(id) {
                    return Err(Error::Damaged);
                }
                continue;
            }
            self.object(doc, val, depth + 1)?;
        }
        Ok(())
    }

    fn indirect(&mut self, doc: &Document, id: ObjectId, depth: usize) -> Result<()> {
        if self.path.contains(&id) {
            return Err(Error::Damaged);
        }
        if self.seen.insert(id) {
            self.path.push(id);
            self.object(doc, doc.objects.get(&id).ok_or(Error::Damaged)?, depth + 1)?;
            self.path.pop();
        }
        Ok(())
    }

    fn object(&mut self, doc: &Document, obj: &Object, depth: usize) -> Result<()> {
        self.tokens += 1;
        if depth > MAX_DEPTH || self.tokens > TOKENS {
            return Err(Error::Large);
        }
        match obj {
            Object::Reference(id) => self.indirect(doc, *id, depth)?,
            Object::Array(items) => {
                for v in items {
                    self.object(doc, v, depth + 1)?;
                }
            }
            Object::Dictionary(d) => self.dictionary(doc, d, depth)?,
            Object::Stream(s) => {
                self.decoded += stream_size(doc, s)?;
                if self.decoded > DECODED {
                    return Err(Error::Large);
                }
                self.dictionary(doc, &s.dict, depth)?;
            }
            Object::Real(r) if !r.is_finite() => return Err(Error::Damaged),
            _ => {}
        }
        Ok(())
    }
}

pub(super) fn load(data: &[u8]) -> Result<Document> {
    preflight(data)?;
    let doc = Document::load_mem_with_options(
        data,
        LoadOptions {
            strict: true,
            max_decompressed_size: Some(OBJECT_STREAM),
            filter: Some(checked_object),
            ..Default::default()
        },
    )?;
    if doc.was_encrypted() || doc.is_encrypted() || doc.trailer.has(b"Encrypt") {
        return Err(Error::Locked);
    }
    for (&number, entry) in &doc.reference_table.entries {
        let generation = match entry {
            XrefEntry::Normal { generation, .. } => *generation,
            XrefEntry::Compressed { .. } => 0,
            _ => continue,
        };
        if !doc.has_object((number, generation)) {
            return Err(Error::Damaged);
        }
    }
    validate(&doc)?;
    Ok(doc)
}

fn validate(doc: &Document) -> Result<()> {
    if doc.objects.len() > MAX_OBJECTS
        || doc.max_id as usize > MAX_OBJECTS * 4
        || doc.reference_table.entries.len() > MAX_OBJECTS + 1
    {
        return Err(Error::Large);
    }
    let mut check = Check::default();
    check.dictionary(doc, &doc.trailer, 0)?;
    for id in doc.objects.keys() {
        check.indirect(doc, *id, 0)?;
    }
    if !doc.catalog()?.has_type(b"Catalog") {
        return Err(Error::Damaged);
    }
    Ok(())
}

struct Output(Vec<u8>);

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_BYTES - self.0.len() {
            return Err(io::Error::other("PDF output limit"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(super) fn save(doc: &mut Document) -> Result<Vec<u8>> {
    validate(doc)?;
    doc.trailer.remove(b"Prev");
    doc.trailer.remove(b"XRefStm");
    if doc.version.as_str() < "1.7" {
        doc.version = "1.7".to_owned();
    }
    let mut out = Output(Vec::new());
    doc.reference_table.cross_reference_type = lopdf::xref::XrefType::CrossReferenceTable;
    doc.save_to(&mut out).map_err(|_| Error::Large)?;
    preflight(&out.0)?;
    Ok(out.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structural_streams_are_bounded_before_loading_their_object_tables() {
        for kind in ["ObjStm", "XRef", "X#52ef"] {
            let mut data = format!("%PDF-1.7\n1 0 obj\n<</Type/{kind}>>stream\n").into_bytes();
            data.resize(data.len() + OBJECT_STREAM + 8, b'0');
            data.extend_from_slice(b"\nendstream\nendobj\n%%EOF");
            assert_eq!(preflight(&data), Err(Error::Large));
        }
        let mut deferred = Object::Stream(Stream::with_position(dictionary! {"Length"=>(2,0)}, 99));
        assert!(checked_object((1, 0), &mut deferred).is_none());
    }

    #[test]
    fn output_stops_at_the_limit_and_an_object_stream_cannot_reuse_the_same_payload() {
        let mut out = Output(Vec::new());
        for _ in 0..MAX_BYTES / 4096 {
            out.write_all(&[0; 4096]).unwrap();
        }
        assert!(out.write_all(&[0]).is_err());
        assert_eq!(out.0.len(), MAX_BYTES);
        let stream = Stream::new(
            dictionary! {"Type"=>"ObjStm","First"=>8,"N"=>2},
            b"1 0 2 0 (payload)".to_vec(),
        );
        assert_eq!(check_members(&stream), Err(Error::Damaged));
    }
}
