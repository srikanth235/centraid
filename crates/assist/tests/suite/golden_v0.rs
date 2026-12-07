use std::collections::BTreeMap;

use centraid_assist::grammar::compile_provenance_gbnf_with_state;
use centraid_assist::ground::PreGrounder;
use centraid_assist::ir::{ActCall, AstGuard, parse_ir};
use centraid_assist::manifest::compiled_manifest;
use centraid_assist::state::{SessionState, WorkingSet};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct GoldenFile {
    fixtures: Vec<GoldenFixture>,
}

#[derive(Debug, Deserialize)]
struct GoldenFixture {
    id: String,
    user: String,
    #[serde(default)]
    ocr: Vec<String>,
    expected_ir: String,
}

#[test]
fn all_ten_golden_v0_fixtures_parse_pass_ast_guard_and_match_compiled_gbnf() {
    let raw = include_str!("../fixtures/golden_v0.json");
    let golden: GoldenFile = serde_json::from_str(raw).expect("decode golden_v0.json");
    assert_eq!(golden.fixtures.len(), 10);

    let catalog = compiled_manifest();
    let grounder = PreGrounder::new();

    for fixture in &golden.fixtures {
        let mut state = SessionState::default();
        if fixture.id == "g03_more_page" {
            state.register_working_set(WorkingSet {
                handle: "@s1".to_owned(),
                kind: "task".to_owned(),
                predicate: "status='open'".to_owned(),
                sort: "due ASC".to_owned(),
                total_count: 18,
                cursor: Some("c1".to_owned()),
                entity_ids: Vec::new(),
            });
        }
        if fixture.id == "g08_session_undo_cancel" {
            state.last_undo_calls.push(ActCall {
                op: "task.delete".to_owned(),
                slots: BTreeMap::new(),
            });
            state.last_undo_summary = Some("Added task".to_owned());
        }

        let grounded = grounder.ground_with_catalog(
            &fixture.user,
            &fixture.ocr,
            &state,
            catalog,
            &[],
            None,
            "UTC",
            Some("2026-12-07T09:00"),
        );

        let parsed = parse_ir(&fixture.expected_ir)
            .unwrap_or_else(|e| panic!("{}: parse_ir failed: {e}", fixture.id));
        AstGuard::check(&parsed.ir)
            .unwrap_or_else(|e| panic!("{}: AstGuard::check failed: {e}", fixture.id));
        AstGuard::check_provenance(&parsed.ir, &grounded, &state).unwrap_or_else(|e| {
            panic!(
                "{}: AstGuard::check_provenance failed: {e} (values={:?})",
                fixture.id, grounded.values
            )
        });

        let gbnf = compile_provenance_gbnf_with_state(&grounded, catalog, &state);
        assert!(
            gbnf_accepts(&gbnf, &fixture.expected_ir),
            "{}: compiled GBNF rejected {:?}\ncandidates={:?}\nvalues={:?}\nGBNF:\n{gbnf}",
            fixture.id,
            fixture.expected_ir,
            grounded.candidate_ops,
            grounded.values
        );
    }
}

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

fn gbnf_accepts(grammar_src: &str, input: &str) -> bool {
    let rules = parse_gbnf(grammar_src);
    let root = rules.get("root").expect("root rule");
    match_expr(root, &rules, input, 0).contains(&input.len())
}

