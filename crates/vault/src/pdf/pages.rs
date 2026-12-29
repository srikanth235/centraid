use super::{
    Book, Error, MAX_DEPTH, MAX_OBJECTS, MAX_PAGES, Result, attr, deref, page_index, references,
    refs,
};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use lopdf::{Document, Object, ObjectId, Stream, dictionary};
use std::collections::BTreeSet;
use std::io::Cursor;

/// A photograph's kept preview, 2048 pixels on its longest side.
const PICTURE_PIXELS: u64 = 2_048 * 2_048;

const INHERITED: [&[u8]; 4] = [b"MediaBox", b"CropBox", b"Rotate", b"Resources"];

pub(super) fn flatten(doc: &mut Document) -> Result<Vec<ObjectId>> {
    let root = doc.catalog()?.get(b"Pages")?.as_reference()?;
    let mut pages = Vec::new();
    let mut seen = BTreeSet::new();
    visit(doc, root, None, [None; 4], &mut pages, &mut seen, 0)?;
    if pages.is_empty() {
        return Err(Error::Damaged);
    }
    for id in &pages {
        doc.get_dictionary_mut(*id)?.set("Parent", root);
    }
    doc.set_object(
        root,
        dictionary! { "Type" => "Pages", "Kids"=>references(&pages), "Count"=>pages.len() as i64 },
    );
    Ok(pages)
}

fn visit(
    doc: &mut Document,
    id: ObjectId,
    parent: Option<ObjectId>,
    mut inherited: [Option<ObjectId>; 4],
    pages: &mut Vec<ObjectId>,
    seen: &mut BTreeSet<ObjectId>,
    depth: usize,
) -> Result<()> {
    if !seen.insert(id) {
        return Err(Error::Damaged);
    }
    if depth > MAX_DEPTH {
        return Err(Error::Large);
    }
    let dict = doc.get_dictionary(id)?;
    if dict
        .get(b"Parent")
        .ok()
        .map(Object::as_reference)
        .transpose()?
        != parent
    {
        return Err(Error::Damaged);
    }
    match dict.get_type()? {
        b"Page" if parent.is_some() => {
            if pages.len() == MAX_PAGES {
                return Err(Error::Large);
            }
            if let Some(contents) = attr(doc, dict, b"Contents")? {
                match contents {
                    Object::Array(parts) => {
                        for part in parts {
                            deref(doc, part)?.as_stream()?;
                        }
                    }
                    Object::Stream(_) | Object::Null => {}
                    _ => return Err(Error::Damaged),
                }
            }
            let page = doc.get_dictionary_mut(id)?;
            for (key, value) in INHERITED.iter().zip(inherited) {
                if let Some(value) = value
                    && !page.has(key)
                {
                    page.set(*key, value);
                }
            }
            pages.push(id);
        }
        b"Pages" => {
            let children = refs(doc, dict, b"Kids")?;
            let count = dict.get_deref(b"Count", doc)?.as_i64()?;
            let before = pages.len();
            for (key, value) in INHERITED.iter().zip(&mut inherited) {
                if let Some(obj) = doc.get_dictionary_mut(id)?.remove(key) {
                    *value = Some(match obj {
                        Object::Reference(r) => r,
                        obj => doc.try_add_object(obj)?,
                    });
                }
            }
            for child in children {
                visit(doc, child, Some(id), inherited, pages, seen, depth + 1)?;
            }
            if count != (pages.len() - before) as i64 {
                return Err(Error::Damaged);
            }
        }
        _ => return Err(Error::Damaged),
    }
    Ok(())
}

impl Book {
    pub(crate) fn new() -> Self {
        let mut doc = Document::with_version("1.7");
        let root =
            doc.add_object(dictionary! {"Type"=>"Pages", "Kids"=>Vec::<Object>::new(), "Count"=>0});
        let catalog = doc.add_object(dictionary! {"Type"=>"Catalog", "Pages"=>root});
        doc.trailer.set("Root", catalog);
        Self {
            doc,
            pages: Vec::new(),
            fill_targets: None,
        }
    }

    pub(crate) fn page_count(&self) -> usize {
        self.pages.len()
    }

    fn root(&self) -> Result<ObjectId> {
        Ok(self.doc.catalog()?.get(b"Pages")?.as_reference()?)
    }

