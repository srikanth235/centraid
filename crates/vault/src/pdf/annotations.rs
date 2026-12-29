use super::{
    Book, Change, Colour, Error, MAX_POINTS, MAX_TEXT, Point, Rect, Result, geometry::Geometry,
    references, refs,
};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary, text_string};
use std::fmt::Write;

pub type Rgb = [u8; 3];

/// How much of a highlight's colour is laid over the page, multiplied with what is under it.
pub const WASH: f64 = 0.5;
pub const SIGNATURE_INK: Rgb = [0x1B, 0x2A, 0x55];

impl Colour {
    /// The colour a highlight is laid down in, at [`WASH`].
    #[must_use]
    pub fn wash(self) -> Rgb {
        match self {
            Self::Yellow => [0xF7, 0xBF, 0x00],
            Self::Green => [0x53, 0xBB, 0x6B],
            Self::Pink => [0xE9, 0x67, 0x85],
            Self::Blue => [0x53, 0x9B, 0xE1],
            Self::Red => [0xE8, 0x6A, 0x5C],
            Self::Black => [0x00, 0x00, 0x00],
        }
    }

    /// The colour of a pen or of typed words.
    #[must_use]
    pub fn ink(self) -> Rgb {
        match self {
            Self::Yellow => [0xF7, 0xBF, 0x00],
            Self::Green => [0x1E, 0x7F, 0x4F],
            Self::Pink => [0xD1, 0x3F, 0x72],
            Self::Blue => [0x24, 0x57, 0xC5],
            Self::Red => [0xD9, 0x3A, 0x2B],
            Self::Black => [0x00, 0x00, 0x00],
        }
    }
}

/// The width a signature `height` tall is drawn in.
#[must_use]
pub fn signature_width(height: f64) -> f64 {
    (height / 28.0).clamp(0.3, 4.0)
}

/// Helvetica's own widths from the space to the tilde, in thousandths of its size.
const WIDTHS: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667,
    611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500,
    222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
];

/// How wide a line of words is at `size`; never less than it is drawn.
#[must_use]
pub fn line_width(line: &str, size: f64) -> f64 {
    let thousandths: u32 = line
        .chars()
        .map(|letter| {
            (letter as usize)
                .checked_sub(0x20)
                .and_then(|at| WIDTHS.get(at))
                .map_or(1000, |width| u32::from(*width))
        })
        .sum();
    f64::from(thousandths) / 1000.0 * size
}

/// Whether words can be written on a page or into a field.
#[must_use]
pub fn can_write(words: &str) -> bool {
    let empty = Document::new();
    helvetica()
        .get_font_encoding_with_limit(&empty, MAX_TEXT)
        .is_ok_and(|encoding| {
            words.lines().all(|line| {
                Document::decode_text(&encoding, &Document::encode_text(&encoding, line))
                    .is_ok_and(|back| back == line)
            })
        })
}

fn parts(rgb: Rgb) -> [f64; 3] {
    rgb.map(|part| f64::from(part) / 255.0)
}

fn set(rgb: Rgb) -> String {
    let [r, g, b] = parts(rgb);
    format!("{r:.4} {g:.4} {b:.4}")
}

fn numbers(values: impl IntoIterator<Item = f64>) -> Vec<Object> {
    values.into_iter().map(Object::Real).collect()
}

fn appearance(
    doc: &mut Document,
    [l, b, r, t]: Rect,
    resources: Dictionary,
    commands: String,
) -> Result<Dictionary> {
    let id = doc.try_add_object(Stream::new(dictionary! {
        "Type"=>"XObject", "Subtype"=>"Form", "BBox"=>numbers([0.0,0.0,r-l,t-b]), "Resources"=>resources,
    },commands.into_bytes()))?;
    Ok(dictionary! {"N"=>id})
}

pub(super) fn helvetica() -> Dictionary {
    dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"}
}

pub(super) fn text_appearance(
    doc: &mut Document,
    rect: Rect,
    rotation: i32,
    text: &str,
    (size, baseline): (f64, f64),
    colour: Colour,
) -> Result<Dictionary> {
    if text.len() > MAX_TEXT || !(1.0..=256.0).contains(&size) {
        return Err(Error::Text);
    }
    let font = helvetica();
    let encoding = font.get_font_encoding_with_limit(doc, MAX_TEXT)?;
    let [l, b, r, t] = rect;
    let (w, h) = (r - l, t - b);
    let (matrix, height) = match rotation {
        90 => (format!("0 1 -1 0 {w:.4} 0"), w),
        180 => (format!("-1 0 0 -1 {w:.4} {h:.4}"), h),
        270 => (format!("0 -1 1 0 0 {h:.4}"), w),
        _ => ("1 0 0 1 0 0".to_owned(), h),
    };
    let mut commands = format!(
        "q {matrix} cm BT /Helv {size:.4} Tf {} rg 1 {:.4} Td\n",
        set(colour.ink()),
        (height - baseline).max(0.0)
    );
    for line in text.lines() {
        let encoded = Document::encode_text(&encoding, line);
        if Document::decode_text(&encoding, &encoded)? != line {
            return Err(Error::Text);
        }
        writeln!(
            commands,
            "<{}> Tj 0 {:.4} Td",
            hex::encode(&encoded),
            -size * 1.15
        )
        .map_err(|_| Error::Text)?;
    }
    commands.push_str("ET Q");
    let resources = dictionary! {"Font"=>dictionary!{"Helv"=>font}};
    appearance(doc, rect, resources, commands)
}

