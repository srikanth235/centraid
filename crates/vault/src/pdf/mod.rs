mod annotations;
mod forms;
mod geometry;
mod pages;
mod painted;
mod safety;
mod signature;

use lopdf::{Dictionary, Document, Object, ObjectId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub use annotations::{Rgb, SIGNATURE_INK, WASH, can_write, line_width, signature_width};
pub use forms::{Field, FieldKind, Form, OptionValue, Widget};
pub use geometry::{PageSize, Point, Rect};
pub use painted::painted;
pub(crate) use signature::set_signature;
pub use signature::{SavedSignature, SignatureKey};

pub(crate) const MAX_BYTES: usize = 8 << 20;
const MAX_PAGES: usize = 512;
const MAX_OBJECTS: usize = 8_192;
const MAX_DEPTH: usize = 24;
pub const MAX_POINTS: usize = 8_192;
const MAX_FIELDS: usize = 512;
const MAX_TEXT: usize = 4_096;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum Error {
    #[error("This PDF is locked and can’t be edited.")]
    Locked,
    #[error("This PDF has a digital signature and can’t be edited.")]
    Signed,
    #[error("This PDF appears damaged and can’t be edited.")]
    Damaged,
    #[error("This file is too large or complex to edit here.")]
    Large,
    #[error("This file uses a feature that can’t be edited here.")]
    Unsupported,
    #[error("Choose a page in this document.")]
    MissingPage,
    #[error("Keep at least one page in the document.")]
    LastPage,
    #[error("Keep the entire mark inside the page.")]
    Position,
    #[error("Draw a signature before using it.")]
    Drawing,
    #[error("Check the text and its size before saving.")]
    Text,
    #[error("That value doesn’t fit this form field.")]
    Value,
    #[error("That form field is read-only.")]
    ReadOnly,
    #[error("These PDFs contain conflicting form fields.")]
    Conflict,
    #[error("Download the original before editing it.")]
    Away,
    #[error("Choose a live PDF or picture in this vault.")]
    Missing,
    #[error("A file changed since you opened it.")]
    Stale,
    #[error("Open this document in Docs to edit it.")]
    Private,
    #[error("The saved signature couldn’t be opened.")]
    Signature,
    #[error("Check your changes before saving this PDF.")]
    Invalid,
}

impl From<lopdf::Error> for Error {
    fn from(error: lopdf::Error) -> Self {
        match error {
            lopdf::Error::Decryption(_) | lopdf::Error::InvalidPassword => Self::Locked,
            lopdf::Error::Decompress(lopdf::DecompressError::MemoryLimitExceeded { .. }) => {
                Self::Large
            }
            lopdf::Error::Unimplemented(_) => Self::Unsupported,
            _ => Self::Damaged,
        }
    }
}

impl From<Error> for crate::VaultError {
    fn from(error: Error) -> Self {
        Self::Refused {
            sentence: error.to_string(),
        }
    }
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Colour {
    Yellow,
    Green,
    Pink,
    Blue,
    Red,
    Black,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Drawing {
    pub strokes: Vec<Vec<Point>>,
}

impl Drawing {
    pub fn validate(&self) -> Result<()> {
        if self.strokes.is_empty()
            || self.strokes.iter().map(Vec::len).sum::<usize>() > MAX_POINTS
            || self.strokes.iter().any(|path| {
                path.len() < 2 || path.iter().flatten().any(|v| !(0.0..=1.0).contains(v))
            })
            || !self
                .strokes
                .iter()
                .any(|path| path.windows(2).any(|p| p[0] != p[1]))
        {
            return Err(Error::Drawing);
        }
        Ok(())
    }
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub id: String,
    pub expected_rev: i64,
    pub pages: Option<Vec<u32>>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    Highlight {
        page: u32,
        rect: Rect,
        colour: Colour,
    },
    Pen {
        page: u32,
        strokes: Vec<Vec<Point>>,
        width: f64,
        colour: Colour,
    },
    Text {
        page: u32,
        rect: Rect,
        text: String,
        size: f64,
        colour: Colour,
    },
    Signature {
        page: u32,
        rect: Rect,
        drawing: Drawing,
    },
    Fill {
        field: String,
        value: FieldValue,
    },
    Turn {
        page: u32,
        degrees: i32,
    },
    Move {
        page: u32,
        to: u32,
    },
    Remove {
        page: u32,
    },
    Insert {
        at: u32,
        source: Source,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum FieldValue {
    Text(String),
    Tick(bool),
    Empty,
}

pub(crate) struct Book {
    doc: Document,
    pages: Vec<ObjectId>,
    fill_targets: Option<Vec<Field>>,
}

fn deref<'a>(doc: &'a Document, obj: &'a Object) -> Result<&'a Object> {
    Ok(doc.dereference(obj)?.1)
}

fn attr<'a>(doc: &'a Document, dict: &'a Dictionary, key: &[u8]) -> Result<Option<&'a Object>> {
    dict.get(key).ok().map(|o| deref(doc, o)).transpose()
}

fn page_index(page: u32, len: usize) -> Result<usize> {
    page.checked_sub(1)
        .map(|i| i as usize)
        .filter(|&i| i < len)
        .ok_or(Error::MissingPage)
}

fn refs(doc: &Document, dict: &Dictionary, key: &[u8]) -> Result<Vec<ObjectId>> {
    let Some(array) = attr(doc, dict, key)? else {
        return Ok(Vec::new());
    };
    let list = array.as_array()?;
    if list.len() > MAX_OBJECTS {
        return Err(Error::Large);
    }
    Ok(list
        .iter()
        .map(Object::as_reference)
        .collect::<lopdf::Result<_>>()?)
}

fn references(ids: &[ObjectId]) -> Vec<Object> {
    ids.iter().copied().map(Object::Reference).collect()
}

impl Book {
    pub(crate) fn load(data: &[u8]) -> Result<Self> {
        let mut doc = safety::load(data)?;
        let pages = pages::flatten(&mut doc)?;
        let mut book = Self {
            doc,
            pages,
            fill_targets: None,
        };
        book.fill_targets = Some(book.fields()?);
        Ok(book)
    }

    pub(crate) fn page(&self, page: u32) -> Result<ObjectId> {
        Ok(self.pages[page_index(page, self.pages.len())?])
    }

    pub(crate) fn keep(&mut self, selected: &[u32]) -> Result<()> {
        if selected.is_empty() {
            return Err(Error::LastPage);
        }
        if selected.len() > MAX_PAGES {
            return Err(Error::Large);
        }
        let mut seen = BTreeSet::new();
        self.pages = selected
            .iter()
            .map(|&i| {
                if !seen.insert(i) {
                    return Err(Error::Invalid);
                }
                self.page(i)
            })
            .collect::<Result<_>>()?;
        self.rebuild()
    }

    pub(crate) fn change(&mut self, change: Change) -> Result<()> {
        match change {
            Change::Turn { page, degrees } => {
                let id = self.page(page)?;
                if !matches!(degrees, -270 | -180 | -90 | 90 | 180 | 270) {
                    return Err(Error::Invalid);
                }
                let angle = (self.geometry(id)?.rotation + degrees).rem_euclid(360);
                self.doc.get_dictionary_mut(id)?.set("Rotate", angle);
            }
            Change::Move { page, to } => {
                let i = page_index(page, self.pages.len())?;
                let dest = page_index(to, self.pages.len())?;
                let id = self.pages.remove(i);
                self.pages.insert(dest, id);
            }
            Change::Remove { page } => {
                let i = page_index(page, self.pages.len())?;
                if self.pages.len() == 1 {
                    return Err(Error::LastPage);
                }
                self.pages.remove(i);
                self.rebuild()?;
            }
            Change::Fill { field, value } => self.fill(&field, value)?,
            Change::Insert { .. } => return Err(Error::Invalid),
            mark => self.annotate(mark)?,
        }
        if self.doc.objects.len() > MAX_OBJECTS || self.stream_bytes() > MAX_BYTES {
            return Err(Error::Large);
        }
        Ok(())
    }

    fn stream_bytes(&self) -> usize {
        self.doc
            .objects
            .values()
            .filter_map(|obj| obj.as_stream().ok())
            .map(|stream| stream.content.len())
            .sum()
    }

    pub(crate) fn write(mut self) -> Result<Vec<u8>> {
        self.rebuild()?;
        self.fields()?;
        safety::save(&mut self.doc)
    }
}