fn parse_gbnf(src: &str) -> BTreeMap<String, Expr> {
    let mut rules = BTreeMap::new();
    for line in src.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Some((name, rhs)) = line.split_once("::=") else {
            continue;
        };
        let mut p = GbnfParser {
            src: rhs.as_bytes(),
            pos: 0,
        };
        let expr = p.parse_alt();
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
            alts.pop().unwrap()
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
            items.pop().unwrap()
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
            Some(b'(') => {
                self.pos += 1;
                let inner = self.parse_alt();
                self.skip_ws();
                assert_eq!(self.peek(), Some(b')'));
                self.pos += 1;
                inner
            }
            Some(b'"') => {
                self.pos += 1;
                let mut s = String::new();
                while let Some(b) = self.peek() {
                    self.pos += 1;
                    if b == b'\\' {
                        let esc = self.peek().unwrap();
                        self.pos += 1;
                        match esc {
                            b'n' => s.push('\n'),
                            b'"' => s.push('"'),
                            b'\\' => s.push('\\'),
                            other => s.push(other as char),
                        }
                    } else if b == b'"' {
                        break;
                    } else {
                        s.push(b as char);
                    }
                }
                Expr::Lit(s)
            }
            Some(b'[') => {
                self.pos += 1;
                let negated = if self.peek() == Some(b'^') {
                    self.pos += 1;
                    true
                } else {
                    false
                };
                let mut ranges = Vec::new();
                while let Some(b) = self.peek() {
                    if b == b']' {
                        self.pos += 1;
                        break;
                    }
                    let c1 = self.read_class_char();
                    if self.peek() == Some(b'-') {
                        self.pos += 1;
                        let c2 = self.read_class_char();
                        ranges.push((c1, c2));
                    } else {
                        ranges.push((c1, c1));
                    }
                }
                Expr::CharClass { negated, ranges }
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
                let name = std::str::from_utf8(&self.src[start..self.pos]).unwrap();
                Expr::Rule(name.to_owned())
            }
        }
    }

    fn read_class_char(&mut self) -> char {
        let b = self.peek().unwrap();
        self.pos += 1;
        if b == b'\\' {
            let esc = self.peek().unwrap();
            self.pos += 1;
            match esc {
                b'n' => '\n',
                b't' => '\t',
                other => other as char,
            }
        } else {
            b as char
        }
    }
}

fn match_expr(expr: &Expr, rules: &BTreeMap<String, Expr>, input: &str, pos: usize) -> Vec<usize> {
    match expr {
        Expr::Lit(s) => {
            if input[pos..].starts_with(s) {
                vec![pos + s.len()]
            } else {
                Vec::new()
            }
        }
        Expr::CharClass { negated, ranges } => {
            let Some(ch) = input[pos..].chars().next() else {
                return Vec::new();
            };
            let hit = ranges.iter().any(|(a, b)| (*a..=*b).contains(&ch));
            if hit != *negated {
                vec![pos + ch.len_utf8()]
            } else {
                Vec::new()
            }
        }
        Expr::Rule(name) => {
            let target = rules
                .get(name)
                .unwrap_or_else(|| panic!("missing GBNF rule {name}"));
            match_expr(target, rules, input, pos)
        }
        Expr::Seq(items) => {
            let mut positions = vec![pos];
            for item in items {
                let mut next = Vec::new();
                for p in positions {
                    next.extend(match_expr(item, rules, input, p));
                }
                next.sort_unstable();
                next.dedup();
                positions = next;
                if positions.is_empty() {
                    break;
                }
            }
            positions
        }
        Expr::Alt(alts) => {
            let mut out = Vec::new();
            for alt in alts {
                out.extend(match_expr(alt, rules, input, pos));
            }
            out.sort_unstable();
            out.dedup();
            out
        }
        Expr::Opt(inner) => {
            let mut out = vec![pos];
            out.extend(match_expr(inner, rules, input, pos));
            out.sort_unstable();
            out.dedup();
            out
        }
        Expr::Star(inner) => {
            let mut all = vec![pos];
            let mut frontier = vec![pos];
            while !frontier.is_empty() {
                let mut next = Vec::new();
                for p in frontier {
                    for np in match_expr(inner, rules, input, p) {
                        if np > p && !all.contains(&np) {
                            all.push(np);
                            next.push(np);
                        }
                    }
                }
                frontier = next;
            }
            all.sort_unstable();
            all
        }
        Expr::Plus(inner) => {
            let first = match_expr(inner, rules, input, pos);
            let mut all = first.clone();
            let mut frontier = first;
            while !frontier.is_empty() {
                let mut next = Vec::new();
                for p in frontier {
                    for np in match_expr(inner, rules, input, p) {
                        if np > p && !all.contains(&np) {
                            all.push(np);
                            next.push(np);
                        }
                    }
                }
                frontier = next;
            }
            all.sort_unstable();
            all
        }
    }
}