fn ink(
    doc: &mut Document,
    geo: Geometry,
    mut strokes: Vec<Vec<Point>>,
    width: f64,
    rgb: Rgb,
) -> Result<Dictionary> {
    if !(0.1..=72.0).contains(&width)
        || strokes.is_empty()
        || strokes.iter().any(|s| s.len() < 2)
        || strokes.iter().map(Vec::len).sum::<usize>() > MAX_POINTS
    {
        return Err(Error::Drawing);
    }
    let mut l = f64::INFINITY;
    let mut b = f64::INFINITY;
    let mut r = f64::NEG_INFINITY;
    let mut t = f64::NEG_INFINITY;
    for p in strokes.iter_mut().flatten() {
        *p = geo.to_pdf(*p)?;
        l = l.min(p[0] - width / 2.0);
        r = r.max(p[0] + width / 2.0);
        b = b.min(p[1] - width / 2.0);
        t = t.max(p[1] + width / 2.0);
    }
    let rect = [l, b, r, t];
    let mut commands = format!("q {} RG {width:.4} w 1 J 1 j\n", set(rgb));
    let mut paths = Vec::new();
    for path in strokes {
        for (i, [x, y]) in path.iter().enumerate() {
            writeln!(
                commands,
                "{:.4} {:.4} {}",
                x - l,
                y - b,
                if i == 0 { 'm' } else { 'l' }
            )
            .map_err(|_| Error::Drawing)?;
        }
        commands.push_str("S\n");
        paths.push(Object::Array(numbers(path.into_iter().flatten())));
    }
    commands.push('Q');
    Ok(dictionary! {
        "Subtype"=>"Ink", "Rect"=>numbers(rect), "C"=>numbers(parts(rgb)), "InkList"=>paths,
        "BS"=>dictionary!{"W"=>width,"S"=>"S"}, "AP"=>appearance(doc,rect,dictionary!{},commands)?
    })
}

impl Book {
    pub(super) fn annotate(&mut self, mark: Change) -> Result<()> {
        let page = match &mark {
            Change::Highlight { page, .. }
            | Change::Text { page, .. }
            | Change::Pen { page, .. }
            | Change::Signature { page, .. } => self.page(*page)?,
            _ => return Err(Error::Invalid),
        };
        let geo = self.geometry(page)?;
        let mut annot = match mark {
            Change::Highlight { rect, colour, .. } => {
                let [x, y, w, h] = rect;
                let rect = geo.pdf_rect(rect)?;
                let quad = [
                    geo.to_pdf([x, y])?,
                    geo.to_pdf([x + w, y])?,
                    geo.to_pdf([x, y + h])?,
                    geo.to_pdf([x + w, y + h])?,
                ];
                let [l, b, r, t] = rect;
                let cmds = format!(
                    "q /Alpha gs {} rg 0 0 {:.4} {:.4} re f Q",
                    set(colour.wash()),
                    r - l,
                    t - b
                );
                let resources = dictionary! {"ExtGState"=>dictionary!{"Alpha"=>dictionary!{"BM"=>"Multiply","ca"=>WASH}}};
                dictionary! {
                    "Subtype"=>"Highlight", "Rect"=>numbers(rect), "QuadPoints"=>numbers(quad.into_iter().flatten()),
                    "C"=>numbers(parts(colour.wash())), "CA"=>WASH, "AP"=>appearance(&mut self.doc,rect,resources,cmds)?
                }
            }
            Change::Text {
                rect,
                text,
                size,
                colour,
                ..
            } => {
                if text.trim().is_empty() {
                    return Err(Error::Text);
                }
                let rect = geo.pdf_rect(rect)?;
                dictionary! {
                    "Subtype"=>"FreeText", "Rect"=>numbers(rect), "Contents"=>text_string(&text),
                    "DA"=>Object::string_literal(format!("/Helv {size:.4} Tf {} rg",set(colour.ink()))),
                    "BS"=>dictionary!{"W"=>0}, "Rotate"=>geo.rotation,
                    "AP"=>text_appearance(&mut self.doc,rect,geo.rotation,&text,(size,size),colour)?
                }
            }
            Change::Pen {
                strokes,
                width,
                colour,
                ..
            } => ink(&mut self.doc, geo, strokes, width, colour.ink())?,
            Change::Signature { rect, drawing, .. } => {
                geo.pdf_rect(rect)?;
                drawing.validate()?;
                let [x, y, w, h] = rect;
                let mut strokes = drawing.strokes;
                for p in strokes.iter_mut().flatten() {
                    *p = [x + w * p[0], y + h * p[1]];
                }
                ink(
                    &mut self.doc,
                    geo,
                    strokes,
                    signature_width(h),
                    SIGNATURE_INK,
                )?
            }
            _ => return Err(Error::Invalid),
        };
        annot.set("Type", "Annot");
        annot.set("F", 4);
        annot.set("P", page);
        self.add_annotation(page, annot)
    }

    fn add_annotation(&mut self, page: ObjectId, annotation: Dictionary) -> Result<()> {
        let mut existing = refs(&self.doc, self.doc.get_dictionary(page)?, b"Annots")?;
        existing.push(self.doc.try_add_object(annotation)?);
        self.doc
            .get_dictionary_mut(page)?
            .set("Annots", references(&existing));
        Ok(())
    }
}
