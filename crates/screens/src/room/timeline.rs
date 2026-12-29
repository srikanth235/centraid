//! A note's and a document's History: one row for each editing session, worded by what it
//! changed, and one page for each version. The versions are the vault's own (one for each
//! editing session, never for each autosave); every figure here is derived from the vault's
//! versions at most [`SHOWN`] deep.

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::{docs, notes};
use centraid_domain::read::Args;
use serde_json::{Value, json};

use super::blocks;
use super::door::Door;
use super::export;
use super::frame::room;
use super::screen::{Build, Event, Input, Nav, Outcome, RoomScreen, Status};
use super::selector::{Act, Handler, Sel};
use super::versions::read_versions;
use crate::kit::civil;
use crate::kit::rich_text;
use crate::kit::text_diff::{self, Op};
use crate::strings::{Locale, docs as doc_words, fill, notes as words, shared};

const EN: Locale = Locale::En;

/// The most versions a History page lists.
const SHOWN: usize = 50;
/// The most changes one row names before it says how many more.
const PHRASES: usize = 2;
/// The most characters of a line a summary quotes.
const QUOTE_CHARS: usize = 40;
/// The most removed-by-added line pairs one run of changed lines compares for likeness.
const PAIRED: usize = 10_000;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Note,
    Doc,
}

impl Kind {
    fn restore(self) -> &'static str {
        match self {
            Self::Note => "note.restore_version",
            Self::Doc => "document.restore_version",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    Current,
    Seq(i64),
}

pub(super) fn resolve(
    kind: Kind,
    prefix: &str,
    rest: &str,
    parent_title: &str,
) -> Option<Box<dyn RoomScreen>> {
    if let Some(id) = rest.strip_suffix("/versions") {
        return Some(Box::new(HistoryPage {
            kind,
            key: format!("{prefix}/{id}/versions"),
            id: id.to_owned(),
            parent_title: parent_title.to_owned(),
        }));
    }
    let (id, tail) = rest.split_once("/versions/")?;
    let which = if tail == "current" {
        Which::Current
    } else {
        Which::Seq(tail.parse().ok()?)
    };
    Some(Box::new(VersionPage {
        kind,
        list_key: format!("{prefix}/{id}/versions"),
        id: id.to_owned(),
        which,
        text: String::new(),
    }))
}

/// One state of the item: the live one, or one the vault kept.
struct Entry {
    seq: Option<i64>,
    ended: String,
    title: String,
    body: String,
    blob: Option<String>,
    size: Option<i64>,
    media_type: String,
}

struct Loaded {
    entries: Vec<Entry>,
    shown: usize,
}

fn load(b: &mut Build<'_>, kind: Kind, id: &str) -> Result<Loaded, String> {
    let (versions, created) = read_versions(b, id)?;
    let args = Args::new().text("id", id);
    let current = match kind {
        Kind::Note => {
            let note = b
                .run(&notes::BY_ID, &args)
                .map_err(|error| error.0)?
                .rows
                .into_iter()
                .next()
                .ok_or_else(|| shared::read_failed(EN))?;
            Entry {
                seq: None,
                ended: note.updated_at,
                title: note.title,
                body: note.body,
                blob: None,
                size: None,
                media_type: String::new(),
            }
        }
        Kind::Doc => {
            let doc = b
                .run(&docs::BY_ID, &args)
                .map_err(|error| error.0)?
                .rows
                .into_iter()
                .next()
                .ok_or_else(|| shared::read_failed(EN))?;
            Entry {
                seq: None,
                ended: doc.updated_at,
                title: doc.title,
                body: String::new(),
                blob: Some(doc.blob),
                size: Some(doc.size),
                media_type: doc.media_type,
            }
        }
    };
    let mut entries = vec![current];
    for (at, version) in versions.iter().enumerate() {
        let state: Value = serde_json::from_str(&version.state).unwrap_or_default();
        let ended = versions
            .get(at + 1)
            .map(|older| older.touched_at.clone().unwrap_or_else(|| older.at.clone()))
            .or_else(|| created.clone())
            .unwrap_or_else(|| version.at.clone());
        let body = (0..=at)
            .rev()
            .find_map(|newer| versions[newer].body.clone())
            .unwrap_or_else(|| entries[0].body.clone());
        entries.push(Entry {
            seq: Some(version.seq),
            ended,
            title: state
                .pointer("/entity/title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            body: if kind == Kind::Note {
                body
            } else {
                String::new()
            },
            blob: version.blob.clone(),
            size: version.blob_size,
            media_type: entries[0].media_type.clone(),
        });
    }
    let shown = if versions.len() > SHOWN {
        entries.len() - 1
    } else {
        entries.len()
    };
    Ok(Loaded { entries, shown })
}

pub(super) fn clock(door: &dyn Door, instant: &str) -> String {
    let local = door
        .wall_time(instant)
        .unwrap_or_else(|| instant.to_owned());
    door.clock_at(&local)
}

pub(super) fn day_heading(door: &dyn Door, instant: &str) -> String {
    civil::heading(EN, &door.local_day(instant), &door.today())
}

fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|first| first.to_lowercase().chain(chars).collect())
        .unwrap_or_default()
}

