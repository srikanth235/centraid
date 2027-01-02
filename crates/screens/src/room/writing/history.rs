//! What changed while a text was written, to take back and to bring back.

use std::collections::VecDeque;
use std::ops::Range;

const MOST_STEPS: usize = 500;
const MOST_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Title,
    Body,
}

/// What an edit took out of a text at `at`, and what it put there.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Piece {
    at: usize,
    out: String,
    put: String,
}

impl Piece {
    /// The change that leaves the caret at `caret`, or no change.
    fn between(was: &str, now: &str, caret: usize) -> Option<Self> {
        if was == now {
            return None;
        }
        let most = was.len().min(now.len() - caret.min(now.len()));
        let mut kept = same(was.bytes().rev(), now.bytes().rev(), most);
        while !was.is_char_boundary(was.len() - kept) || !now.is_char_boundary(now.len() - kept) {
            kept -= 1;
        }
        let most = was.len().min(now.len()) - kept;
        let mut at = same(was.bytes(), now.bytes(), most);
        while !was.is_char_boundary(at) || !now.is_char_boundary(at) {
            at -= 1;
        }
        Some(Self {
            at,
            out: was[at..was.len() - kept].to_owned(),
            put: now[at..now.len() - kept].to_owned(),
        })
    }

    fn taken(&self) -> Range<usize> {
        self.at..self.at + self.out.len()
    }

    fn placed(&self) -> Range<usize> {
        self.at..self.at + self.put.len()
    }

    fn turned(self) -> Self {
        Self {
            at: self.at,
            out: self.put,
            put: self.out,
        }
    }

    fn fits(&self, text: &str) -> bool {
        text.get(self.taken()) == Some(self.out.as_str())
    }

    /// `next` follows this and touches what it put in: the two as one.
    fn join(&mut self, next: &Self) {
        let (placed, taken) = (self.placed(), next.taken());
        if taken.end > placed.end {
            self.out.push_str(&next.out[placed.end - taken.start..]);
            self.put.push_str(&next.out[placed.end - taken.start..]);
        }
        if taken.start < placed.start {
            let before = &next.out[..placed.start - taken.start];
            self.out.insert_str(0, before);
            self.put.insert_str(0, before);
            self.at = taken.start;
        }
        let from = taken.start - self.at;
        self.put
            .replace_range(from..from + next.out.len(), &next.put);
    }

    fn size(&self) -> usize {
        self.out.len() + self.put.len()
    }

    /// One word put right in the place of another, not letters typed over a selection.
    fn corrects(&self, text: &str) -> bool {
        let parted = |words: &str| words.trim().contains(char::is_whitespace);
        let within = text[..self.at].ends_with(char::is_alphanumeric);
        !(self.out.is_empty()
            || self.put.trim().is_empty()
            || parted(&self.out)
            || parted(&self.put))
            && (within
                || self.put.trim().chars().nth(1).is_some()
                || self.put.to_lowercase() == self.out.to_lowercase())
    }
}

/// A Return or a paste, which no typing joins.
fn is_alone(put: &str) -> bool {
    put.contains('\n') || put.trim().contains(char::is_whitespace)
}

fn ends_sentence(put: &str, text: &str) -> bool {
    put.ends_with(char::is_whitespace)
        && text
            .trim_end()
            .trim_end_matches(['"', '\'', ')', ']', '\u{201d}', '\u{2019}'])
            .ends_with(['.', '!', '?', '\u{2026}'])
}

fn same(was: impl Iterator<Item = u8>, now: impl Iterator<Item = u8>, most: usize) -> usize {
    was.zip(now).take(most).take_while(|(a, b)| a == b).count()
}

#[derive(Clone, Debug)]
struct Step {
    title: Option<Piece>,
    body: Option<Piece>,
    before: Selected,
    after: Selected,
}

impl Step {
    fn size(&self) -> usize {
        [&self.title, &self.body]
            .into_iter()
            .flatten()
            .map(Piece::size)
            .sum()
    }

    fn turned(self) -> Self {
        Self {
            title: self.title.map(Piece::turned),
            body: self.body.map(Piece::turned),
            before: self.after,
            after: self.before,
        }
    }
}

/// Where a step leaves the selection in the body, when it was made there.
pub(super) type Selected = Option<Range<usize>>;

/// Typing or deleting that the next letter may still be part of.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Run {
    field: Field,
    typing: bool,
    end: usize,
}

/// The words of a note at one moment.
#[derive(Clone, Copy)]
pub(super) struct Words<'a> {
    pub title: &'a str,
    pub body: &'a str,
}

