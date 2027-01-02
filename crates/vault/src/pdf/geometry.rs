use super::{Book, Error, Result, attr, deref};
use lopdf::{Document, Object, ObjectId};

pub type Rect = [f64; 4];
pub type Point = [f64; 2];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PageSize {
    pub width: f64,
    pub height: f64,
    pub rotation: i32,
}

#[derive(Clone, Copy)]
pub(super) struct Geometry {
    pub rotation: i32,
    crop: Rect,
}

pub(super) fn bounds(doc: &Document, obj: &Object) -> Result<Rect> {
    let array = deref(doc, obj)?.as_array()?;
    if array.len() != 4 {
        return Err(Error::Damaged);
    }
    let mut rect = [0.0; 4];
    for (v, value) in rect.iter_mut().zip(array) {
        *v = deref(doc, value)?.as_float_f64()?;
        if !v.is_finite() || v.abs() > 1_000_000.0 {
            return Err(Error::Damaged);
        }
    }
    let [a, b, c, d] = rect;
    Ok([a.min(c), b.min(d), a.max(c), b.max(d)])
}

impl Book {
    pub(super) fn geometry(&self, id: ObjectId) -> Result<Geometry> {
        let dict = self.doc.get_dictionary(id)?;
        let media = bounds(&self.doc, dict.get(b"MediaBox")?)?;
        let mut crop = media;
        if let Some(obj) = attr(&self.doc, dict, b"CropBox")? {
            let [a, b, c, d] = bounds(&self.doc, obj)?;
            crop = [
                media[0].max(a),
                media[1].max(b),
                media[2].min(c),
                media[3].min(d),
            ];
        }
        let rotation = attr(&self.doc, dict, b"Rotate")?
            .map(Object::as_i64)
            .transpose()?
            .unwrap_or(0)
            .rem_euclid(360) as i32;
        if rotation % 90 != 0 || crop[0] >= crop[2] || crop[1] >= crop[3] {
            return Err(Error::Damaged);
        }
        Ok(Geometry { rotation, crop })
    }
}

impl Geometry {
    pub(super) fn size(self) -> PageSize {
        let [l, b, r, t] = self.crop;
        let (width, height) = if self.rotation % 180 == 0 {
            (r - l, t - b)
        } else {
            (t - b, r - l)
        };
        PageSize {
            width,
            height,
            rotation: self.rotation,
        }
    }

    pub(super) fn to_pdf(self, [x, y]: Point) -> Result<Point> {
        let [l, b, r, t] = self.crop;
        let size = self.size();
        if !(0.0..=size.width).contains(&x) || !(0.0..=size.height).contains(&y) {
            return Err(Error::Position);
        }
        Ok(match self.rotation {
            90 => [l + y, b + x],
            180 => [r - x, b + y],
            270 => [r - y, t - x],
            _ => [l + x, t - y],
        })
    }

    fn display(self, [x, y]: Point) -> Point {
        let [l, b, r, t] = self.crop;
        match self.rotation {
            90 => [y - b, x - l],
            180 => [r - x, y - b],
            270 => [t - y, r - x],
            _ => [x - l, t - y],
        }
    }

    pub(super) fn view_rect(self, [l, b, r, t]: Rect) -> Rect {
        let [x, y] = self.display([l, b]);
        let [u, v] = self.display([r, t]);
        [x.min(u), y.min(v), (x - u).abs(), (y - v).abs()]
    }

    pub(super) fn pdf_rect(self, [x, y, w, h]: Rect) -> Result<Rect> {
        if w <= 0.0 || h <= 0.0 {
            return Err(Error::Position);
        }
        let [a, b] = self.to_pdf([x, y])?;
        let [c, d] = self.to_pdf([x + w, y + h])?;
        Ok([a.min(c), b.min(d), a.max(c), b.max(d)])
    }
}
