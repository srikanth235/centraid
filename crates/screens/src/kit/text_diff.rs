//! A small, bounded difference between two texts, by line and by word, for the History pages.
//! Work is bounded by construction: the common head and tail are peeled off, and only a middle
//! of at most [`CELLS`] table cells is compared; a larger middle is one removed block followed by
//! one added block.

/// The most table cells one comparison fills.
const CELLS: usize = 40_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op<'a> {
    Same(&'a str),
    Added(&'a str),
    Removed(&'a str),
}

impl<'a> Op<'a> {
    #[must_use]
    pub const fn text(self) -> &'a str {
        match self {
            Self::Same(text) | Self::Added(text) | Self::Removed(text) => text,
        }
    }
}

/// `new` against `old`, line by line, in reading order.
#[must_use]
pub fn lines<'a>(old: &'a str, new: &'a str) -> Vec<Op<'a>> {
    let old: Vec<&str> = old.split('\n').collect();
    let new: Vec<&str> = new.split('\n').collect();
    diff(&old, &new)
}

/// `new` against `old`, word by word: a token is a word with the space after it, so the tokens
/// of a text join back to the text.
#[must_use]
pub fn words<'a>(old: &'a str, new: &'a str) -> Vec<Op<'a>> {
    diff(&tokens(old), &tokens(new))
}

#[must_use]
pub fn tokens(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut in_space = false;
    for (at, ch) in text.char_indices() {
        if ch.is_whitespace() {
            in_space = true;
        } else if in_space {
            out.push(&text[start..at]);
            start = at;
            in_space = false;
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

fn diff<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<Op<'a>> {
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let (old_mid, new_mid) = (&old[head..old.len() - tail], &new[head..new.len() - tail]);
    let mut out: Vec<Op<'a>> = old[..head].iter().map(|text| Op::Same(text)).collect();
    out.extend(middle(old_mid, new_mid));
    out.extend(old[old.len() - tail..].iter().map(|text| Op::Same(text)));
    out
}

fn middle<'a>(old: &[&'a str], new: &[&'a str]) -> Vec<Op<'a>> {
    if old.is_empty() || new.is_empty() || (old.len() + 1) * (new.len() + 1) > CELLS {
        let mut out: Vec<Op<'a>> = old.iter().map(|text| Op::Removed(text)).collect();
        out.extend(new.iter().map(|text| Op::Added(text)));
        return out;
    }
    let width = new.len() + 1;
    let mut table = vec![0u32; (old.len() + 1) * width];
    for i in (0..old.len()).rev() {
        for j in (0..new.len()).rev() {
            table[i * width + j] = if old[i] == new[j] {
                table[(i + 1) * width + j + 1] + 1
            } else {
                table[(i + 1) * width + j].max(table[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < old.len() && j < new.len() {
        if old[i] == new[j] {
            out.push(Op::Same(old[i]));
            i += 1;
            j += 1;
        } else if table[(i + 1) * width + j] >= table[i * width + j + 1] {
            out.push(Op::Removed(old[i]));
            i += 1;
        } else {
            out.push(Op::Added(new[j]));
            j += 1;
        }
    }
    out.extend(old[i..].iter().map(|text| Op::Removed(text)));
    out.extend(new[j..].iter().map(|text| Op::Added(text)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_find_an_added_and_a_removed_line() {
        let ops = lines("a\nb\nc", "a\nc\nd");
        assert_eq!(
            ops,
            vec![
                Op::Same("a"),
                Op::Removed("b"),
                Op::Same("c"),
                Op::Added("d")
            ]
        );
    }

    #[test]
    fn words_keep_the_space_after_each_word() {
        let ops = words("out on 11 December", "out on 12 December");
        assert_eq!(
            ops,
            vec![
                Op::Same("out "),
                Op::Same("on "),
                Op::Removed("11 "),
                Op::Added("12 "),
                Op::Same("December")
            ]
        );
    }

    #[test]
    fn a_middle_too_large_to_compare_is_one_block_each_way() {
        let old: String = (0..400).map(|n| format!("old {n}\n")).collect();
        let new: String = (0..400).map(|n| format!("new {n}\n")).collect();
        let ops = lines(&old, &new);
        let removed = ops.iter().filter(|op| matches!(op, Op::Removed(_))).count();
        let added = ops.iter().filter(|op| matches!(op, Op::Added(_))).count();
        assert_eq!((removed, added), (400, 400));
        assert!(matches!(ops[0], Op::Removed(_)));
    }
}