#[derive(Default)]
pub(super) struct History {
    done: VecDeque<Step>,
    undone: Vec<Step>,
    run: Option<Run>,
    bytes: usize,
}

impl History {
    pub fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    /// A change that is a step of its own.
    pub fn step(&mut self, was: Words<'_>, now: Words<'_>, before: Selected, after: Selected) {
        let caret = after.as_ref().map_or(0, |at| at.end);
        let title = Piece::between(was.title, now.title, now.title.len());
        let body = Piece::between(was.body, now.body, caret);
        self.push(title, body, before, after);
        self.run = None;
    }

    /// Letters typed or deleted. `hand` is what the shell sent, and `now` that with what the core
    /// added to it. `stood` is where the caret was before.
    pub fn typed(
        &mut self,
        was: Words<'_>,
        hand: (&str, usize),
        now: Words<'_>,
        stood: Option<usize>,
        caret: usize,
    ) {
        let after = Some(caret..caret);
        let title = Piece::between(was.title, now.title, now.title.len());
        let body = Piece::between(was.body, hand.0, hand.1);
        let (field, raw, text) = match (&title, body) {
            (None, Some(body)) => (Field::Body, body, hand.0),
            (Some(title), None) => (Field::Title, title.clone(), now.title),
            (None, None) => return,
            _ => return self.step(was, now, None, after),
        };
        let (piece, end) = match field {
            Field::Body => (Piece::between(was.body, now.body, caret), caret),
            Field::Title => (title, raw.placed().end),
        };
        let Some(piece) = piece else { return };
        let typing = !raw.put.is_empty();
        let corrects = raw.corrects(text);
        let run = self
            .run
            .filter(|run| run.field == field && run.typing == typing);
        let goes_on = run.is_some_and(|run| {
            let taken = raw.taken();
            if typing {
                taken.end == run.end && (corrects || raw.out.is_empty() && !is_alone(&raw.put))
            } else {
                taken.end == run.end || taken.start == run.end
            }
        });
        let after = after.filter(|_| field == Field::Body);
        if goes_on && let Some(last) = self.done.back_mut() {
            let held = match field {
                Field::Title => &mut last.title,
                Field::Body => &mut last.body,
            };
            if let Some(held) = held {
                self.bytes -= held.size();
                held.join(&piece);
                self.bytes += held.size();
            }
            last.after = after;
            self.bound();
        } else {
            let taken = raw.taken();
            let before = if typing && !corrects {
                taken
            } else if stood == Some(taken.start) {
                taken.start..taken.start
            } else {
                taken.end..taken.end
            };
            let before = (field == Field::Body).then_some(before);
            let (title, body) = match field {
                Field::Title => (Some(piece), None),
                Field::Body => (None, Some(piece)),
            };
            self.push(title, body, before, after);
        }
        let closed = is_alone(&raw.put) || ends_sentence(&raw.put, &text[..raw.placed().end]);
        self.run = (!closed).then_some(Run { field, typing, end });
    }

    fn push(
        &mut self,
        title: Option<Piece>,
        body: Option<Piece>,
        before: Selected,
        after: Selected,
    ) {
        if title.is_none() && body.is_none() {
            return;
        }
        self.bytes -= self.undone.drain(..).map(|step| step.size()).sum::<usize>();
        let step = Step {
            title,
            body,
            before,
            after,
        };
        self.bytes += step.size();
        self.done.push_back(step);
        self.bound();
    }

    fn bound(&mut self) {
        while self.done.len() > MOST_STEPS || self.bytes > MOST_BYTES {
            let Some(oldest) = self.done.pop_front() else {
                break;
            };
            self.bytes -= oldest.size();
        }
    }

    /// Writes the words as they were before the last step, and gives back the selection they had.
    pub fn undo(&mut self, title: &mut String, body: &mut String) -> Option<Selected> {
        let step = self.done.pop_back()?.turned();
        let selected = self.write(&step, title, body)?;
        self.undone.push(step.turned());
        Some(selected)
    }

    pub fn redo(&mut self, title: &mut String, body: &mut String) -> Option<Selected> {
        let step = self.undone.pop()?;
        let selected = self.write(&step, title, body)?;
        self.done.push_back(step);
        Some(selected)
    }