fn quote(text: &str) -> String {
    let text = text.trim();
    if text.chars().count() > QUOTE_CHARS {
        let cut: String = text.chars().take(QUOTE_CHARS).collect();
        format!("{}…", cut.trim_end())
    } else {
        text.to_owned()
    }
}

fn joined(mut phrases: Vec<String>) -> String {
    if phrases.is_empty() {
        return words::history_edited(EN);
    }
    let more = phrases.len().saturating_sub(PHRASES);
    phrases.truncate(PHRASES);
    let line = phrases
        .iter()
        .enumerate()
        .map(|(at, phrase)| {
            if at == 0 {
                phrase.clone()
            } else {
                lower_first(phrase)
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    if more == 0 {
        line
    } else {
        fill(&words::history_more(EN, more as u64), &[("summary", &line)])
    }
}

fn is_number(token: &str) -> bool {
    let token = token.trim();
    !token.is_empty() && token.chars().all(|ch| ch.is_ascii_digit())
}

fn names_a_month(text: &str) -> bool {
    let lower = text.to_lowercase();
    (1..=12).any(|month| lower.contains(&civil::month_name(EN, month).to_lowercase()))
}

/// Whether two lines are one line edited: at least half of the longer one's words are shared.
fn alike(old: &str, new: &str) -> bool {
    let kept = text_diff::words(old, new)
        .iter()
        .filter(|op| matches!(op, Op::Same(_)))
        .count();
    let longest = text_diff::tokens(old)
        .len()
        .max(text_diff::tokens(new).len());
    longest > 0 && kept * 2 >= longest
}

fn only_numbers_changed(old: &str, new: &str) -> bool {
    let mut changed = false;
    for op in text_diff::words(old, new) {
        match op {
            Op::Same(_) => {}
            Op::Added(token) | Op::Removed(token) => {
                if !is_number(token) {
                    return false;
                }
                changed = true;
            }
        }
    }
    changed
}

/// The lines of the old and new text, in runs: the removed and the added lines between two
/// stretches both versions share.
type Lines<'a> = Vec<&'a rich_text::Line>;

/// Two bodies compared line by line, each reading its lines in step with what the comparison says.
fn compared<'a>(
    old: &'a [rich_text::Line],
    new: &'a [rich_text::Line],
) -> Vec<Op<&'a rich_text::Line>> {
    let (was, is) = (rich_text::source(old), rich_text::source(new));
    let (mut old, mut new) = (old.iter(), new.iter());
    text_diff::lines(&was, &is)
        .into_iter()
        .filter_map(|op| {
            Some(match op {
                Op::Same(_) => {
                    old.next();
                    Op::Same(new.next()?)
                }
                Op::Removed(_) => Op::Removed(old.next()?),
                Op::Added(_) => Op::Added(new.next()?),
            })
        })
        .collect()
}

fn runs<'a>(old: &'a [rich_text::Line], new: &'a [rich_text::Line]) -> Vec<(Lines<'a>, Lines<'a>)> {
    let mut out = Vec::new();
    let (mut removed, mut added) = (Lines::new(), Lines::new());
    for op in compared(old, new) {
        match op {
            Op::Same(_) => {
                if !removed.is_empty() || !added.is_empty() {
                    out.push((std::mem::take(&mut removed), std::mem::take(&mut added)));
                }
            }
            Op::Removed(line) => removed.push(line),
            Op::Added(line) => added.push(line),
        }
    }
    if !removed.is_empty() || !added.is_empty() {
        out.push((removed, added));
    }
    out
}

