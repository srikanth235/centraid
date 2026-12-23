//! THE SHARED TEXT FIELD'S STATE (app-plane §5.3). The shell owns caret, selection and
//! composition and sends a change only for a committed edit, with `seq` rising per field. Rust
//! keeps the value and a `rev` that rises whenever the value it holds changes, and answers with
//! both; the shell adopts Rust's value only when it differs and no edit above its last `seq` is
//! unsent, so the caret never jumps.

use crate::strings::{Locale, fill, shared};
use std::collections::{BTreeMap, BTreeSet};
use zeroize::Zeroizing;

/// What became of one change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Taken {
    /// The edit is the field's value now.
    Applied,
    /// A `seq` the field has already passed: a reordered or repeated send. Nothing changed.
    Stale,
}

/// One field's value, `rev` and the last `seq` taken.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct TextField {
    value: Zeroizing<String>,
    rev: u64,
    seq: u64,
}

impl TextField {
    #[must_use]
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            value: Zeroizing::new(value.into()),
            rev: 0,
            seq: 0,
        }
    }

    #[must_use]
    pub fn value(&self) -> &str {
        &self.value
    }

    #[must_use]
    pub fn rev(&self) -> u64 {
        self.rev
    }

    #[must_use]
    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// The shell's committed edit. `max_chars` of 0 means no limit; text past it is cut, so the
    /// value Rust answers with differs from what the shell sent and the shell adopts it.
    pub fn change(&mut self, seq: u64, text: &str, max_chars: usize) -> Taken {
        if seq <= self.seq {
            return Taken::Stale;
        }
        self.seq = seq;
        let kept = Zeroizing::new(if max_chars == 0 {
            text.to_owned()
        } else {
            text.chars().take(max_chars).collect()
        });
        if kept != self.value {
            self.value = kept;
            self.rev += 1;
        }
        Taken::Applied
    }

    /// Rust's own change (a chip made from a typed date, a cleared form): the shell adopts it.
    /// Returns whether the value changed.
    pub fn set(&mut self, value: impl Into<String>) -> bool {
        let value = Zeroizing::new(value.into());
        if value == self.value {
            return false;
        }
        self.value = value;
        self.rev += 1;
        true
    }
}

impl std::fmt::Debug for TextField {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TextField")
            .field("value", &"[redacted]")
            .field("rev", &self.rev)
            .field("seq", &self.seq)
            .finish()
    }
}

/// The fields of one room, by the name the builder gave them.
#[derive(Debug, Default, Clone)]
pub struct Fields {
    by_name: BTreeMap<String, TextField>,
    limits: BTreeMap<String, usize>,
    errors: BTreeMap<String, String>,
    mentions: BTreeSet<String>,
    sheet: Option<(String, String, String)>,
    pins: BTreeMap<String, Vec<(String, String)>>,
}

/// The `@` or `[[` the member is typing at the end of `text`, and what follows it: the same
/// reading the shells' note editors make of the text before the caret.
#[must_use]
pub fn trailing_trigger(text: &str) -> Option<(&'static str, String)> {
    let line = text.rsplit('\n').next().unwrap_or(text);
    if let Some(open) = line.rfind("[[") {
        let after = &line[open + 2..];
        if !after.contains([']', '[']) && after.chars().count() <= 64 {
            return Some(("[[", after.to_owned()));
        }
    }
    if let Some(at) = line.rfind('@') {
        let boundary = at == 0
            || line[..at]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace);
        let after = &line[at + 1..];
        if boundary
            && after.chars().count() <= 32
            && !after.contains(['.', ',', ';', ':', '[', ']', '@'])
        {
            return Some(("@", after.to_owned()));
        }
    }
    None
}

impl Fields {
    /// The field `name`, started at `initial` the first time a room asks for it.
    pub fn get_or(&mut self, name: &str, initial: &str) -> &TextField {
        self.by_name
            .entry(name.to_owned())
            .or_insert_with(|| TextField::new(initial))
    }

    /// Field `name` takes `@` mentions: its text is read for a trigger at its end, and a pick pins.
    pub fn takes_mentions(&mut self, name: &str) {
        self.mentions.insert(name.to_owned());
    }

    /// Reads field `name`'s current text for a trigger, after Rust set it from a change it
    /// handled itself.
    pub fn read_trigger(&mut self, name: &str) {
        if self.mentions.contains(name) {
            self.sheet = trailing_trigger(self.value(name).unwrap_or_default())
                .map(|(trigger, query)| (name.to_owned(), trigger.to_owned(), query));
        }
    }

