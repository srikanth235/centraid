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

#[cfg(test)]
mod tests {
    use centraid_assist::gbnf::compile_gbnf;
    use centraid_assist::lex::LexedTurn;
    use centraid_assist::schema::AssistSchema;
    use centraid_domain::chat_dialect::{eval_expr, select_cols, select_where};

    use super::gbnf_accepts;

    fn grammar(text: &str) -> String {
        compile_gbnf(
            AssistSchema::compiled(),
            &LexedTurn::extract(text, &[], None),
            &[],
            None,
            &[],
        )
    }

    #[test]
    fn reads_use_the_same_names_as_the_vault() {
        let g = grammar("run photos and tasks");
        for (canonical, stale) in [
            (
                select_cols("title", "person"),
                select_cols("title", "people"),
            ),
            (
                select_cols("taken_at", "photo"),
                select_cols("taken", "photo"),
            ),
            (
                select_cols("sum(distance_m)", "workout"),
                select_cols("sum(distance)", "workout"),
            ),
            (
                select_where("*", "txn", "flow = 'out'"),
                select_where("*", "txn", "flow = 'spending'"),
            ),
            (
                select_where("*", "task", "status = 'done'"),
                select_where("*", "task", "status = 'completed'"),
            ),
        ] {
            assert!(gbnf_accepts(&g, &canonical), "{canonical}");
            assert!(!gbnf_accepts(&g, &stale), "{stale}");
        }
    }

    #[test]
    fn the_grammar_and_validator_agree_on_read_operations() {
        use centraid_assist::parse::{parse_statement, validate_statement};

        let grammar = grammar("steps and transactions");
        let schema = AssistSchema::compiled();
        let check = |sql: String, valid: bool| {
            assert_eq!(gbnf_accepts(&grammar, &sql), valid, "grammar: {sql}");
            let stmt = parse_statement(&sql).unwrap_or_else(|e| panic!("{sql}: {e}"));
            assert_eq!(
                validate_statement(&stmt, schema).is_ok(),
                valid,
                "validation: {sql}"
            );
        };
        for table in &schema.tables {
            let read = |cols: &str| {
                if table.name == "measurement" {
                    select_where(cols, &table.name, "metric = 'steps'")
                } else if !table.records() {
                    select_where(cols, &table.name, "about('Plans')")
                } else {
                    select_cols(cols, &table.name)
                }
            };
            check(read("count(*)"), table.records());
            for col in &table.columns {
                for dir in ["ASC", "DESC"] {
                    check(
                        format!("{} ORDER BY {} {dir}", read("*"), col.name),
                        col.order.is_some(),
                    );
                }
                for op in col.reductions {
                    check(read(&format!("{op}({})", col.name)), true);
                }
                for group in col.groups {
                    let agg = format!("{}({})", group.op, group.field.unwrap_or("*"));
                    check(format!("{} GROUP BY {}", read(&agg), col.name), true);
                    let pair = format!("{}, {agg}", col.name);
                    check(
                        format!(
                            "{} GROUP BY {} ORDER BY {} DESC",
                            read(&pair),
                            col.name,
                            group.order()
                        ),
                        true,
                    );
                }
            }
        }
        check(select_cols("*", "vault"), false);
        for (filter, valid) in [
            ("about('Plans')", true),
            ("ref('Plans') AND kind = 'note'", true),
            ("kind = 'note' AND about('Plans')", true),
            ("during('today')", true),
            ("kind = 'note'", false),
            ("about('Plans') OR about('Friends')", false),
            ("about('Plans') AND during('today')", false),
            ("NOT ref('Plans')", false),
            ("ref(@m1)", false),
            ("about(@r1)", false),
            ("kind = 'locker_item' AND about('Plans')", false),
        ] {
            check(select_where("*", "vault", filter), valid);
        }
        for (kind, cols, suffix) in [
            ("task", "*", " GROUP BY status"),
            ("task", "sum(due)", ""),
            ("event", "avg(starts)", ""),
            ("task", "count(*)", " GROUP BY title"),
            ("event", "count(*)", " GROUP BY day ORDER BY starts DESC"),
            (
                "txn",
                "sum(amount)",
                " GROUP BY category_id ORDER BY count DESC",
            ),
            ("rule", "avg(position)", ""),
            ("measurement", "*", " WHERE ref('Test')"),
            ("txn", "*", " WHERE status = 'reconciled'"),
        ] {
            check(format!("{}{suffix}", select_cols(cols, kind)), false);
        }
    }

    #[test]
    fn a_typed_month_rejects_every_other_month() {
        let locked = grammar("rent paid in august 2025");
        let during = |lit: &str| select_where("*", "txn", &format!("during('{lit}')"));
        for lit in ["august", "august 2025"] {
            assert!(gbnf_accepts(&locked, &during(lit)), "{lit}");
        }
        for lit in [
            "september",
            "last month",
            "2025-08",
            "august 2024",
            "august 3",
        ] {
            assert!(!gbnf_accepts(&locked, &during(lit)), "{lit}");
        }
        assert!(gbnf_accepts(&grammar("rent paid"), &during("september")));
    }