enum Pairing {
    Ticked(String),
    Unticked(String),
    Restyled,
    Reworded,
}

/// Which removed line each added line of a run replaces, if any: a line with the same words
/// first (a tick, a restyle), then a line that is one line edited.
fn pair(old: &[&rich_text::Line], new: &[&rich_text::Line]) -> Vec<Option<(usize, Pairing)>> {
    let mut taken = vec![false; old.len()];
    let mut out: Vec<Option<(usize, Pairing)>> = (0..new.len()).map(|_| None).collect();
    for (at, line) in new.iter().enumerate() {
        let words = line.words();
        if words.trim().is_empty() {
            continue;
        }
        let Some(found) = old
            .iter()
            .enumerate()
            .find(|(from, other)| !taken[*from] && other.words() == words)
        else {
            continue;
        };
        taken[found.0] = true;
        let how = match (&found.1.kind, &line.kind) {
            (rich_text::LineKind::Check(false), rich_text::LineKind::Check(true)) => {
                Pairing::Ticked(words)
            }
            (rich_text::LineKind::Check(true), rich_text::LineKind::Check(false)) => {
                Pairing::Unticked(words)
            }
            _ => Pairing::Restyled,
        };
        out[at] = Some((found.0, how));
    }
    if old.len() * new.len() <= PAIRED {
        for (at, line) in new.iter().enumerate() {
            let words = line.words();
            if out[at].is_some() || words.trim().is_empty() {
                continue;
            }
            if let Some(from) = old.iter().enumerate().position(|(from, other)| {
                !taken[from] && !other.words().trim().is_empty() && alike(&other.words(), &words)
            }) {
                taken[from] = true;
                out[at] = Some((from, Pairing::Reworded));
            }
        }
    }
    out
}

fn note_phrases(newer: &Entry, older: &Entry) -> Vec<String> {
    let mut phrases = Vec::new();
    let (was, now) = (older.title.trim(), newer.title.trim());
    if !was.is_empty() && !now.is_empty() && was != now {
        phrases.push(fill(&words::history_renamed(EN), &[("title", &quote(was))]));
    }
    let flat = |body: &str| rich_text::flat(&rich_text::parse(body));
    for (removed, added) in runs(&flat(&older.body), &flat(&newer.body)) {
        let pairs = pair(&removed, &added);
        let mut used = vec![false; removed.len()];
        for (line, paired) in added.iter().zip(&pairs) {
            let text = line.words();
            if text.trim().is_empty() {
                continue;
            }
            let phrase = match paired {
                Some((from, how)) => {
                    used[*from] = true;
                    match how {
                        Pairing::Ticked(text) => {
                            fill(&words::history_ticked(EN), &[("text", &quote(text))])
                        }
                        Pairing::Unticked(text) => {
                            fill(&words::history_unticked(EN), &[("text", &quote(text))])
                        }
                        Pairing::Restyled => continue,
                        Pairing::Reworded => {
                            let before = removed[*from].words();
                            if names_a_month(&text) && only_numbers_changed(&before, &text) {
                                words::history_changed_dates(EN)
                            } else {
                                fill(&words::history_changed(EN), &[("text", &quote(&text))])
                            }
                        }
                    }
                }
                None => fill(&words::history_added(EN), &[("text", &quote(&text))]),
            };
            if !phrases.contains(&phrase) {
                phrases.push(phrase);
            }
        }
        for (at, line) in removed.iter().enumerate() {
            let text = line.words();
            if !used[at] && !text.trim().is_empty() {
                phrases.push(fill(
                    &words::history_removed(EN),
                    &[("text", &quote(&text))],
                ));
            }
        }
    }
    phrases
}

fn note_summary(newer: &Entry, older: Option<&Entry>) -> String {
    match older {
        None => words::history_started(EN),
        Some(older) => joined(note_phrases(newer, older)),
    }
}

fn size_words(size: Option<i64>) -> Option<String> {
    super::docs::said_size(size.unwrap_or_default())
}