    /// The trigger and query being typed in field `name`, when it takes mentions.
    #[must_use]
    pub fn mention_sheet(&self, name: &str) -> Option<(&str, &str)> {
        self.sheet
            .as_ref()
            .filter(|(field, _, _)| field == name)
            .map(|(_, trigger, query)| (trigger.as_str(), query.as_str()))
    }

    /// The member picked `title` (item `id`) from field `name`'s sheet: the trigger becomes
    /// `[[title]]` and the pin is kept for the next save. Returns whether there was a trigger.
    pub fn pick_mention(&mut self, name: &str, id: &str, title: &str) -> bool {
        let Some((field, trigger, query)) = self.sheet.take() else {
            return false;
        };
        if field != name {
            self.sheet = Some((field, trigger, query));
            return false;
        }
        let Some(current) = self.by_name.get_mut(name) else {
            return false;
        };
        let needle = format!("{trigger}{query}");
        let Some(start) = current.value().rfind(&needle) else {
            return false;
        };
        let mut next = current.value().to_owned();
        next.replace_range(start..start + needle.len(), &format!("[[{title}]]"));
        current.set(next);
        self.pins
            .entry(name.to_owned())
            .or_default()
            .push((title.to_owned(), id.to_owned()));
        true
    }

    /// The picks of field `name` as the `mentions` a save carries.
    #[must_use]
    pub fn pins(&self, name: &str) -> serde_json::Value {
        serde_json::Value::Array(
            self.pins
                .get(name)
                .into_iter()
                .flatten()
                .map(|(title, id)| serde_json::json!({ "title": title, "id": id }))
                .collect(),
        )
    }

    /// The picks of every field of `names`, as the one `mentions` a save of them all carries.
    #[must_use]
    pub fn pins_of(&self, names: &[&str]) -> serde_json::Value {
        serde_json::Value::Array(
            names
                .iter()
                .filter_map(|name| self.pins.get(*name))
                .flatten()
                .map(|(title, id)| serde_json::json!({ "title": title, "id": id }))
                .collect(),
        )
    }

    /// The most characters field `name` keeps (0 for no limit), as its builder declared.
    pub fn limit(&mut self, name: &str, max_chars: usize) {
        self.limits.insert(name.to_owned(), max_chars);
    }

    /// The shell's committed edit of field `name`, under the limit its builder declared.
    pub fn change(&mut self, name: &str, seq: u64, text: &str) -> Taken {
        let max = self.limits.get(name).copied().unwrap_or(0);
        self.errors.remove(name);
        let taken = self
            .by_name
            .entry(name.to_owned())
            .or_default()
            .change(seq, text, max);
        if taken == Taken::Applied && max > 0 && text.chars().nth(max).is_some() {
            let sentence = fill(&shared::field_cut(Locale::En), &[("n", &max.to_string())]);
            self.refuse(name, &sentence);
        }
        if taken == Taken::Applied && self.mentions.contains(name) {
            self.sheet = trailing_trigger(self.value(name).unwrap_or_default())
                .map(|(trigger, query)| (name.to_owned(), trigger.to_owned(), query));
        }
        taken
    }

    /// The shell emptied field `name` to send it and counted that as `seq`: what is answered next is
    /// newer than any answer to the letters before it.
    pub fn sent(&mut self, name: &str, seq: u64) {
        let field = self.by_name.entry(name.to_owned()).or_default();
        field.seq = field.seq.max(seq);
    }

    /// What is wrong with field `name`, drawn at the field until its value changes.
    pub fn refuse(&mut self, name: &str, sentence: &str) {
        self.errors.insert(name.to_owned(), sentence.to_owned());
    }

