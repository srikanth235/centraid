use super::{Book, Error, MAX_FIELDS, Result, attr, deref, geometry::bounds, refs};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};
use std::fmt::Write;

const HIDDEN: i64 = 1 << 1;
const NO_VIEW: i64 = 1 << 5;

struct Drawn {
    form: ObjectId,
    place: String,
}

/// A copy with its marks and form values painted into the pages, for a renderer that draws only a
/// page's own content (Android's). `None` when there is nothing to paint or the file cannot be read.
#[must_use]
pub fn painted(data: &[u8]) -> Option<Vec<u8>> {
    let mut book = Book::load(data).ok()?;
    book.draw_values().ok()?;
    let mut any = false;
    for at in 0..book.pages.len() {
        any |= book.paint(book.pages[at]).ok()?;
    }
    if !any {
        return None;
    }
    let catalog = book.doc.trailer.get(b"Root").ok()?.as_reference().ok()?;
    book.doc
        .get_dictionary_mut(catalog)
        .ok()?
        .remove(b"AcroForm");
    book.write().ok()
}

fn appearance(doc: &Document, annot: &Dictionary) -> Result<Option<Drawn>> {
    let flags = attr(doc, annot, b"F")?.map_or(Ok(0), Object::as_i64)?;
    if flags & (HIDDEN | NO_VIEW) != 0 || annot.get(b"Subtype")?.as_name()? == b"Popup" {
        return Ok(None);
    }
    let Some(faces) = attr(doc, annot, b"AP")? else {
        return Ok(None);
    };
    let faces = faces.as_dict()?;
    let Ok(mut face) = faces.get(b"N") else {
        return Ok(None);
    };
    if let Object::Dictionary(states) = deref(doc, face)? {
        let state = annot.get(b"AS").and_then(Object::as_name).unwrap_or(b"Off");
        match states.get(state) {
            Ok(of) => face = of,
            Err(_) => return Ok(None),
        }
    }
    let form = face.as_reference()?;
    let dict = &doc.get_object(form)?.as_stream()?.dict;
    let [bl, bb, br, bt] = bounds(doc, dict.get(b"BBox")?)?;
    let [a, b, c, d, e, f] = match attr(doc, dict, b"Matrix")? {
        Some(matrix) => {
            let parts = matrix.as_array()?;
            let mut read = [0.0; 6];
            if parts.len() != read.len() {
                return Err(Error::Damaged);
            }
            for (into, part) in read.iter_mut().zip(parts) {
                *into = deref(doc, part)?.as_float_f64()?;
            }
            read
        }
        None => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
    };
    let corners = [[bl, bb], [br, bb], [bl, bt], [br, bt]]
        .map(|[x, y]| [a * x + c * y + e, b * x + d * y + f]);
    let least = |at: usize| corners.iter().map(|p| p[at]).fold(f64::INFINITY, f64::min);
    let most = |at: usize| {
        corners
            .iter()
            .map(|p| p[at])
            .fold(f64::NEG_INFINITY, f64::max)
    };
    let (w, h) = (most(0) - least(0), most(1) - least(1));
    let [l, bottom, r, t] = bounds(doc, annot.get(b"Rect")?)?;
    if w <= 0.0 || h <= 0.0 || r <= l || t <= bottom {
        return Ok(None);
    }
    let (sx, sy) = ((r - l) / w, (t - bottom) / h);
    Ok(Some(Drawn {
        form,
        place: format!(
            "{sx:.6} 0 0 {sy:.6} {:.4} {:.4} cm",
            l - least(0) * sx,
            bottom - least(1) * sy
        ),
    }))
}

impl Book {
    fn paint(&mut self, id: ObjectId) -> Result<bool> {
        let page = self.doc.get_dictionary(id)?;
        let annots = refs(&self.doc, page, b"Annots")?;
        if annots.len() > MAX_FIELDS * 4 {
            return Err(Error::Large);
        }
        let mut drawn = Vec::new();
        for annot in annots {
            drawn.extend(appearance(&self.doc, self.doc.get_dictionary(annot)?)?);
        }
        if drawn.is_empty() {
            return Ok(false);
        }
        let part = |key: &[u8], of: &Dictionary| -> Result<Dictionary> {
            Ok(match attr(&self.doc, of, key)? {
                Some(held) => held.as_dict()?.clone(),
                None => dictionary! {},
            })
        };
        let mut resources = part(b"Resources", page)?;
        let mut pictures = part(b"XObject", &resources)?;
        let contents = match page.get(b"Contents").ok() {
            Some(whole) => match (deref(&self.doc, whole)?, whole) {
                (Object::Array(parts), _) => parts.clone(),
                (Object::Stream(_), Object::Reference(one)) => vec![Object::Reference(*one)],
                _ => Vec::new(),
            },
            None => Vec::new(),
        };
        let mut commands = String::from("\nQ\n");
        for (n, mark) in drawn.iter().enumerate() {
            let name = format!("CentraidMark{n}");
            writeln!(commands, "q {} /{name} Do Q", mark.place).map_err(|_| Error::Damaged)?;
            pictures.set(name, mark.form);
        }
        resources.set("XObject", pictures);
        let mut around = |bytes: Vec<u8>| -> Result<Object> {
            Ok(Object::Reference(
                self.doc
                    .try_add_object(Stream::new(dictionary! {}, bytes))?,
            ))
        };
        let mut whole = vec![around(b"q\n".to_vec())?];
        whole.extend(contents);
        whole.push(around(commands.into_bytes())?);
        let page = self.doc.get_dictionary_mut(id)?;
        page.set("Contents", whole);
        page.set("Resources", resources);
        page.remove(b"Annots");
        Ok(true)
    }
}