fn doc_summary(newer: &Entry, older: Option<&Entry>) -> String {
    let Some(older) = older else {
        return size_words(newer.size).map_or_else(
            || doc_words::history_added(EN),
            |size| fill(&doc_words::history_added_size(EN), &[("size", &size)]),
        );
    };
    if newer.blob != older.blob {
        return match (size_words(older.size), size_words(newer.size)) {
            (Some(from), Some(to)) => fill(
                &doc_words::history_replaced_sizes(EN),
                &[("from", &from), ("to", &to)],
            ),
            _ => doc_words::history_replaced(EN),
        };
    }
    if newer.title.trim() != older.title.trim() && !older.title.trim().is_empty() {
        let was = super::doc_kind::name_of(&older.title);
        let ending_only = was == super::doc_kind::name_of(&newer.title);
        let was = if ending_only { &older.title } else { was };
        return fill(&doc_words::history_renamed(EN), &[("title", &quote(was))]);
    }
    doc_words::history_edited(EN)
}

fn summary(kind: Kind, loaded: &Loaded, at: usize) -> String {
    let (newer, older) = (&loaded.entries[at], loaded.entries.get(at + 1));
    match kind {
        Kind::Note => note_summary(newer, older),
        Kind::Doc => doc_summary(newer, older),
    }
}

struct HistoryPage {
    kind: Kind,
    key: String,
    id: String,
    parent_title: String,
}

impl RoomScreen for HistoryPage {
    fn key(&self) -> String {
        self.key.clone()
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let fallback = if self.kind == Kind::Note {
            b.run(&notes::BY_ID, &Args::new().text("id", &self.id))
                .ok()
                .and_then(|answer| answer.rows.into_iter().next())
                .map_or_else(|| self.parent_title.clone(), |note| note.title)
        } else {
            self.parent_title.clone()
        };
        let back_label = if self.kind == Kind::Note {
            fallback
        } else {
            b.parent_or(&fallback)
        };
        let loaded = match load(b, self.kind, &self.id) {
            Ok(loaded) => loaded,
            Err(error) => {
                return room(wire::RoomKind::PushedPage, &self.key)
                    .title(&shared::history_title(EN))
                    .back(&mut b.sel, &back_label)
                    .failed(&mut b.sel, &error, &shared::kit_retry(EN))
                    .build();
            }
        };
        if self.kind == Kind::Doc && loaded.entries.iter().all(|entry| entry.seq.is_none()) {
            return room(wire::RoomKind::PushedPage, &self.key)
                .title(&shared::versions_title(EN))
                .back(&mut b.sel, &back_label)
                .ready(vec![blocks::empty(
                    super::blocks::glyph("History", ""),
                    &shared::empty_versions_body(EN),
                    None,
                )])
                .build();
        }
        let mut groups: Vec<(String, Vec<wire::RoomBlock>)> = Vec::new();
        let mut dates = Vec::new();
        for at in 0..loaded.shown {
            let entry = &loaded.entries[at];
            let heading = day_heading(b.door, &entry.ended);
            let tail = entry
                .seq
                .map_or_else(|| "current".to_owned(), |seq| seq.to_string());
            let mut row = blocks::row(
                &mut b.sel,
                &format!("version/{tail}"),
                &summary(self.kind, &loaded, at),
                Handler::Open(format!("{}/{tail}", self.key)),
            )
            .trailing(&clock(b.door, &entry.ended), wire::RoomTone::Neutral)
            .chevron();
            if entry.seq.is_none() {
                row = row.meta(&shared::history_current(EN));
            }
            let row = row.into_block();
            match groups.last_mut() {
                Some((day, rows)) if *day == heading => rows.push(row),
                _ => {
                    dates.push(entry.ended.clone());
                    groups.push((heading, vec![row]));
                }
            }
        }
        if !dates.is_empty() {
            b.day_clock(move |door, room| {
                if let Some(wire::room::State::Ready(ready)) = &mut room.state {
                    for (block, at) in ready.blocks.iter_mut().zip(&dates) {
                        if let Some(wire::room_block::Kind::Section(section)) = &mut block.kind {
                            section.heading = day_heading(door, at);
                        }
                    }
                }
            });
        }
        let content: Vec<wire::RoomBlock> = groups
            .into_iter()
            .enumerate()
            .map(|(at, (heading, rows))| {
                blocks::section(&mut b.sel, &format!("section/day/{at}"), &heading)
                    .style(wire::RoomSectionStyle::Eyebrow)
                    .blocks(rows)
                    .into_block()
            })
            .collect();
        let subtitle = match self.kind {
            Kind::Note => words::history_subtitle(EN),
            Kind::Doc => doc_words::history_subtitle(EN),
        };
        room(wire::RoomKind::PushedPage, &self.key)
            .title(&shared::history_title(EN))
            .subtitle(&subtitle)
            .back(&mut b.sel, &back_label)
            .ready(content)
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, _: &str, _: &Input) -> Outcome {
        Outcome::default()
    }
}