    /// A history of other words than these is worth nothing.
    fn write(&mut self, step: &Step, title: &mut String, body: &mut String) -> Option<Selected> {
        self.run = None;
        let texts = [(&step.title, title), (&step.body, body)];
        if !texts
            .iter()
            .all(|(piece, text)| piece.as_ref().is_none_or(|piece| piece.fits(text)))
        {
            *self = Self::default();
            return None;
        }
        for (piece, text) in texts {
            if let Some(piece) = piece {
                text.replace_range(piece.taken(), &piece.put);
            }
        }
        Some(step.after.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Pad {
        title: String,
        body: String,
        caret: usize,
        history: History,
    }

    impl Pad {
        fn hand(&mut self, taken: Range<usize>, put: &str) {
            let mut body = self.body.clone();
            body.replace_range(taken.clone(), put);
            let caret = taken.start + put.len();
            let title = self.title.as_str();
            let [was, now] = [&self.body, &body].map(|body| Words { title, body });
            self.history
                .typed(was, (&body, caret), now, Some(self.caret), caret);
            self.body = body;
            self.caret = caret;
        }

        fn letters(&mut self, words: &str) {
            for letter in words.chars() {
                self.hand(self.caret..self.caret, letter.encode_utf8(&mut [0; 4]));
            }
        }

        fn turn(&mut self, back: bool) -> &str {
            let (title, body) = (&mut self.title, &mut self.body);
            let at = if back {
                self.history.undo(title, body)
            } else {
                self.history.redo(title, body)
            };
            if let Some(at) = at.flatten() {
                self.caret = at.end;
            }
            &self.body
        }
    }

    #[test]
    fn a_word_put_right_belongs_to_its_step_and_one_typed_over_or_pasted_does_not() {
        let mut pad = Pad::default();
        pad.letters("see teh");
        pad.hand(4..7, "the ");
        pad.letters("sea");
        assert_eq!(pad.turn(true), "");
        assert_eq!(pad.turn(false), "see the sea");
        pad.hand(8..11, "x");
        assert_eq!(pad.turn(true), "see the sea");
        assert_eq!(pad.caret, 11);
        pad.hand(11..11, " and the hills");
        pad.letters("!");
        assert_eq!(pad.turn(true), "see the sea and the hills");
        assert_eq!(pad.turn(true), "see the sea");
    }

    #[test]
    fn every_step_comes_back_whatever_was_typed() {
        let mut seed = 7_u64;
        let mut pick = |below: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            usize::try_from(seed % 1_000).unwrap() % below
        };
        for _ in 0..500 {
            let mut pad = Pad {
                body: "aé b. c\n".to_owned(),
                ..Pad::default()
            };
            let mut seen = vec![pad.body.clone()];
            for _ in 0..30 {
                let edges: Vec<usize> = (0..=pad.body.len())
                    .filter(|at| pad.body.is_char_boundary(*at))
                    .collect();
                let at = edges.iter().position(|at| *at == pad.caret);
                let at = at.filter(|_| pick(3) > 0).unwrap_or(pick(edges.len()));
                pad.caret = edges[at];
                let until = edges[(at + pick(3)).min(edges.len() - 1)];
                let taken = match pick(3) {
                    0 => edges[at.saturating_sub(1)]..pad.caret,
                    1 => pad.caret..until,
                    _ => pad.caret..pad.caret,
                };
                pad.hand(
                    taken,
                    ["a", "é", " ", ".", "\n", "", "the ", "x y"][pick(8)],
                );
                seen.push(pad.body.clone());
            }
            let last = pad.body.clone();
            let mut steps = 0;
            while pad.history.can_undo() {
                let back = pad.turn(true).to_owned();
                assert!(seen.contains(&back), "{back:?}");
                steps += 1;
            }
            assert_eq!(pad.body, seen[0]);
            for _ in 0..steps {
                pad.turn(false);
            }
            assert_eq!(pad.body, last);
            assert!(!pad.history.can_redo());
        }
    }

    #[test]
    fn the_oldest_steps_go_first_by_count_and_by_size() {
        let mut pad = Pad::default();
        pad.letters(&"\n".repeat(MOST_STEPS + 3));
        assert_eq!(pad.history.done.len(), MOST_STEPS);
        while pad.history.can_undo() {
            pad.turn(true);
        }
        assert_eq!(pad.body, "\n\n\n");

        let mut pad = Pad::default();
        let page = "a b ".repeat(MOST_BYTES / 16);
        for _ in 0..5 {
            pad.hand(pad.caret..pad.caret, &page);
        }
        assert_eq!(pad.history.done.len(), 4);
        assert_eq!(pad.history.bytes, MOST_BYTES);
        pad.turn(true);
        pad.turn(true);
        assert_eq!(
            pad.history.bytes, MOST_BYTES,
            "a step taken back is still held"
        );
        pad.letters("x");
        assert_eq!(pad.history.bytes, page.len() * 2 + 1);
    }
}
