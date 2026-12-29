//! Web links in the words: which addresses may be one, and a link found, written and taken out.

use super::edit::content_at;
use super::inline::{self, Token, TokenKind};
use super::{Edit, Line, LineKind, SpanKind};
use std::ops::Range;

const SCHEMES: [&str; 4] = ["http", "https", "mailto", "tel"];

/// A web link as it stands in the body, in bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebLink {
    pub at: Range<usize>,
    pub words: String,
    pub address: String,
    /// An address written out in the words, with no words of its own.
    pub bare: bool,
}

/// The scheme `text` starts with. `example.com:8080` has none.
fn scheme(text: &str) -> Option<&str> {
    let (scheme, rest) = text.split_once(':')?;
    let named = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-'));
    let port =
        !scheme.eq_ignore_ascii_case("tel") && rest.starts_with(|c: char| c.is_ascii_digit());
    (named && !port).then_some(scheme)
}

/// Whether `text` is a whole address the phone may open: `http`, `https`, `mailto` or `tel`.
#[must_use]
pub fn is_address(text: &str) -> bool {
    scheme(text).is_some_and(|found| {
        let rest = text[found.len() + 1..].trim_start_matches('/');
        !rest.is_empty() && SCHEMES.iter().any(|each| found.eq_ignore_ascii_case(each))
    })
}

/// The whole address a member typed: one with no scheme is `https`, or `mailto` when it is an email
/// address. `None` when it is not one the phone may open.
#[must_use]
pub fn typed_address(typed: &str) -> Option<String> {
    let typed = typed.trim();
    if typed.is_empty() || typed.contains(char::is_whitespace) {
        return None;
    }
    let whole = if scheme(typed).is_some() {
        typed.to_owned()
    } else if typed.contains('@') && !typed.contains('/') {
        format!("mailto:{typed}")
    } else {
        format!("https://{}", typed.trim_start_matches('/'))
    };
    is_address(&whole).then_some(whole)
}

/// Every web link of the body, in the order the words are drawn.
#[must_use]
pub fn web_links(body: &str, lines: &[Line]) -> Vec<WebLink> {
    lines
        .iter()
        .flat_map(|line| match &line.kind {
            LineKind::Table(table) => table
                .rows
                .iter()
                .flat_map(|row| row.cells.iter().map(|cell| cell.start..cell.end))
                .collect(),
            LineKind::Code(_) | LineKind::Picture(_) | LineKind::Blank => Vec::new(),
            _ => vec![line.content()],
        })
        .flat_map(|range| {
            let mut tokens = inline::tokens(&body[range.clone()], range.start);
            tokens.sort_by_key(|token| token.at.start);
            tokens
        })
        .filter_map(|token| web_link(body, token))
        .collect()
}

fn web_link(body: &str, token: Token) -> Option<WebLink> {
    let TokenKind::Whole(SpanKind::Web(address)) = token.kind else {
        return None;
    };
    let source = &body[token.at.clone()];
    let written = inline::link_parts(source).map(|(_, words, _)| words);
    Some(WebLink {
        words: inline::unescaped(written.unwrap_or(source)).replace("\\|", "|"),
        bare: written.is_none(),
        at: token.at,
        address: address.replace("\\|", "|"),
    })
}

/// What the link sheet opens with: the link under the caret, the words picked, or nothing.
#[must_use]
pub fn link_under(body: &str, lines: &[Line], at: Range<usize>) -> WebLink {
    let empty = |at: usize| WebLink {
        at: at..at,
        words: String::new(),
        address: String::new(),
        bare: false,
    };
    let Some(room) = content_at(lines, at.end) else {
        return empty(at.end);
    };
    let found = inline::tokens(&body[room.clone()], room.start)
        .into_iter()
        .filter(|token| token.at.start <= at.end && at.start <= token.at.end)
        .find_map(|token| web_link(body, token));
    if let Some(found) = found {
        return found;
    }
    let from = at.start.max(room.start);
    if at.start < room.start || at.end > room.end || from >= at.end {
        return empty(at.end);
    }
    WebLink {
        words: body[from..at.end].replace("\\|", "|"),
        at: from..at.end,
        address: String::new(),
        bare: false,
    }
}

/// The body with `words` leading to `address` in the place of `at`, the caret after them.
#[must_use]
pub fn write_link(
    body: &str,
    lines: &[Line],
    at: Range<usize>,
    words: &str,
    address: &str,
) -> Edit {
    let in_table = lines.iter().any(|line| {
        matches!(line.kind, LineKind::Table(_)) && line.start <= at.start && at.end <= line.end
    });
    let words = words.trim();
    let bare = (words.is_empty() || words == address)
        && inline::tokens(address, 0).first().is_some_and(|token| {
            token.at == (0..address.len()) && matches!(token.kind, TokenKind::Whole(_))
        });
    let mut written = if bare {
        address.to_owned()
    } else {
        let address: String = address
            .chars()
            .map(|c| match c {
                '(' => "%28".to_owned(),
                ')' => "%29".to_owned(),
                c => c.to_string(),
            })
            .collect();
        let words = if words.is_empty() { &address } else { words };
        format!("[{}]({address})", inline::escaped(words))
    };
    if in_table {
        written = written.replace("\\|", "|").replace('|', "\\|");
    }
    if bare
        && body[..at.start]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric)
    {
        written.insert(0, ' ');
    }
    let caret = at.start + written.len();
    let mut out = body.to_owned();
    out.replace_range(at, &written);
    Edit::at(out, caret)
}