struct VersionPage {
    kind: Kind,
    list_key: String,
    id: String,
    which: Which,
    text: String,
}

fn marked(kind: wire::RoomRichSpanKind, text: &str) -> wire::RoomRichSpan {
    rich_text::plain_span(kind, text)
}

fn legend() -> wire::RoomRichLine {
    use wire::RoomRichSpanKind as Span;
    rich_text::still_line(
        &rich_text::parse_one("legend"),
        vec![
            marked(Span::Text, &format!("{}  ", words::version_legend(EN))),
            marked(Span::Added, &words::version_mark_added(EN)),
            marked(Span::Text, "  "),
            marked(Span::Removed, &words::version_mark_removed(EN)),
        ],
    )
}

/// Text as it was written, its links and checks drawn and none of them live.
pub(super) fn still_text(body: &str) -> wire::RoomBlock {
    blocks::rich_prose(body, still_lines(body, &rich_text::parse(body)))
}

fn still_lines(body: &str, lines: &[rich_text::Line]) -> Vec<wire::RoomRichLine> {
    rich_text::wire_lines(&mut Sel::default(), body, lines, &mut rich_text::Still)
}

fn whole(line: &rich_text::Line, kind: wire::RoomRichSpanKind) -> Option<wire::RoomRichLine> {
    let text = line.words();
    (!text.trim().is_empty()).then(|| rich_text::still_line(line, vec![marked(kind, &text)]))
}

fn worded(old: &str, new: &str) -> Vec<wire::RoomRichSpan> {
    use wire::RoomRichSpanKind as Span;
    text_diff::words(old, new)
        .into_iter()
        .map(|op| match op {
            Op::Same(token) => marked(Span::Text, token),
            Op::Added(token) => marked(Span::Added, token),
            Op::Removed(token) => marked(Span::Removed, token),
        })
        .collect()
}

/// The note as it was, its changes against the version before marked in the words.
fn marked_lines(entry: &Entry, older: Option<&Entry>) -> Vec<wire::RoomRichLine> {
    use wire::RoomRichSpanKind as Span;
    let mut out = Vec::new();
    let title = entry.title.trim();
    if !title.is_empty() {
        let heading = rich_text::parse_one("# x");
        let was = older.map(|older| older.title.trim()).unwrap_or_default();
        let spans = if !was.is_empty() && was != title {
            worded(was, title)
        } else {
            vec![marked(Span::Text, title)]
        };
        out.push(rich_text::still_line(&heading, spans));
    }
    let Some(older) = older else {
        out.extend(still_lines(&entry.body, &rich_text::parse(&entry.body)));
        return out;
    };
    let now = rich_text::parse(&entry.body);
    let (old, new) = (
        rich_text::flat(&rich_text::parse(&older.body)),
        rich_text::flat(&now),
    );
    let ops = compared(&old, &new);
    let mut at = 0;
    while at < ops.len() {
        if let Op::Same(line) = ops[at] {
            let block = now
                .binary_search_by_key(&line.index, |line| line.index)
                .ok()
                .and_then(|found| now.get(found))
                .filter(|block| block.is_block());
            let whole = block.and_then(|block| {
                let from = new.partition_point(|each| each.index < block.index);
                let count = new[from..].partition_point(|each| each.index == block.index);
                let mut kept = ops[at..].iter().take(count);
                (std::ptr::eq(line, &new[from]) && kept.all(|op| matches!(op, Op::Same(_))))
                    .then_some((block, count))
            });
            let (shown, count) = whole.unwrap_or((line, 1));
            out.extend(still_lines(&entry.body, std::slice::from_ref(shown)));
            at += count;
            continue;
        }
        let end = ops[at..]
            .iter()
            .position(|op| matches!(op, Op::Same(_)))
            .map_or(ops.len(), |len| at + len);
        let side = |removed: bool| -> Lines<'_> {
            ops[at..end]
                .iter()
                .filter_map(|op| match op {
                    Op::Removed(line) if removed => Some(*line),
                    Op::Added(line) if !removed => Some(*line),
                    _ => None,
                })
                .collect()
        };
        out.extend(marked_run(&side(true), &side(false)));
        at = end;
    }
    out
}

