use std::collections::{BTreeSet, HashMap};

#[derive(Debug, Clone)]
enum Expr {
    Lit(String),
    CharClass {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
    Rule(String),
    Seq(Vec<Expr>),
    Alt(Vec<Expr>),
    Opt(Box<Expr>),
    Star(Box<Expr>),
    Plus(Box<Expr>),
}

#[must_use]
pub fn gbnf_accepts(grammar_src: &str, input: &str) -> bool {
    let rules = parse_gbnf(grammar_src);
    let Some(root) = rules.get("root") else {
        return false;
    };
    let mut memo: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    match_expr(root, &rules, input, 0, &mut memo).contains(&input.len())
}

fn parse_gbnf(src: &str) -> HashMap<String, Expr> {
    let mut rules = HashMap::new();
    for line in src.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((name, rhs)) = line.split_once("::=") else {
            continue;
        };
        let mut parser = GbnfParser {
            src: rhs.as_bytes(),
            pos: 0,
        };
        let expr = parser.parse_alt();
        rules.insert(name.trim().to_owned(), expr);
    }
    rules
}

struct GbnfParser<'a> {
    src: &'a [u8],
    pos: usize,
}

impl<'a> GbnfParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.src.len() && self.src[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.pos).copied()
    }

    fn parse_alt(&mut self) -> Expr {
        let mut alts = vec![self.parse_seq()];
        loop {
            self.skip_ws();
            if self.peek() == Some(b'|') {
                self.pos += 1;
                alts.push(self.parse_seq());
            } else {
                break;
            }
        }
        if alts.len() == 1 {
            alts.pop().expect("one parsed alternative")
        } else {
            Expr::Alt(alts)
        }
    }

    fn parse_seq(&mut self) -> Expr {
        let mut items = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                None | Some(b'|' | b')') => break,
                _ => items.push(self.parse_postfix()),
            }
        }
        if items.len() == 1 {
            items.pop().expect("one parsed item")
        } else {
            Expr::Seq(items)
        }
    }

    fn parse_postfix(&mut self) -> Expr {
        let mut atom = self.parse_atom();
        loop {
            match self.peek() {
                Some(b'?') => {
                    self.pos += 1;
                    atom = Expr::Opt(Box::new(atom));
                }
                Some(b'*') => {
                    self.pos += 1;
                    atom = Expr::Star(Box::new(atom));
                }
                Some(b'+') => {
                    self.pos += 1;
                    atom = Expr::Plus(Box::new(atom));
                }
                _ => break,
            }
        }
        atom
    }

    fn parse_atom(&mut self) -> Expr {
        self.skip_ws();
        match self.peek() {
            Some(b'"') => self.parse_lit(),
            Some(b'[') => self.parse_char_class(),
            Some(b'(') => {
                self.pos += 1;
                let inner = self.parse_alt();
                self.skip_ws();
                if self.peek() == Some(b')') {
                    self.pos += 1;
                }
                inner
            }
            _ => {
                let start = self.pos;
                while let Some(b) = self.peek() {
                    if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                let name = std::str::from_utf8(&self.src[start..self.pos])
                    .unwrap_or("")
                    .to_owned();
                Expr::Rule(name)
            }
        }
    }

    fn parse_lit(&mut self) -> Expr {
        self.pos += 1;
        let mut out = String::new();
        while self.pos < self.src.len() {
            let b = self.src[self.pos];
            self.pos += 1;
            if b == b'"' {
                break;
            }
            if b == b'\\' && self.pos < self.src.len() {
                let esc = self.src[self.pos];
                self.pos += 1;
                match esc {
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    other => out.push(other as char),
                }
            } else {
                out.push(b as char);
            }
        }
        Expr::Lit(out)
    }

    fn parse_char_class(&mut self) -> Expr {
        self.pos += 1;
        let negated = if self.peek() == Some(b'^') {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut ranges = Vec::new();
        while self.pos < self.src.len() && self.src[self.pos] != b']' {
            let start_c = self.parse_class_char();
            if self.peek() == Some(b'-')
                && self.pos + 1 < self.src.len()
                && self.src[self.pos + 1] != b']'
            {
                self.pos += 1;
                let end_c = self.parse_class_char();
                ranges.push((start_c, end_c));
            } else {
                ranges.push((start_c, start_c));
            }
        }
        if self.peek() == Some(b']') {
            self.pos += 1;
        }
        Expr::CharClass { negated, ranges }
    }

    fn parse_class_char(&mut self) -> char {
        let b = self.src[self.pos];
        self.pos += 1;
        if b == b'\\' && self.pos < self.src.len() {
            let esc = self.src[self.pos];
            self.pos += 1;
            match esc {
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                other => other as char,
            }
        } else {
            b as char
        }
    }
}

fn match_expr(
    expr: &Expr,
    rules: &HashMap<String, Expr>,
    input: &str,
    pos: usize,
    memo: &mut HashMap<(usize, usize), Vec<usize>>,
) -> BTreeSet<usize> {
    let key = (expr as *const Expr as usize, pos);
    if let Some(cached) = memo.get(&key) {
        return cached.iter().copied().collect();
    }

    let result: BTreeSet<usize> = match expr {
        Expr::Lit(lit) => {
            if input[pos..].starts_with(lit.as_str()) {
                BTreeSet::from([pos + lit.len()])
            } else {
                BTreeSet::new()
            }
        }
        Expr::CharClass { negated, ranges } => {
            let Some(ch) = input[pos..].chars().next() else {
                return BTreeSet::new();
            };
            let hit = ranges.iter().any(|&(lo, hi)| ch >= lo && ch <= hi);
            if hit ^ *negated {
                BTreeSet::from([pos + ch.len_utf8()])
            } else {
                BTreeSet::new()
            }
        }
        Expr::Rule(name) => {
            if let Some(target) = rules.get(name) {
                match_expr(target, rules, input, pos, memo)
            } else {
                BTreeSet::new()
            }
        }
        Expr::Seq(items) => {
            let mut states = BTreeSet::from([pos]);
            for item in items {
                let mut next = BTreeSet::new();
                for p in states {
                    next.extend(match_expr(item, rules, input, p, memo));
                }
                states = next;
                if states.is_empty() {
                    break;
                }
            }
            states
        }
        Expr::Alt(alts) => {
            let mut out = BTreeSet::new();
            for alt in alts {
                out.extend(match_expr(alt, rules, input, pos, memo));
            }
            out
        }
        Expr::Opt(inner) => {
            let mut out = match_expr(inner, rules, input, pos, memo);
            out.insert(pos);
            out
        }
        Expr::Star(inner) => {
            let mut out = BTreeSet::from([pos]);
            let mut frontier = vec![pos];
            while let Some(p) = frontier.pop() {
                for nxt in match_expr(inner, rules, input, p, memo) {
                    if nxt > p && out.insert(nxt) {
                        frontier.push(nxt);
                    }
                }
            }
            out
        }
        Expr::Plus(inner) => {
            let first = match_expr(inner, rules, input, pos, memo);
            let mut out = first.clone();
            let mut frontier: Vec<usize> = first.into_iter().collect();
            while let Some(p) = frontier.pop() {
                for nxt in match_expr(inner, rules, input, p, memo) {
                    if nxt > p && out.insert(nxt) {
                        frontier.push(nxt);
                    }
                }
            }
            out
        }
    };

    memo.insert(key, result.iter().copied().collect());
    result
}
