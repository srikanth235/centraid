use super::annotations::{helvetica, text_appearance};
use super::geometry::bounds;
use super::{
    Book, Colour, Error, FieldValue, MAX_DEPTH, MAX_FIELDS, MAX_TEXT, PageSize, Rect, Result, attr,
    deref, references, refs,
};
use lopdf::{Dictionary, Document, Object, ObjectId, decode_text_string, dictionary, text_string};
use std::collections::{BTreeMap, BTreeSet};

pub struct Form {
    pub rev: i64,
    pub pages: Vec<PageSize>,
    pub fields: Vec<Field>,
    pub filled: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FieldKind {
    Text,
    Tick,
    Choice,
    Radio,
}

pub struct Field {
    pub name: String,
    pub label: String,
    pub kind: FieldKind,
    pub value: FieldValue,
    pub options: Vec<OptionValue>,
    pub read_only: bool,
    pub max_length: Option<usize>,
    pub widgets: Vec<Widget>,
    object: ObjectId,
    flags: i64,
}

impl Field {
    #[must_use]
    pub fn takes_lines(&self) -> bool {
        self.flags & (1 << 12) != 0
    }

    /// The size of the words typed into a box `height` tall, and how far under its top their first
    /// line stands: one line stands in its middle.
    #[must_use]
    pub fn words_at(&self, height: f64) -> (f64, f64) {
        let size = (height * 0.7).clamp(1.0, 12.0);
        if self.takes_lines() {
            (size, size * 1.15)
        } else {
            (size, height / 2.0 + size * 0.35)
        }
    }
}

pub struct OptionValue {
    pub value: String,
    pub label: String,
}

pub struct Widget {
    pub page: u32,
    pub rect: Rect,
    pub on: Option<String>,
    object: ObjectId,
}

fn inherited<'a>(doc: &'a Document, chain: &[ObjectId], key: &[u8]) -> Result<Option<&'a Object>> {
    for &id in chain {
        if let Some(value) = attr(doc, doc.get_dictionary(id)?, key)? {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

fn label(obj: &Object) -> Result<String> {
    if obj.as_str()?.len() > MAX_TEXT * 2 + 2 {
        return Err(Error::Large);
    }
    Ok(decode_text_string(obj)?)
}

fn options(doc: &Document, array: Option<&Object>) -> Result<Vec<OptionValue>> {
    let Some(array) = array else {
        return Ok(Vec::new());
    };
    let array = array.as_array()?;
    if array.len() > MAX_FIELDS {
        return Err(Error::Large);
    }
    array
        .iter()
        .map(|item| {
            let item = deref(doc, item)?;
            if let Object::Array(pair) = item {
                let [value, display] = pair.as_slice() else {
                    return Err(Error::Damaged);
                };
                Ok(OptionValue {
                    value: label(deref(doc, value)?)?,
                    label: label(deref(doc, display)?)?,
                })
            } else {
                let value = label(item)?;
                Ok(OptionValue {
                    label: value.clone(),
                    value,
                })
            }
        })
        .collect()
}

fn on_name(doc: &Document, widget: &Dictionary) -> Result<String> {
    let ap = widget.get_deref(b"AP", doc)?.as_dict()?;
    let states = ap.get_deref(b"N", doc)?.as_dict()?;
    if !states.has(b"Off") || states.len() != 2 {
        return Err(Error::Unsupported);
    }
    for (_, value) in states.iter() {
        let appearance = deref(doc, value)?.as_stream()?;
        if appearance.dict.get(b"Subtype")?.as_name()? != b"Form" {
            return Err(Error::Damaged);
        }
        bounds(doc, appearance.dict.get(b"BBox")?)?;
    }
    let (on, _) = states
        .iter()
        .find(|(k, _)| k.as_slice() != b"Off")
        .ok_or(Error::Damaged)?;
    String::from_utf8(on.clone()).map_err(|_| Error::Unsupported)
}

fn parents(doc: &Document, mut current: ObjectId) -> Result<Vec<ObjectId>> {
    let mut chain = Vec::new();
    loop {
        if chain.len() >= MAX_DEPTH || chain.contains(&current) {
            return Err(Error::Damaged);
        }
        chain.push(current);
        let Ok(parent) = doc.get_dictionary(current)?.get(b"Parent") else {
            break;
        };
        current = parent.as_reference()?;
    }
    Ok(chain)
}

fn read_field(doc: &Document, chain: &[ObjectId]) -> Result<Option<Field>> {
    let value = |key: &[u8]| inherited(doc, chain, key);
    let flags = value(b"Ff")?
        .map(Object::as_i64)
        .transpose()?
        .unwrap_or_default();
    let kind = match value(b"FT")?.ok_or(Error::Damaged)?.as_name()? {
        b"Tx" if flags & (1 << 13 | 1 << 20 | 1 << 25) == 0 => FieldKind::Text,
        b"Ch" if flags & (1 << 21) == 0 => FieldKind::Choice,
        b"Btn" if flags & (1 << 16) != 0 => return Ok(None),
        b"Btn" if flags & (1 << 15) != 0 => FieldKind::Radio,
        b"Btn" => FieldKind::Tick,
        b"Sig" => return Err(Error::Signed),
        _ => return Err(Error::Unsupported),
    };
    let mut names = Vec::new();
    let mut object = None;
    for &id in chain {
        if let Some(name) = attr(doc, doc.get_dictionary(id)?, b"T")? {
            names.push(label(name)?);
            object.get_or_insert(id);
        }
    }
    names.reverse();
    let name = names.join(".");
    if name.is_empty() || name.len() > MAX_TEXT {
        return Err(Error::Damaged);
    }
    let title = value(b"TU")?
        .map(label)
        .transpose()?
        .unwrap_or_else(|| name.clone());
    let max_length = value(b"MaxLen")?
        .map(Object::as_i64)
        .transpose()?
        .map(|n| usize::try_from(n).map_err(|_| Error::Damaged))
        .transpose()?;
    let choices = if kind == FieldKind::Choice {
        options(doc, value(b"Opt")?)?
    } else {
        Vec::new()
    };
    let current = match (kind, value(b"V")?) {
        (_, None | Some(Object::Null)) => FieldValue::Empty,
        (FieldKind::Tick, Some(v)) => FieldValue::Tick(v.as_name()? != b"Off"),
        (FieldKind::Radio, Some(v)) if v.as_name()? == b"Off" => FieldValue::Empty,
        (FieldKind::Radio, Some(v)) => FieldValue::Text(
            String::from_utf8(v.as_name()?.to_vec()).map_err(|_| Error::Unsupported)?,
        ),
        (_, Some(Object::Array(v))) if v.len() == 1 => FieldValue::Text(label(deref(doc, &v[0])?)?),
        (_, Some(v)) => FieldValue::Text(label(v)?),
    };
    Ok(Some(Field {
        name,
        label: title,
        kind,
        value: current,
        options: choices,
        read_only: flags & 1 != 0,
        max_length,
        widgets: Vec::new(),
        object: object.ok_or(Error::Damaged)?,
        flags,
    }))
}

fn order(a: &Widget, b: &Widget) -> std::cmp::Ordering {
    a.page
        .cmp(&b.page)
        .then(a.rect[1].total_cmp(&b.rect[1]))
        .then(a.rect[0].total_cmp(&b.rect[0]))
        .then(a.object.cmp(&b.object))
}

impl Book {
    fn form_dict(&self) -> Result<Option<&Dictionary>> {
        Ok(attr(&self.doc, self.doc.catalog()?, b"AcroForm")?
            .map(Object::as_dict)
            .transpose()?)
    }

    pub(crate) fn inspect(mut self, rev: i64) -> Result<Form> {
        let fields = match self.fill_targets.take() {
            Some(fields) => fields,
            None => self.fields()?,
        };
        let pages = self
            .pages
            .iter()
            .map(|p| self.geometry(*p).map(|g| g.size()))
            .collect::<Result<_>>()?;
        let filled = fields
            .iter()
            .filter(|f| match &f.value {
                FieldValue::Tick(checked) => *checked,
                FieldValue::Text(s) => !s.trim().is_empty(),
                FieldValue::Empty => false,
            })
            .count();
        Ok(Form {
            rev,
            pages,
            fields,
            filled,
        })
    }

    pub(super) fn fields(&self) -> Result<Vec<Field>> {
        let mut fields = BTreeMap::<String, Field>::new();
        let mut seen = BTreeSet::new();
        let mut total_options = 0;
        let mut total_text = 0;
        let roots = self
            .form_dict()?
            .map(|d| refs(&self.doc, d, b"Fields"))
            .transpose()?
            .unwrap_or_default();
        for (i, &page) in self.pages.iter().enumerate() {
            let geo = self.geometry(page)?;
            for object in refs(&self.doc, self.doc.get_dictionary(page)?, b"Annots")? {
                if !seen.insert(object) {
                    return Err(Error::Damaged);
                }
                let dict = self.doc.get_dictionary(object)?;
                if dict.get(b"Subtype")?.as_name()? != b"Widget" {
                    continue;
                }
                if seen.len() > MAX_FIELDS * 4 {
                    return Err(Error::Large);
                }
                if let Ok(p) = dict.get(b"P")
                    && p.as_reference()? != page
                {
                    return Err(Error::Damaged);
                }
                let chain = parents(&self.doc, object)?;
                if !roots.contains(chain.last().ok_or(Error::Damaged)?) {
                    return Err(Error::Damaged);
                }
                for pair in chain.windows(2) {
                    let children = refs(&self.doc, self.doc.get_dictionary(pair[1])?, b"Kids")?;
                    if !children.contains(&pair[0]) {
                        return Err(Error::Damaged);
                    }
                }
                let Some(field) = read_field(&self.doc, &chain)? else {
                    continue;
                };
                total_options += field.options.len();
                total_text += field.label.len() + field.name.len();
                if let FieldValue::Text(value) = &field.value {
                    total_text += value.len();
                }
                total_text += field
                    .options
                    .iter()
                    .map(|o| o.label.len() + o.value.len())
                    .sum::<usize>();
                if total_options > 4096 || total_text > 1 << 20 {
                    return Err(Error::Large);
                }
                let owner = field.object;
                let field = fields.entry(field.name.clone()).or_insert(field);
                if owner != field.object {
                    return Err(Error::Conflict);
                }
                let on = match field.kind {
                    FieldKind::Tick | FieldKind::Radio => Some(on_name(&self.doc, dict)?),
                    _ => None,
                };
                if field.kind == FieldKind::Radio
                    && let Some(value) = &on
                {
                    field.options.push(OptionValue {
                        value: value.clone(),
                        label: value.clone(),
                    });
                }
                let rect = geo.view_rect(bounds(&self.doc, dict.get(b"Rect")?)?);
                field.widgets.push(Widget {
                    page: i as u32 + 1,
                    rect,
                    object,
                    on,
                });
            }
        }
        if fields.len() > MAX_FIELDS {
            return Err(Error::Large);
        }
        let mut fields = fields.into_values().collect::<Vec<_>>();
        for field in &mut fields {
            field.widgets.sort_by(order);
        }
        fields.sort_by(|a, b| order(&a.widgets[0], &b.widgets[0]));
        Ok(fields)
    }

    pub(super) fn fill(&mut self, name: &str, value: FieldValue) -> Result<()> {
        if self.fill_targets.is_none() {
            self.fill_targets = Some(self.fields()?);
        }
        let field = self
            .fill_targets
            .as_ref()
            .and_then(|targets| targets.iter().find(|f| f.name == name))
            .ok_or(Error::Value)?;
        if field.read_only {
            return Err(Error::ReadOnly);
        }
        let mut display = String::new();
        let mut index = None;
        let stored = match (&field.kind, &value) {
            (FieldKind::Text, FieldValue::Text(text)) => {
                if field
                    .max_length
                    .is_some_and(|max| text.chars().count() > max)
                    || (text.contains(['\r', '\n']) && !field.takes_lines())
                {
                    return Err(Error::Value);
                }
                display.clone_from(text);
                text_string(text)
            }
            (FieldKind::Choice, FieldValue::Text(text)) => {
                index = field.options.iter().position(|o| o.value == *text);
                if let Some(i) = index {
                    display.clone_from(&field.options[i].label);
                } else if field.flags & (1 << 18) != 0 {
                    display.clone_from(text);
                } else {
                    return Err(Error::Value);
                }
                text_string(text)
            }
            (FieldKind::Tick, FieldValue::Tick(true)) => {
                Object::from(field.widgets[0].on.as_deref().ok_or(Error::Damaged)?)
            }
            (FieldKind::Radio, FieldValue::Text(text))
                if field.options.iter().any(|o| o.value == *text) =>
            {
                Object::from(text.clone())
            }
            (FieldKind::Radio, FieldValue::Empty) if field.flags & (1 << 14) != 0 => {
                return Err(Error::Value);
            }
            (FieldKind::Tick, FieldValue::Tick(false))
            | (FieldKind::Tick | FieldKind::Radio, FieldValue::Empty) => Object::from("Off"),
            (_, FieldValue::Empty) => text_string(""),
            _ => return Err(Error::Value),
        };
        if display.len() > MAX_TEXT {
            return Err(Error::Value);
        }
        let owner = self.doc.get_dictionary_mut(field.object)?;
        owner.set("V", stored.clone());
        if field.kind == FieldKind::Choice {
            owner.remove(b"I");
            if let Some(i) = index {
                owner.set("I", vec![Object::Integer(i as i64)]);
            }
        }
        for widget in &field.widgets {
            if let Some(on) = &widget.on {
                let state = if stored.as_name()? == on.as_bytes() {
                    on.as_str()
                } else {
                    "Off"
                };
                self.doc.get_dictionary_mut(widget.object)?.set("AS", state);
            } else {
                let obj = self.doc.get_dictionary(widget.object)?.get(b"Rect")?;
                let rect = bounds(&self.doc, obj)?;
                let words = field.words_at(rect[3] - rect[1]);
                let ap = text_appearance(&mut self.doc, rect, 0, &display, words, Colour::Black)?;
                self.doc.get_dictionary_mut(widget.object)?.set("AP", ap);
            }
        }
        Ok(())
    }

    /// Many forms leave a value without a drawing and expect the reader to make one.
    pub(super) fn draw_values(&mut self) -> Result<()> {
        for field in self.fields().unwrap_or_default() {
            let FieldValue::Text(value) = &field.value else {
                continue;
            };
            if field.kind == FieldKind::Radio || value.is_empty() {
                continue;
            }
            let words = field
                .options
                .iter()
                .find(|o| o.value == *value)
                .map_or(value, |o| &o.label);
            for widget in &field.widgets {
                let dict = self.doc.get_dictionary(widget.object)?;
                if dict.has(b"AP") {
                    continue;
                }
                let rect = bounds(&self.doc, dict.get(b"Rect")?)?;
                let at = field.words_at(rect[3] - rect[1]);
                match text_appearance(&mut self.doc, rect, 0, words, at, Colour::Black) {
                    Ok(ap) => self.doc.get_dictionary_mut(widget.object)?.set("AP", ap),
                    Err(Error::Text) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(())
    }

    pub(super) fn retain_fields(&mut self) -> Result<()> {
        let Some(form) = self.form_dict()? else {
            return Ok(());
        };
        let mut keep = BTreeSet::new();
        for &page in &self.pages {
            for id in refs(&self.doc, self.doc.get_dictionary(page)?, b"Annots")? {
                if self.doc.get_dictionary(id)?.get(b"Subtype")?.as_name()? == b"Widget" {
                    keep.extend(parents(&self.doc, id)?);
                }
            }
        }
        let selected = |doc: &Document, dict: &Dictionary| -> Result<Vec<Object>> {
            let mut kids = refs(doc, dict, b"Kids")?;
            kids.retain(|id| keep.contains(id));
            Ok(references(&kids))
        };
        let mut roots = refs(&self.doc, form, b"Fields")?;
        roots.retain(|id| keep.contains(id));
        if roots.is_empty() {
            self.doc.catalog_mut()?.remove(b"AcroForm");
            return Ok(());
        }
        let mut form = form.clone();
        form.set("Fields", references(&roots));
        for &id in &keep {
            let obj = self.doc.get_dictionary(id)?;
            if obj.has(b"Kids") {
                let kids = selected(&self.doc, obj)?;
                self.doc.get_dictionary_mut(id)?.set("Kids", kids);
            }
        }
        self.doc.catalog_mut()?.set("AcroForm", form);
        Ok(())
    }

    pub(super) fn join_form(&mut self, other: Object) -> Result<()> {
        let Some(form) = self.form_dict()? else {
            self.doc.catalog_mut()?.set("AcroForm", other);
            return Ok(());
        };
        let other = deref(&self.doc, &other)?.as_dict()?;
        let mut form = form.clone();
        let mut fields = refs(&self.doc, &form, b"Fields")?;
        fields.extend(refs(&self.doc, other, b"Fields")?);
        form.set("Fields", references(&fields));
        let mut resources = attr(&self.doc, &form, b"DR")?
            .map(Object::as_dict)
            .transpose()?
            .cloned()
            .unwrap_or_default();
        if let Some(extra) = attr(&self.doc, other, b"DR")? {
            for (key, group) in extra.as_dict()?.iter() {
                let mut merged = attr(&self.doc, &resources, key)?
                    .map(Object::as_dict)
                    .transpose()?
                    .cloned()
                    .unwrap_or_default();
                for (name, obj) in deref(&self.doc, group)?.as_dict()?.iter() {
                    if !merged.has(name) {
                        merged.set(name.clone(), obj.clone());
                    }
                }
                resources.set(key.clone(), merged);
            }
        }
        if !resources.has(b"Font") {
            resources.set("Font", dictionary! {"Helv"=>helvetica()});
        }
        form.set("DR", resources);
        self.doc.catalog_mut()?.set("AcroForm", form);
        Ok(())
    }
}