fn marked_run(removed: &[&rich_text::Line], added: &[&rich_text::Line]) -> Vec<wire::RoomRichLine> {
    use wire::RoomRichSpanKind as Span;
    let pairs = pair(removed, added);
    let mut out = Vec::new();
    let mut next = 0;
    for (new, paired) in added.iter().zip(&pairs) {
        match paired {
            Some((from, Pairing::Reworded)) if *from >= next => {
                for skipped in &removed[next..*from] {
                    out.extend(whole(skipped, Span::Removed));
                }
                next = from + 1;
                let old = removed[*from].words();
                out.push(rich_text::still_line(new, worded(&old, &new.words())));
            }
            _ => {
                if new.words().trim().is_empty() {
                    out.push(rich_text::still_line(new, Vec::new()));
                } else {
                    out.extend(whole(new, Span::Added));
                }
            }
        }
    }
    for line in &removed[next..] {
        out.extend(whole(line, Span::Removed));
    }
    out
}

fn note_text(entry: &Entry) -> String {
    let title = entry.title.trim();
    let body = rich_text::without_pictures(&entry.body);
    if title.is_empty() {
        body
    } else {
        format!("{title}\n\n{body}")
    }
}

impl RoomScreen for VersionPage {
    fn key(&self) -> String {
        match self.which {
            Which::Current => format!("{}/current", self.list_key),
            Which::Seq(seq) => format!("{}/{seq}", self.list_key),
        }
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        let found = load(b, self.kind, &self.id).and_then(|loaded| {
            let at = loaded
                .entries
                .iter()
                .position(|entry| match self.which {
                    Which::Current => entry.seq.is_none(),
                    Which::Seq(seq) => entry.seq == Some(seq),
                })
                .ok_or_else(|| shared::read_failed(EN))?;
            Ok((loaded, at))
        });
        let (loaded, at) = match found {
            Ok(found) => found,
            Err(error) => {
                return room(wire::RoomKind::PushedPage, &self.key())
                    .title(&shared::history_title(EN))
                    .back_from(b, &shared::history_title(EN))
                    .failed(&mut b.sel, &error, &shared::kit_retry(EN))
                    .build();
            }
        };
        let entry = &loaded.entries[at];
        let older = loaded.entries.get(at + 1);
        self.text = note_text(entry);
        let mut content = Vec::new();
        match self.kind {
            Kind::Note => {
                let words = blocks::rich_prose(&note_text(entry), marked_lines(entry, older));
                let legend = older.map(|_| blocks::small_rich_prose(vec![legend()]));
                for (id, held) in [("section/legend", legend), ("section/words", Some(words))] {
                    let Some(held) = held else { continue };
                    content.push(
                        blocks::section(&mut b.sel, id, "")
                            .style(wire::RoomSectionStyle::Card)
                            .block(held)
                            .into_block(),
                    );
                }
            }
            Kind::Doc => {
                let newer = at.checked_sub(1).map(|newer| &loaded.entries[newer]);
                content.push(
                    blocks::section(&mut b.sel, "section/version-note", "")
                        .style(wire::RoomSectionStyle::Card)
                        .block(blocks::prose(&doc_words::version_note(EN)))
                        .into_block(),
                );
                let kind = super::doc_kind::kind_of(&entry.media_type, &entry.title);
                let drawn = (kind.drawn_whole() || entry.media_type.starts_with("text/"))
                    && entry
                        .size
                        .is_some_and(|size| size <= super::docs::PREVIEW_MAX_BYTES);
                let blob = entry.blob.clone().filter(|_| drawn).unwrap_or_default();
                let thumb = wire::RoomThumb {
                    r#ref: String::new(),
                    alt: super::doc_kind::name_of(&entry.title).to_owned(),
                    hue_key: "docs".to_owned(),
                    media_type: if blob.is_empty() {
                        String::new()
                    } else {
                        entry.media_type.clone()
                    },
                    content_hash: blob,
                    text: String::new(),
                };
                let mut card = blocks::media(
                    &mut b.sel,
                    "version/file",
                    wire::RoomMediaKind::File,
                    thumb,
                    Handler::Tag("file".to_owned()),
                );
                super::doc_kind::name_of(&entry.title).clone_into(&mut card.caption);
                let mut file = blocks::section(&mut b.sel, "section/version-file", "")
                    .style(wire::RoomSectionStyle::Card)
                    .block(blocks::media_block(card));
                if let Some(size) = size_words(entry.size) {
                    file = file.block(blocks::footer(&size));
                }
                if let Some(newer) = newer.filter(|newer| newer.blob != entry.blob) {
                    let day = super::said::day_in_line(EN, b.door, &newer.ended);
                    let line = match size_words(newer.size) {
                        Some(next) => fill(
                            &doc_words::version_replaced_by(EN),
                            &[("next", &next), ("day", &day)],
                        ),
                        None => fill(&doc_words::version_replaced_on(EN), &[("day", &day)]),
                    };
                    file = file.block(blocks::footer(&line));
                }
                content.push(file.into_block());
            }
        }
        let mut foot = Vec::new();
        if entry.seq.is_some() {
            foot.push(blocks::footer(&shared::history_restore_line(EN)));
        }
        let mut pills = Vec::new();
        if self.kind == Kind::Note {
            pills.push(blocks::action(
                &mut b.sel,
                "version/copy",
                &words::version_copy(EN),
                "",
                Handler::Tag("copy".to_owned()),
            ));
        }
        if entry.seq.is_some() {
            let mut restore = blocks::action(
                &mut b.sel,
                "version/restore",
                &shared::restore_version(EN),
                "",
                Handler::Tag("restore".to_owned()),
            );
            restore.primary = true;
            pills.push(restore);
        }
        if !pills.is_empty() {
            foot.push(blocks::action_pills(pills));
            content.push(
                blocks::section(&mut b.sel, "section/version-foot", "")
                    .pinned()
                    .ruled()
                    .blocks(foot)
                    .into_block(),
            );
        }
        let at = entry.ended.clone();
        b.day_clock(move |door, room| {
            if let Some(header) = &mut room.header {
                header.title = super::said::titled(EN, door, &at);
            }
        });
        room(wire::RoomKind::PushedPage, &self.key())
            .title(&super::said::titled(EN, b.door, &entry.ended))
            .back_from(b, &shared::history_title(EN))
            .ready(content)
            .build()
    }