    #[must_use]
    pub fn error(&self, name: &str) -> &str {
        self.errors.get(name).map_or("", String::as_str)
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&TextField> {
        self.by_name.get(name)
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut TextField> {
        self.by_name.get_mut(name)
    }

    /// Replaces a field's value and drops its picks. The sequence carries on: a shell takes a value
    /// only when it answers its newest edit, so one counted from zero again would never be shown.
    pub fn reset(&mut self, name: &str, initial: impl Into<String>) {
        self.pins.remove(name);
        self.errors.remove(name);
        self.by_name
            .entry(name.to_owned())
            .or_default()
            .set(initial);
    }

    #[must_use]
    pub fn value(&self, name: &str) -> Option<&str> {
        self.by_name.get(name).map(TextField::value)
    }

    /// Forgets the mentions picked in field `name`.
    pub fn clear_pins(&mut self, name: &str) {
        self.pins.remove(name);
    }

    /// The values of `names`, `""` for one not asked for yet: what an editor compares with what
    /// it loaded to know whether the member changed anything.
    #[must_use]
    pub fn values(&self, names: &[&str]) -> Vec<String> {
        names
            .iter()
            .map(|name| self.value(name).unwrap_or("").to_owned())
            .collect()
    }

    pub fn clear(&mut self) {
        self.by_name.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rising_seq_is_taken_and_a_value_change_raises_rev() {
        let mut field = TextField::new("");
        assert_eq!(field.change(1, "a", 0), Taken::Applied);
        assert_eq!((field.value(), field.rev(), field.seq()), ("a", 1, 1));
        assert_eq!(field.change(2, "ab", 0), Taken::Applied);
        assert_eq!((field.value(), field.rev(), field.seq()), ("ab", 2, 2));
    }

    #[test]
    fn a_seq_at_or_below_the_last_is_stale_and_changes_nothing() {
        let mut field = TextField::new("");
        field.change(5, "five", 0);
        assert_eq!(field.change(5, "again", 0), Taken::Stale);
        assert_eq!(field.change(3, "older", 0), Taken::Stale);
        assert_eq!((field.value(), field.rev(), field.seq()), ("five", 1, 5));
    }

    #[test]
    fn the_same_value_under_a_new_seq_keeps_rev() {
        let mut field = TextField::new("x");
        assert_eq!(field.change(1, "x", 0), Taken::Applied);
        assert_eq!((field.rev(), field.seq()), (0, 1));
    }

    #[test]
    fn text_past_the_limit_is_cut_so_the_answer_differs_from_the_send() {
        let mut field = TextField::new("");
        field.change(1, "abcdef", 3);
        assert_eq!(field.value(), "abc");
        assert_eq!(field.rev(), 1);
    }

    #[test]
    fn a_field_cuts_to_the_limit_its_builder_declared() {
        let mut fields = Fields::default();
        fields.limit("title", 3);
        assert_eq!(fields.change("title", 1, "abcdef"), Taken::Applied);
        assert_eq!(fields.value("title"), Some("abc"));
        assert_eq!(
            fields.error("title"),
            "Cut to 3 characters, the most this holds."
        );
        assert_eq!(fields.change("title", 1, "again"), Taken::Stale);
    }

    #[test]
    fn a_change_of_rusts_own_raises_rev_once() {
        let mut field = TextField::new("tomorrow");
        assert!(field.set(""));
        assert!(!field.set(""));
        assert_eq!((field.value(), field.rev()), ("", 1));
    }

    #[test]
    fn a_field_keeps_its_value_across_asks() {
        let mut fields = Fields::default();
        fields.get_or("title", "first");
        fields.change("title", 1, "typed");
        assert_eq!(fields.get_or("title", "first").value(), "typed");
    }

    #[test]
    fn debug_output_redacts_typed_field_contents() {
        let mut fields = Fields::default();
        fields.change("password", 1, "synthetic-private-value");
        let debug = format!("{fields:?}");
        assert!(!debug.contains("synthetic-private-value"));
        assert!(debug.contains("[redacted]"));
    }

    #[test]
    fn reset_replaces_the_value_and_answers_the_newest_edit() {
        let mut fields = Fields::default();
        fields.change("value", 7, "synthetic-private-value");
        fields.reset("value", "");
        assert_eq!(fields.value("value"), Some(""));
        assert_eq!(fields.get("value").map(TextField::seq), Some(7));
        assert_eq!(fields.change("value", 7, "late"), Taken::Stale);
        assert_eq!(fields.change("value", 8, "new value"), Taken::Applied);
        assert_eq!(fields.value("value"), Some("new value"));
    }

    #[test]
    fn values_name_each_field_and_an_unasked_one_is_empty() {
        let mut fields = Fields::default();
        fields.get_or("title", "Planning");
        assert_eq!(fields.values(&["title", "notes"]), ["Planning", ""]);
    }

    #[test]
    fn a_trigger_at_the_end_opens_the_sheet_and_a_pick_pins_it() {
        assert_eq!(trailing_trigger("ask @Li"), Some(("@", "Li".to_owned())));
        assert_eq!(
            trailing_trigger("see [[Lis"),
            Some(("[[", "Lis".to_owned()))
        );
        assert_eq!(trailing_trigger("mail ana@example.com"), None);
        assert_eq!(trailing_trigger("done [[Plan]]"), None);
        let mut fields = Fields::default();
        fields.takes_mentions("notes");
        fields.change("notes", 1, "ask @Li");
        assert_eq!(fields.mention_sheet("notes"), Some(("@", "Li")));
        assert!(fields.pick_mention("notes", "abc", "Lia Moreno"));
        assert_eq!(fields.value("notes"), Some("ask [[Lia Moreno]]"));
        assert_eq!(
            fields.pins("notes"),
            serde_json::json!([{ "title": "Lia Moreno", "id": "abc" }])
        );
        assert_eq!(fields.mention_sheet("notes"), None);
    }
}
