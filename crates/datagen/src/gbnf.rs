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
    let Some(rules) = parse_gbnf(grammar_src) else {
        return false;
    };
    let Some(root) = rules.get("root") else {
        return false;
    };
    let mut memo: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    match_expr(root, &rules, input, 0, &mut memo).contains(&input.len())
}

fn parse_gbnf(src: &str) -> Option<HashMap<String, Expr>> {
    let mut rules = HashMap::new();
    for line in src.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let (name, rhs) = line.split_once("::=")?;
        let mut parser = GbnfParser { rest: rhs };
        let expr = parser.parse_alt(0)?;
        if !parser.rest.is_empty() || name.trim().is_empty() {
            return None;
        }
        rules.insert(name.trim().to_owned(), expr);
    }
    Some(rules)
}

struct GbnfParser<'a> {
    rest: &'a str,
}

impl GbnfParser<'_> {
    fn take(&mut self, token: char) -> bool {
        if let Some(rest) = self.rest.strip_prefix(token) {
            self.rest = rest;
            true
        } else {
            false
        }
    }

    fn parse_alt(&mut self, depth: usize) -> Option<Expr> {
        if depth > 64 {
            return None;
        }
        let first = self.parse_seq(depth)?;
        if !self.take('|') {
            return Some(first);
        }
        let mut alts = vec![first];
        loop {
            alts.push(self.parse_seq(depth)?);
            if !self.take('|') {
                return Some(Expr::Alt(alts));
            }
        }
    }

    fn parse_seq(&mut self, depth: usize) -> Option<Expr> {
        let mut items = Vec::new();
        loop {
            self.rest = self.rest.trim_start();
            if self.rest.is_empty() || self.rest.starts_with(['|', ')']) {
                break;
            }
            let atom = self.parse_atom(depth)?;
            items.push(if self.take('?') {
                Expr::Opt(Box::new(atom))
            } else if self.take('*') {
                Expr::Star(Box::new(atom))
            } else if self.take('+') {
                Expr::Plus(Box::new(atom))
            } else {
                atom
            });
        }
        match items.len() {
            0 => None,
            1 => items.pop(),
            _ => Some(Expr::Seq(items)),
        }
    }

    fn parse_atom(&mut self, depth: usize) -> Option<Expr> {
        if self.take('"') {
            let mut text = String::new();
            while !self.take('"') {
                text.push(self.character()?);
            }
            return Some(Expr::Lit(text));
        }
        if self.take('[') {
            let negated = self.take('^');
            let mut ranges = Vec::new();
            while !self.take(']') {
                let start = self.character()?;
                let end = if !self.rest.starts_with("-]") && self.take('-') {
                    self.character()?
                } else {
                    start
                };
                ranges.push((start, end));
            }
            return Some(Expr::CharClass { negated, ranges });
        }
        if self.take('(') {
            let inner = self.parse_alt(depth + 1)?;
            return self.take(')').then_some(inner);
        }
        let end = self
            .rest
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_'))
            .count();
        if end == 0 {
            return None;
        }
        let (name, rest) = self.rest.split_at(end);
        self.rest = rest;
        Some(Expr::Rule(name.to_owned()))
    }

    fn character(&mut self) -> Option<char> {
        let mut chars = self.rest.chars();
        let value = match chars.next()? {
            '\\' => match chars.next()? {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                other => other,
            },
            other => other,
        };
        self.rest = chars.as_str();
        Some(value)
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
                // A cycle that re-enters this rule at the same offset has consumed nothing.
                memo.insert(key, Vec::new());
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