    fn on(&mut self, e: &mut Event<'_>, tag: &str, _: &Input) -> Outcome {
        match (tag, self.which) {
            ("copy", _) => export::copy(&self.text, &words::version_copied(EN)),
            ("restore", Which::Seq(seq)) => {
                let act = Act::new(self.kind.restore(), json!({ "id": self.id, "seq": seq }));
                match e.door.act(&act) {
                    Ok(done) => Outcome {
                        nav: Nav::Pop,
                        status: Some(Status {
                            sentence: shared::version_restored(EN),
                            undo: done.undo,
                            refused: false,
                            seq: 0,
                        }),
                        ..Outcome::default()
                    },
                    Err(refused) => Outcome::refuse(&refused.0),
                }
            }
            _ => Outcome::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(title: &str, body: &str) -> Entry {
        Entry {
            seq: None,
            ended: String::new(),
            title: title.to_owned(),
            body: body.to_owned(),
            blob: None,
            size: None,
            media_type: String::new(),
        }
    }

    fn doc(title: &str, blob: &str, size: i64) -> Entry {
        Entry {
            blob: Some(blob.to_owned()),
            size: Some(size),
            ..note(title, "")
        }
    }

    #[test]
    fn a_ticked_line_is_worded_as_ticked() {
        let before = note("Trip", "- [ ] Book the flights\n- [ ] Book the flat");
        let after = note("Trip", "- [x] Book the flights\n- [ ] Book the flat");
        assert_eq!(
            note_summary(&after, Some(&before)),
            "Ticked “Book the flights”"
        );
        assert_eq!(
            note_summary(&before, Some(&after)),
            "Unticked “Book the flights”"
        );
    }

    #[test]
    fn an_added_line_is_worded_as_added_and_a_removed_one_as_removed() {
        let before = note("Trip", "- [ ] Book the flights");
        let after = note(
            "Trip",
            "- [ ] Book the flights\n- [ ] Ask Ana Díaz to water the plants",
        );
        assert_eq!(
            note_summary(&after, Some(&before)),
            "Added “Ask Ana Díaz to water the plants”"
        );
        assert_eq!(
            note_summary(&before, Some(&after)),
            "Removed “Ask Ana Díaz to water the plants”"
        );
    }

    #[test]
    fn a_new_title_is_worded_as_renamed_from_the_old_one() {
        let before = note("Trip plan", "Lisbon");
        let after = note("Lisbon trip", "Lisbon");
        assert_eq!(
            note_summary(&after, Some(&before)),
            "Renamed from “Trip plan”"
        );
    }

    #[test]
    fn changed_dates_and_an_added_line_share_one_row() {
        let before = note("Trip", "Out on 11 December, back on the 18th.");
        let after = note(
            "Trip",
            "Out on 12 December, back on the 18th.\n- [ ] Print the boarding passes",
        );
        assert_eq!(
            note_summary(&after, Some(&before)),
            "Changed the dates, added “Print the boarding passes”"
        );
    }

    #[test]
    fn a_reworded_line_quotes_the_new_words_and_the_first_version_says_it_started() {
        let before = note("Trip", "Flat is up the hill");
        let after = note("Trip", "Flat is up the Alfama hill");
        assert_eq!(
            note_summary(&after, Some(&before)),
            "Changed “Flat is up the Alfama hill”"
        );
        assert_eq!(note_summary(&before, None), "Started the note");
        assert_eq!(note_summary(&before, Some(&before)), "Edited the note");
    }

    #[test]
    fn a_row_names_at_most_two_changes_and_counts_the_rest() {
        let before = note("Trip", "");
        let after = note("Trip", "one\ntwo\nthree\nfour");
        assert_eq!(
            note_summary(&after, Some(&before)),
            "Added “one”, added “two” and 2 more"
        );
    }

    #[test]
    fn a_documents_rows_say_what_happened_to_the_file() {
        let first = doc("Passport.pdf", "a", 1_900_000);
        let renamed = doc("Passport scan.pdf", "a", 1_900_000);
        let replaced = doc("Passport scan.pdf", "b", 2_100_000);
        assert_eq!(doc_summary(&first, None), "Added the file · 1.9 MB");
        assert_eq!(
            doc_summary(&renamed, Some(&first)),
            "Renamed from “Passport”"
        );
        assert_eq!(
            doc_summary(
                &doc("Trip.md", "a", 2_000),
                Some(&doc("Trip.txt", "a", 2_000))
            ),
            "Renamed from “Trip.txt”"
        );
        assert_eq!(
            doc_summary(&replaced, Some(&renamed)),
            "Replaced the file · 1.9 MB → 2.1 MB"
        );
    }

    #[test]
    fn the_marked_version_shows_added_and_removed_words_in_place() {
        let before = note("Trip", "Out on 11 December\nTomás is meeting us");
        let after = note("Trip", "Out on 12 December\nBook the flat");
        let lines = marked_lines(&after, Some(&before));
        let kinds: Vec<(i32, String)> = lines
            .iter()
            .flat_map(|line| line.spans.iter().map(|span| (span.kind, span.text.clone())))
            .collect();
        let removed = wire::RoomRichSpanKind::Removed as i32;
        let added = wire::RoomRichSpanKind::Added as i32;
        assert!(kinds.contains(&(removed, "11 ".to_owned())), "{kinds:?}");
        assert!(kinds.contains(&(added, "12 ".to_owned())), "{kinds:?}");
        assert!(
            kinds.contains(&(removed, "Tomás is meeting us".to_owned())),
            "{kinds:?}"
        );
        assert!(
            kinds.contains(&(added, "Book the flat".to_owned())),
            "{kinds:?}"
        );
    }
}