    pub(super) fn rebuild(&mut self) -> Result<()> {
        if self.pages.is_empty() {
            return Err(Error::LastPage);
        }
        self.fill_targets = None;
        let root = self.root()?;
        let tree = self.doc.get_dictionary_mut(root)?;
        tree.set("Kids", references(&self.pages));
        tree.set("Count", self.pages.len() as i64);
        let kept: BTreeSet<_> = self.pages.iter().copied().collect();
        let has_removed_pages = |doc: &Document| {
            doc.objects.iter().any(|(id, obj)| {
                obj.as_dict().is_ok_and(|d| d.has_type(b"Page")) && !kept.contains(id)
            })
        };
        if has_removed_pages(&self.doc) {
            self.retain_fields()?;
        }
        self.doc.prune_objects();
        if has_removed_pages(&self.doc) {
            return Err(Error::Unsupported);
        }
        Ok(())
    }

    pub(crate) fn insert(&mut self, at: u32, mut other: Self) -> Result<()> {
        let dest = page_index(at, self.pages.len() + 1)?;
        if self.pages.len() + other.pages.len() > MAX_PAGES
            || self.doc.objects.len() + other.doc.objects.len() > MAX_OBJECTS
        {
            return Err(Error::Large);
        }
        if self.stream_bytes() + other.stream_bytes() > super::MAX_BYTES {
            return Err(Error::Large);
        }
        self.fill_targets = None;
        let root = self.root()?;
        other.doc.prune_objects();
        other.doc.renumber_objects_with(self.doc.max_id + 1);
        let pages = other.doc.page_iter().collect::<Vec<_>>();
        if pages.len() != other.pages.len() {
            return Err(Error::Damaged);
        }
        for id in &pages {
            other.doc.get_dictionary_mut(*id)?.set("Parent", root);
        }
        let form = other.doc.catalog()?.get(b"AcroForm").ok().cloned();
        self.doc.max_id = other.doc.max_id;
        self.doc.objects.append(&mut other.doc.objects);
        self.pages.splice(dest..dest, pages);
        if let Some(form) = form {
            self.join_form(form)?;
        }
        Ok(())
    }

    pub(crate) fn picture(bytes: Vec<u8>) -> Result<Self> {
        let format = image::guess_format(&bytes).map_err(|_| Error::Unsupported)?;
        if !matches!(
            format,
            ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP
        ) {
            return Err(Error::Unsupported);
        }
        let mut limit = Limits::default();
        limit.max_image_width = Some(8_192);
        limit.max_image_height = Some(8_192);
        limit.max_alloc = Some(12 << 20);
        let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
        reader.limits(limit);
        let mut decoder = reader.into_decoder().map_err(|_| Error::Unsupported)?;
        let (w, h) = decoder.dimensions();
        if w == 0
            || h == 0
            || u64::from(w) * u64::from(h) > PICTURE_PIXELS
            || decoder.total_bytes() > 12 << 20
        {
            return Err(Error::Large);
        }
        let orientation = decoder.orientation().map_err(|_| Error::Unsupported)?;
        let mut image = DynamicImage::from_decoder(decoder).map_err(|_| Error::Unsupported)?;
        image.apply_orientation(orientation);
        let (w, h) = (image.width(), image.height());
        if image.color().has_alpha() {
            let mut rgba = image.into_rgba8();
            for pixel in rgba.pixels_mut() {
                let a = u16::from(pixel[3]);
                for c in &mut pixel.0[..3] {
                    *c = ((u16::from(*c) * a + 255 * (255 - a)) / 255) as u8;
                }
            }
            image = DynamicImage::ImageRgba8(rgba);
        }
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 92)
            .encode_image(&image)
            .map_err(|_| Error::Unsupported)?;
        if jpeg.len() > 4 << 20 {
            return Err(Error::Large);
        }
        let mut book = Self::new();
        let picture = book.doc.add_object(Stream::new(dictionary! {
            "Type"=>"XObject", "Subtype"=>"Image", "Filter"=>"DCTDecode", "ColorSpace"=>"DeviceRGB",
            "Width"=>w, "Height"=>h, "BitsPerComponent"=>8
        }, jpeg));
        let content = book.doc.add_object(Stream::new(
            dictionary! {},
            format!("q {w} 0 0 {h} 0 0 cm /Photo Do Q\n").into_bytes(),
        ));
        let page = book.doc.add_object(dictionary! {
            "Type"=>"Page", "Parent"=>book.root()?, "MediaBox"=>vec![0.into(),0.into(),w.into(),h.into()],
            "Resources"=>dictionary! {"XObject"=>dictionary! {"Photo"=>picture}},
            "Contents"=>content
        });
        book.pages.push(page);
        book.rebuild()?;
        Ok(book)
    }
}
