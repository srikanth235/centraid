//! Text a grammar leaves no choice about, so it can be decoded in one batch instead of sampled.

pub(crate) const MAX_FORCED_CHARS: usize = 64;

/// Every ASCII byte a token can carry and every UTF-8 lead byte: a grammar that allows any character
/// at a position allows at least one of these there.
pub(crate) fn probe_bytes() -> impl Iterator<Item = u8> {
    (0x01..=0x7F).chain(0xC2..=0xF4)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Next {
    Only(u8),
    End,
    Open,
}

impl Next {
    /// `allowed` holds the probes the grammar kept: a byte, or `None` for end of generation.
    pub(crate) fn of(mut allowed: impl Iterator<Item = Option<u8>>) -> Self {
        match (allowed.next(), allowed.next()) {
            (Some(Some(byte)), None) if byte.is_ascii() => Self::Only(byte),
            (Some(None), None) => Self::End,
            _ => Self::Open,
        }
    }
}

pub(crate) fn follow(first: Next, mut accept: impl FnMut(u8) -> Next) -> (String, bool) {
    let mut text = String::new();
    let mut next = first;
    while let Next::Only(byte) = next
        && text.len() < MAX_FORCED_CHARS
    {
        text.push(char::from(byte));
        next = accept(byte);
    }
    (text, next == Next::End)
}

/// Drops the last token of forced text that free text can follow: the model may write one token
/// across that boundary.
pub(crate) fn drop_boundary<T>(tokens: &mut Vec<T>, ends: bool) {
    if !ends {
        tokens.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(text: &str, then: Next) -> impl FnMut(u8) -> Next {
        let mut rest = text.bytes().skip(1).map(Next::Only).collect::<Vec<_>>();
        rest.push(then);
        let mut rest = rest.into_iter();
        move |_| rest.next().unwrap_or(Next::Open)
    }

    #[test]
    fn only_a_lone_ascii_byte_or_a_lone_end_is_certain() {
        let of = |allowed: &[Option<u8>]| Next::of(allowed.iter().copied());
        assert_eq!(of(&[Some(b'F')]), Next::Only(b'F'));
        assert_eq!(of(&[None]), Next::End);
        assert_eq!(of(&[]), Next::Open);
        assert_eq!(of(&[Some(b'F'), None]), Next::Open);
        assert_eq!(of(&[Some(b'F'), Some(b'W')]), Next::Open);
        assert_eq!(of(&[Some(0xC3)]), Next::Open);
    }

    #[test]
    fn forced_text_runs_to_the_first_choice_or_the_end() {
        let open = follow(Next::Only(b'F'), script("FROM ", Next::Open));
        assert_eq!(open, ("FROM ".to_owned(), false));
        let ends = follow(Next::Only(b')'), script(")", Next::End));
        assert_eq!(ends, (")".to_owned(), true));
        assert_eq!(follow(Next::Open, |_| Next::Open), (String::new(), false));
    }

    #[test]
    fn forced_text_is_capped_and_a_cap_is_not_an_end() {
        let (text, ends) = follow(Next::Only(b'a'), |_| Next::Only(b'a'));
        assert_eq!(text.len(), MAX_FORCED_CHARS);
        assert!(!ends);
    }

    #[test]
    fn the_boundary_token_is_dropped_unless_the_grammar_can_only_end() {
        let mut open = vec![1, 2, 3];
        drop_boundary(&mut open, false);
        assert_eq!(open, [1, 2]);
        let mut single = vec![1];
        drop_boundary(&mut single, false);
        assert!(single.is_empty());
        let mut ends = vec![1, 2, 3];
        drop_boundary(&mut ends, true);
        assert_eq!(ends, [1, 2, 3]);
    }

    #[test]
    fn the_probes_cover_ascii_and_every_utf8_lead_byte() {
        let probes: Vec<u8> = probe_bytes().collect();
        assert_eq!(probes.len(), 127 + 51);
        for c in ['a', '\n', '\t', 'é', '€', '🙂', '\u{10FFFF}'] {
            let mut buffer = [0; 4];
            assert!(probes.contains(&c.encode_utf8(&mut buffer).as_bytes()[0]));
        }
    }
}