/// The body with the link's words left and its address gone. An address written out has no words
/// to leave.
#[must_use]
pub fn unlink(body: &str, link: &WebLink) -> Option<Edit> {
    let source = &body[link.at.clone()];
    let (_, words, _) = inline::link_parts(source)?;
    let words = inline::unescaped(words);
    let caret = link.at.start + words.len();
    let mut out = body.to_owned();
    out.replace_range(link.at.clone(), &words);
    Some(Edit::at(out, caret))
}

#[cfg(test)]
mod tests {
    use super::super::parse;
    use super::*;

    fn links(body: &str) -> Vec<(String, String)> {
        web_links(body, &parse(body))
            .into_iter()
            .map(|link| (link.words, link.address))
            .collect()
    }

    fn one(words: &str, address: &str) -> Vec<(String, String)> {
        vec![(words.to_owned(), address.to_owned())]
    }

    #[test]
    fn only_a_web_a_mail_or_a_phone_address_is_a_link() {
        assert_eq!(
            links("see [the map](https://m.org/a_(b)) now"),
            one("the map", "https://m.org/a_(b)")
        );
        assert_eq!(
            links("[mail](mailto:a@b.org)"),
            one("mail", "mailto:a@b.org")
        );
        assert_eq!(
            links("[ring](tel:+351210000000)"),
            one("ring", "tel:+351210000000")
        );
        assert_eq!(
            links("[a \\[b\\]](HTTP://m.org)"),
            one("a [b]", "HTTP://m.org")
        );
        for body in [
            "[x](javascript:alert(1))",
            "[x](file:///etc)",
            "[x](data:text/html,a)",
            "[x](/here)",
            "[x](https:)",
            "[x]https://",
            "ftp://m.org",
            "ahttps://m.org",
            "www.",
            "www.here",
            "```\nhttps://m.org\n```",
            "`https://m.org`",
        ] {
            assert_eq!(links(body), [], "{body}");
            assert_eq!(super::super::source(&parse(body)), body);
        }
    }

    #[test]
    fn an_address_in_the_words_ends_before_the_sentence_does() {
        assert_eq!(
            links("Go to https://m.org/a?b=1#c. Then"),
            one("https://m.org/a?b=1#c", "https://m.org/a?b=1#c")
        );
        assert_eq!(
            links("(www.m.org/a_(b))"),
            one("www.m.org/a_(b)", "https://www.m.org/a_(b)")
        );
        assert_eq!(
            links("**https://m.org**!"),
            one("https://m.org", "https://m.org")
        );
        assert_eq!(
            links("==http://m.org/é, ok=="),
            one("http://m.org/é", "http://m.org/é")
        );
        assert_eq!(
            links("| a | https://m.org/x |\n| - | - |\n| [t](https://t.org) |"),
            [
                one("https://m.org/x", "https://m.org/x"),
                one("t", "https://t.org")
            ]
            .concat()
        );
    }

    #[test]
    fn a_typed_address_is_made_whole_or_refused() {
        let whole = |typed: &str| typed_address(typed);
        assert_eq!(whole(" m.org/a ").as_deref(), Some("https://m.org/a"));
        assert_eq!(
            whole("m.org:8080/a").as_deref(),
            Some("https://m.org:8080/a")
        );
        assert_eq!(
            whole("localhost:80").as_deref(),
            Some("https://localhost:80")
        );
        assert_eq!(whole("ana@m.org").as_deref(), Some("mailto:ana@m.org"));
        assert_eq!(whole("tel:123").as_deref(), Some("tel:123"));
        for typed in [
            "",
            "  ",
            "javascript:alert(1)",
            "ftp://m.org",
            "two words",
            "file:///x",
            "https://",
        ] {
            assert_eq!(whole(typed), None, "{typed}");
        }
    }

    #[test]
    fn a_link_is_written_edited_and_taken_out_where_it_stands() {
        let write = |body: &str, at: Range<usize>, words: &str, address: &str| {
            let edit = write_link(body, &parse(body), at, words, address);
            assert_eq!(edit.selection.start, edit.selection.end);
            assert_eq!(
                links(&edit.body)
                    .last()
                    .map(|link| link.0.clone())
                    .unwrap_or_default(),
                if words.is_empty() { address } else { words }
            );
            edit.body
        };
        assert_eq!(
            write("", 0..0, "a [b]", "https://m.org"),
            "[a \\[b\\]](https://m.org)"
        );
        assert_eq!(
            write("see ", 4..4, "", "https://m.org"),
            "see https://m.org"
        );
        assert_eq!(write("see", 3..3, "", "https://m.org"), "see https://m.org");
        assert_eq!(
            write("é map x", 3..6, "map", "https://m.org/a(b"),
            "é [map](https://m.org/a%28b) x"
        );
        assert_eq!(
            write("| a |\n| - |", 2..3, "a|b", "https://m.org"),
            "| [a\\|b](https://m.org) |\n| - |"
        );
        let body = "| x \\| y | [a\\|b](https://m.org) |\n| - | - |";
        let lines = parse(body);
        let under = link_under(body, &lines, 20..20);
        assert_eq!(
            (under.words.as_str(), under.address.as_str()),
            ("a|b", "https://m.org")
        );
        assert_eq!(
            unlink(body, &under).unwrap().body,
            "| x \\| y | a\\|b |\n| - | - |"
        );
        assert_eq!(link_under(body, &lines, 2..8).words, "x | y");
        assert_eq!(link_under("a b\nc", &parse("a b\nc"), 2..5).at, 5..5);
        let bare = link_under("go www.m.org", &parse("go www.m.org"), 5..5);
        assert!(bare.bare && unlink("go www.m.org", &bare).is_none());
    }
}