    #[test]
    fn an_iso_date_needs_a_typed_number_and_the_wall_is_not_offered() {
        let iso = eval_expr("weekday(date('2027-03-09'))");
        assert!(!gbnf_accepts(
            &grammar("what weekday is the deadline"),
            &iso
        ));
        assert!(gbnf_accepts(
            &grammar("what weekday is march 9"),
            &eval_expr("weekday(date('march 9'))")
        ));
        assert!(gbnf_accepts(&grammar("what weekday is 9 3 2027"), &iso));
        let any = grammar("open my locker");
        assert!(gbnf_accepts(&any, "OPEN(\"locker.wall\")"));
        assert!(gbnf_accepts(&any, "OPEN(\"locker.create\")"));
    }

    #[test]
    fn about_handles_follow_the_typed_links_and_search_requires_text() {
        use centraid_assist::ground::VaultMatch;
        let matches = ["person", "calendar", "category", "account", "notebook"]
            .iter()
            .enumerate()
            .map(|(index, kind)| VaultMatch {
                handle: format!("@m{}", index + 1),
                kind: (*kind).to_owned(),
                entity_id: index.to_string(),
                title: "Plans".to_owned(),
                detail: String::new(),
                overlap_words: Vec::new(),
            })
            .collect::<Vec<_>>();
        let grammar = compile_gbnf(
            AssistSchema::compiled(),
            &LexedTurn::default(),
            &[],
            Some("person"),
            &matches,
        );
        for (table, filter, valid) in [
            ("event", "about(@m2)", true),
            ("event", "about(@m5)", false),
            ("note", "about(@m5)", true),
            ("workout", "about(@m1)", true),
            ("workout", "with_person = ref(@m1)", true),
            ("workout", "about(@m3)", false),
            ("rule", "about(@m3)", true),
            ("rule", "about(@m4)", true),
            ("rule", "about(@m1)", false),
            ("vault", "about(@m1)", false),
            ("vault", "ref(@m1)", false),
            ("vault", "ref(it)", false),
        ] {
            let sql = select_where("*", table, filter);
            assert_eq!(gbnf_accepts(&grammar, &sql), valid, "{sql}");
        }
    }

    #[test]
    fn match_handles_not_integer_limit_and_grounded_years() {
        use centraid_assist::ground::VaultMatch;
        let matches = vec![
            VaultMatch {
                handle: "@m1".to_owned(),
                kind: "txn".to_owned(),
                entity_id: String::new(),
                title: "Blue Bottle".to_owned(),
                detail: "merchant".to_owned(),
                overlap_words: Vec::new(),
            },
            VaultMatch {
                handle: "@m2".to_owned(),
                kind: "place".to_owned(),
                entity_id: String::new(),
                title: "Mysuru".to_owned(),
                detail: String::new(),
                overlap_words: Vec::new(),
            },
            VaultMatch {
                handle: "@m3".to_owned(),
                kind: "album".to_owned(),
                entity_id: "0102030405060708090a0b0c0d0e0f01".to_owned(),
                title: "Goa".to_owned(),
                detail: String::new(),
                overlap_words: Vec::new(),
            },
        ];
        let g = compile_gbnf(
            AssistSchema::compiled(),
            &LexedTurn::extract("add brunch on new year's day", &[], None),
            &[],
            None,
            &matches,
        );
        assert!(gbnf_accepts(&g, &select_where("*", "txn", "about(@m1)")));
        assert!(gbnf_accepts(
            &g,
            &select_where("*", "txn", "NOT about(@m1)")
        ));
        assert!(gbnf_accepts(
            &g,
            &select_where("*", "photo", "album_id = ref(@m3)")
        ));
        assert!(!gbnf_accepts(
            &g,
            &select_where("*", "photo", "album_id = ref(@m2)")
        ));
        assert!(gbnf_accepts(
            &g,
            &select_where("*", "photo", "place_id = ref(@m2)")
        ));
        assert!(!gbnf_accepts(&g, &select_where("*", "txn", "about(@m4)")));
        assert!(gbnf_accepts(
            &g,
            "do(event.add(title='Brunch', starts=at('new year')))"
        ));
        assert!(!gbnf_accepts(
            &g,
            "do(event.add(title='Brunch', starts=at('1970-01-01')))"
        ));
        let g_float = compile_gbnf(
            AssistSchema::compiled(),
            &LexedTurn::extract("show top 2.5 notes", &[], None),
            &[],
            None,
            &[],
        );
        let notes_q = select_cols("*", "note");
        assert!(!gbnf_accepts(&g_float, &format!("{notes_q} LIMIT 2.5")));
        assert!(gbnf_accepts(&g_float, &format!("{notes_q} LIMIT 3")));
    }
}
