//! THE DOOR OVER AN OPEN VAULT: the only `MATCH` statements in the workspace.
//!
//! One statement shape, over the vault's one index, in two tiers:
//!
//! ```sql
//! WITH hits(n, tier, rank) AS (
//!   -- tier 0: the words are in the TITLE. Uncapped: a title match is what a
//!   -- member typed a name for, and there are few of them.
//!   SELECT search.rowid, 0, search.rank FROM ix.search JOIN entity e ON e.n = search.rowid
//!    WHERE search MATCH '{title} : (expr)' AND search.rank MATCH 'bm25(2.0, 1.0)' AND <filters>
//!   UNION ALL
//!   -- tier 1: everything else that matches, the NEWEST 500 by rowid. The filters
//!   -- are inside the cap, so a one-kind search is not starved by other kinds.
//!   -- (`query` reads these as STAGES, one statement each: stage 0 is tier 0,
//!   -- stage k the k-th slab of 500, `LIMIT 500 OFFSET 500*(k-1)`, read only when
//!   -- the stage before it did not fill the window; `query_each` reads slab 1.)
//!   SELECT * FROM (
//!     SELECT search.rowid, 1, search.rank FROM ix.search JOIN entity e ON e.n = search.rowid
//!      WHERE search MATCH '(expr) NOT ({title} : (expr))' AND search.rank MATCH ... AND <filters>
//!      ORDER BY search.rowid DESC LIMIT 500)
//! )
//! SELECT e.id, e.kind, e.title, hits.tier, hits.rank
//!   FROM hits JOIN entity e ON e.n = hits.n
//!  [WHERE (hits.tier, hits.rank, e.id) > (?, ?, ?)]
//!  ORDER BY hits.tier, hits.rank, e.id LIMIT ?
//! ```
//!
//! A third leg reads what an item said in an EARLIER VERSION (`search_past`, #1185), for the
//! items that do not match now: the newest [`TAIL_ROWS`] matching versions (the cap counts the
//! versions the index yields, before the two tests below, so the work is bounded by it), each
//! kept only when it is the item's newest matching version and the live index does not match the
//! item. The row is the live item once, with a tier of [`EARLIER_STAGE`] or more.
//!
//! `<filters>` is `e.deleted_at IS NULL AND e.kind IN (...)`
//! and `e.id NOT IN (...)` when the caller excludes ids.
//!
//! Five things in it are load-bearing and none is decoration:
//!
//! * **The tiers are what makes a prefix search affordable.** A two-letter prefix
//!   in a vault of years matches tens of thousands of entities; ranking all of
//!   them is what made a keystroke cost seconds. The tail is capped at the
//!   newest [`TAIL_ROWS`] matches (a page that reaches its end reads the next slab) and streams from the index in rowid order (see
//!   "The plan" below), so a keystroke reads those and stops. A title match is
//!   always answered, whatever its age, and ahead of every other match.
//! * **The tiers cannot overlap.** Tier 1 asks FTS5 for the words anywhere
//!   `NOT` in the title, so an entity is in one tier only and the cap counts
//!   only rows that could appear.
//! * **The join is the kind and the trash filter.** The index is keyed by
//!   `entity.n` and holds no kind and no state; the writer deletes a trashed
//!   entity's row at commit, and `e.deleted_at IS NULL` is the door's belt to
//!   that brace, visible to a reader.
//! * **The keyset is a row value.** `(tier, rank, id) > (?, ?, ?)` continues the
//!   ordered walk. The id is in the key because two entities can score
//!   identically, and keyed on the score alone a page boundary silently repeats
//!   or drops one. The cursor's sort key spells the tier and the rank
//!   (`1:-2.5`).
//! * **The rank is NEGATIVE and ascending is best-first, and it is weighted by
//!   the query, not by the index.** FTS5's `rank` is bm25 negated, so `ORDER BY
//!   rank` puts the best match first. `search.rank MATCH 'bm25(2.0, 1.0)'` is
//!   FTS5's rank override: a word in a title weighs twice a word in a body. The
//!   weights are not a row in the index's `_config`, because a vault built by
//!   replaying `contracts/schema/vault-ddl.sql` has no such row and would rank
//!   differently from a founded one.
//!
//! ## The plan
//!
//! `EXPLAIN QUERY PLAN` of the tail leg reads the index as a virtual-table scan
//! that FTS5 itself orders by rowid descending (`ORDER BY search.rowid DESC` is
//! handed to the module, which walks its doclists backwards), joined to `entity`
//! by its `n` index, with no `USE TEMP B-TREE FOR ORDER BY` inside the leg:
//! `LIMIT 500` ends the walk at the 500th surviving row, which is the whole point
//! of the cap. A test (`the_tail_leg_streams_the_index_and_does_not_sort_its_matches`)
//! keeps that true: a plan that sorted every match would make the cap a cosmetic.
//!
//! This door searches the personal vault. First-party apps share its trust
//! boundary, and the index excludes sealed values regardless of the caller.

use std::collections::HashSet;

use crate::page::{Page, PageCursor, PageRequest, page_of, probe_limit};
use centraid_domain::spelling::{
    fragment_is_read, near_words_close, rank_order, try_correct_words, words,
};
use centraid_vault::index::SEARCHABLE;
use centraid_vault::model::Kind;
use centraid_vault::words::Words;
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension};

use crate::matching::{match_expression, title_expression};
use crate::snippet::snippet_of;
use crate::{
    Answer, EachRequest, MAX_MATCH_ROWS, Principal, Search, SearchError, SearchRequest,
    THIN_ANSWER, Target,
};

/// The rank function the query carries: a word in a title weighs twice a word
/// in a body. One weight per index column, `title` then `body`.
const RANK_FUNCTION: &str = "bm25(2.0, 1.0)";

/// How many matches outside the title one search ranks: the newest by rowid,
/// the filters (kind, trash, unlabelled, excluded ids) applied before the count.
///
/// A prefix of two letters matches a large share of a vault of years; the
/// member is looking for something recent far more often than for the best
/// bm25 score among forty thousand rows, and ranking all of them is what cost
/// seconds a keystroke. A match in a TITLE is not capped (tier 0).
pub const TAIL_ROWS: usize = 500;

/// The stage number the earlier-version slabs count from: stage `EARLIER_STAGE + k` (k from one) is the
/// `k`-th slab of items found only by what they said before, after every live stage. A hit whose
/// tier is at least this is "in an earlier version".
pub const EARLIER_STAGE: i64 = 1_000_000;

/// The door, over a connection to a vault and its vocabulary query handle.
pub struct SqliteDoor<'connection> {
    connection: &'connection Connection,
    /// Bounded query handle over `ix.search_vocab`, which [`Search::correct`] reads.
    words: &'connection Words,
}

impl<'connection> SqliteDoor<'connection> {
    /// Open the door, checking the file carries the index, document tables, and vocabulary.
    ///
    /// # Errors
    /// [`SearchError::IndexUnusable`] for a file missing the required index tables:
    /// not a vault this build founded.
    pub fn open(
        connection: &'connection Connection,
        words: &'connection Words,
    ) -> Result<Self, SearchError> {
        let attached = connection
            .prepare("PRAGMA database_list")
            .and_then(|mut statement| {
                statement
                    .query_map([], |row| row.get::<_, String>(1))?
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .map_err(|error| SearchError::Sqlite(error.to_string()))?;
        if !attached.iter().any(|schema| schema == "ix") {
            let is_vault = connection
                .query_row(
                    "SELECT EXISTS (SELECT 1 FROM main.sqlite_master
                                    WHERE type = 'table' AND name = 'entity')",
                    [],
                    |row| row.get::<_, bool>(0),
                )
                .map_err(|error| SearchError::Sqlite(error.to_string()))?;
            if is_vault {
                return Err(SearchError::Sqlite(
                    "the vault's index file is not attached as `ix`".to_owned(),
                ));
            }
            return Err(SearchError::IndexUnusable {
                detail: "the index file is not attached".to_owned(),
            });
        }
        for table in ["search", "search_vocab", "search_doc", "search_past_doc"] {
            let held: i64 = connection
                .query_row(
                    "SELECT COUNT(*) FROM ix.sqlite_master WHERE name = ?1",
                    [table],
                    |row| row.get(0),
                )
                .map_err(|error| SearchError::Sqlite(error.to_string()))?;
            if held == 0 {
                return Err(SearchError::IndexUnusable {
                    detail: format!("`{table}` is not in the index file"),
                });
            }
        }
        Ok(Self { connection, words })
    }
}

/// The kinds a request names, each held to the searchable list. No kind named
/// is every searchable kind.
fn kinds_of(request_kinds: &[String]) -> Result<Vec<Kind>, SearchError> {
    let allowed = SEARCHABLE.to_vec();
    let mut kinds = Vec::new();
    for word in request_kinds {
        let kind = Kind::parse(word)
            .filter(|kind| allowed.contains(kind))
            .ok_or_else(|| SearchError::NotSearchable {
                kind: word.clone(),
                count: allowed.len(),
            })?;
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    if kinds.is_empty() {
        kinds = allowed;
    }
    Ok(kinds)
}

/// The positional parameters of one statement, in the order they were asked for.
#[derive(Default)]
struct Binds(Vec<Value>);

impl Binds {
    /// Add a value; the placeholder that names it (`?N`).
    fn push(&mut self, value: Value) -> String {
        self.0.push(value);
        format!("?{}", self.0.len())
    }

    fn text(&mut self, text: impl Into<String>) -> String {
        self.push(Value::Text(text.into()))
    }

    fn id(&mut self, id: &str) -> Result<String, SearchError> {
        let bytes = centraid_vault::id::parse_id_bytes(id)
            .map_err(|error| SearchError::Sqlite(error.to_string()))?;
        Ok(self.push(Value::Blob(bytes.to_vec())))
    }
}

/// The predicates every leg carries: not in the trash, labelled, of the kinds
/// asked, and not excluded. A row with no label is not a target, and an excluded
/// id is the caller's own contract. **Both are predicates, not a post-filter**:
/// the kit's page is the window plus one probe row, and dropping rows after that
/// row was counted makes `next` claim a continuation the caller cannot use, or
/// withhold one it is owed. A photograph with no title is labelled by the day it
/// was taken ([`centraid_vault::index::untitled_label`]).
fn filters_of(
    kinds: &[Kind],
    excluded_ids: &[String],
    binds: &mut Binds,
) -> Result<String, SearchError> {
    let kind_marks: Vec<String> = kinds.iter().map(|kind| binds.text(kind.as_str())).collect();
    let mut filters = format!(
        "e.deleted_at IS NULL AND e.kind IN ({})",
        kind_marks.join(", ")
    );
    if !excluded_ids.is_empty() {
        let marks: Vec<String> = excluded_ids
            .iter()
            .map(|id| binds.id(id))
            .collect::<Result<_, _>>()?;
        filters.push_str(&format!(" AND e.id NOT IN ({})", marks.join(", ")));
    }
    Ok(filters)
}

/// One STAGE of the walk behind [`Search::query`], as a CTE named
/// `hits(n, tier, rank)`: stage 0 is the title matches; stage `k >= 1` is the
/// `k`-th slab of [`TAIL_ROWS`] other matches, newest first by rowid, skipping the
/// `k - 1` slabs before it. The stage number is the `tier` of its rows, so the
/// cursor (`tier:rank`) says which slab a page stopped in. The first page reads
/// stage 0 and slab 1 and no further, which is the cost the cap was for; a slab
/// past it costs the matches it skips, once per page that reaches it.
fn stage_cte(
    stage: i64,
    query: &str,
    kinds: &[Kind],
    excluded_ids: &[String],
    binds: &mut Binds,
) -> Result<String, SearchError> {
    if stage >= EARLIER_STAGE {
        return past_cte(stage - EARLIER_STAGE - 1, query, kinds, excluded_ids, binds);
    }
    let rank = binds.text(RANK_FUNCTION);
    let expression = if stage == 0 {
        binds.text(title_expression(query)?)
    } else {
        binds.text(tail_expression(query)?)
    };
    let filters = filters_of(kinds, excluded_ids, binds)?;
    if stage == 0 {
        return Ok(format!(
            "hits(n, tier, rank, doc_rowid) AS (
               SELECT search.rowid, 0, search.rank, search.rowid
                 FROM ix.search JOIN entity e ON e.n = search.rowid
                WHERE search MATCH {expression} AND search.rank MATCH {rank} AND {filters})"
        ));
    }
    let cap = binds.push(Value::Integer(i64::try_from(TAIL_ROWS).unwrap_or(i64::MAX)));
    let skip = binds.push(Value::Integer(
        i64::try_from(TAIL_ROWS)
            .unwrap_or(i64::MAX)
            .saturating_mul(stage - 1),
    ));
    Ok(format!(
        "hits(n, tier, rank, doc_rowid) AS (
           SELECT * FROM (
             SELECT search.rowid, {stage}, search.rank, search.rowid
               FROM ix.search JOIN entity e ON e.n = search.rowid
              WHERE search MATCH {expression} AND search.rank MATCH {rank} AND {filters}
              ORDER BY search.rowid DESC
              LIMIT {cap} OFFSET {skip}))"
    ))
}

/// The two-tier match set of a query, as a CTE named `hits(n, tier, rank, doc_rowid)`
/// ([module docs](self)); its parameters are added to `binds`.
fn hits_cte(
    query: &str,
    kinds: &[Kind],
    excluded_ids: &[String],
    binds: &mut Binds,
) -> Result<String, SearchError> {
    let (tier_0, tier_1) = (title_expression(query)?, tail_expression(query)?);
    let (title, tail, rank) = (
        binds.text(tier_0),
        binds.text(tier_1),
        binds.text(RANK_FUNCTION),
    );
    let cap = binds.push(Value::Integer(i64::try_from(TAIL_ROWS).unwrap_or(i64::MAX)));
    let filters = filters_of(kinds, excluded_ids, binds)?;
    let earlier = past_leg(EARLIER_STAGE + 1, 0, query, kinds, excluded_ids, binds)?;
    // **THE PLAN OF THE TAIL LEG** (`EXPLAIN QUERY PLAN`, held by
    // `the_tail_leg_streams_the_index_and_does_not_sort_its_matches`): the index
    // is walked by FTS5 itself in rowid descending order, `entity` is probed by
    // its `n`, the filters are applied to each row as it arrives, and `LIMIT`
    // ends the walk at the cap; there is no temp b-tree for the order. The
    // filters sit INSIDE the cap, so a search over one kind among many does
    // not spend its 500 on the others.
    Ok(format!(
        "hits(n, tier, rank, doc_rowid) AS (
           SELECT search.rowid, 0, search.rank, search.rowid
             FROM ix.search JOIN entity e ON e.n = search.rowid
            WHERE search MATCH {title} AND search.rank MATCH {rank} AND {filters}
           UNION ALL
           SELECT * FROM (
             SELECT search.rowid, 1, search.rank, search.rowid
               FROM ix.search JOIN entity e ON e.n = search.rowid
              WHERE search MATCH {tail} AND search.rank MATCH {rank} AND {filters}
              ORDER BY search.rowid DESC
              LIMIT {cap})
           UNION ALL
           {earlier})"
    ))
}

/// The leg that finds an item by what it said in an earlier version, for the items that do not
/// match what they say now: the newest [`TAIL_ROWS`] matching versions after `slab` slabs, each
/// kept only if it is the item's newest matching version (so an item is one row, in the slab
/// of its newest match) and the live index does not match the item. The cap counts the
/// versions the index yields, before those two tests, so the work is bounded by the cap and
/// not by how many items also match now. Its rows carry tier `tier`, which says "in an earlier
/// version" and which slab ([`EARLIER_STAGE`]).
fn past_leg(
    tier: i64,
    slab: i64,
    query: &str,
    kinds: &[Kind],
    excluded_ids: &[String],
    binds: &mut Binds,
) -> Result<String, SearchError> {
    let expression = binds.text(match_expression(query)?);
    let rank = binds.text(RANK_FUNCTION);
    let filters = filters_of(kinds, excluded_ids, binds)?;
    let cap = binds.push(Value::Integer(i64::try_from(TAIL_ROWS).unwrap_or(i64::MAX)));
    let skip = binds.push(Value::Integer(
        i64::try_from(TAIL_ROWS)
            .unwrap_or(i64::MAX)
            .saturating_mul(slab),
    ));
    Ok(format!(
        "SELECT d.entity_n, {tier}, p.rank, p.rid FROM (
           SELECT search_past.rowid AS rid, search_past.rank AS rank
             FROM ix.search_past
            WHERE search_past MATCH {expression} AND search_past.rank MATCH {rank}
            ORDER BY search_past.rowid DESC
            LIMIT {cap} OFFSET {skip}) p
           CROSS JOIN ix.search_past_doc d ON d.rowid = p.rid
           CROSS JOIN entity e ON e.n = d.entity_n
          WHERE {filters}
            AND NOT EXISTS (SELECT 1 FROM ix.search WHERE search.rowid = d.entity_n AND search MATCH {expression})
            AND NOT EXISTS (SELECT 1 FROM ix.search_past_doc d2
                              JOIN ix.search_past q ON q.rowid = d2.rowid
                             WHERE d2.entity_n = d.entity_n
                               AND d2.revision_seq > d.revision_seq
                               AND search_past MATCH {expression})"
    ))
}

/// One slab of the earlier-version stage as a CTE named `hits(n, tier, rank, doc_rowid)`; `slab`
/// counts from zero.
fn past_cte(
    slab: i64,
    query: &str,
    kinds: &[Kind],
    excluded_ids: &[String],
    binds: &mut Binds,
) -> Result<String, SearchError> {
    let leg = past_leg(
        EARLIER_STAGE + slab + 1,
        slab,
        query,
        kinds,
        excluded_ids,
        binds,
    )?;
    Ok(format!("hits(n, tier, rank, doc_rowid) AS ({leg})"))
}

/// The tier-1 expression: the words anywhere, and not all in the title (those
/// are tier 0's).
fn tail_expression(query: &str) -> Result<String, SearchError> {
    let all = match_expression(query)?;
    Ok(format!("({all}) NOT ({})", title_expression(query)?))
}

/// What a hit's cursor says: its tier and rank.
fn cursor_key(tier: i64, rank: f64) -> String {
    let rank = if rank == 0.0 { 0.0 } else { rank };
    format!("{tier}:{rank}")
}

fn parse_cursor_key(key: &str) -> Result<(i64, f64), SearchError> {
    let parsed = key
        .split_once(':')
        .and_then(|(tier, rank)| Some((tier.parse::<i64>().ok()?, rank.parse::<f64>().ok()?)));
    let Some((tier, rank)) = parsed.filter(|(tier, rank)| {
        (*tier == 0 || *tier == 1 || *tier > EARLIER_STAGE) && rank.is_finite()
    }) else {
        return Err(SearchError::Sqlite(format!(
            "a search cursor's sort key is a valid tier and finite rank (`1:-2.5`), and `{key}` is not"
        )));
    };
    Ok((tier, rank))
}

type Hit = (String, String, String, i64, f64, i64);

impl SqliteDoor<'_> {
    /// Excerpt the indexed plain text around `tokens` in one lookup against `ix.search_doc` or
    /// `ix.search_past_doc`; empty when the hit was on the title alone.
    fn snippet(
        &self,
        doc_rowid: i64,
        tokens: &[String],
        earlier: bool,
    ) -> Result<String, SearchError> {
        if earlier {
            let row: Option<(String, String)> = self
                .connection
                .prepare_cached("SELECT title, body FROM ix.search_past_doc WHERE rowid = ?1")
                .map_err(|error| SearchError::Sqlite(error.to_string()))?
                .query_row([doc_rowid], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()
                .map_err(|error| SearchError::Sqlite(error.to_string()))?;
            return Ok(row
                .and_then(|(title, body)| snippet_of(&format!("{title}\n{body}"), tokens))
                .unwrap_or_default());
        }
        let body: Option<String> = self
            .connection
            .prepare_cached("SELECT body FROM ix.search_doc WHERE rowid = ?1")
            .map_err(|error| SearchError::Sqlite(error.to_string()))?
            .query_row([doc_rowid], |row| row.get(0))
            .optional()
            .map_err(|error| SearchError::Sqlite(error.to_string()))?;
        Ok(body
            .and_then(|text| snippet_of(&text, tokens))
            .unwrap_or_default())
    }

    fn hits(&self, sql: &str, binds: Binds) -> Result<Vec<Hit>, SearchError> {
        let mut statement =
            self.connection
                .prepare_cached(sql)
                .map_err(|error| SearchError::IndexUnusable {
                    detail: error.to_string(),
                })?;
        statement
            .query_map(rusqlite::params_from_iter(binds.0), |row| {
                Ok((
                    centraid_vault::id::get_id(row, 0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                ))
            })
            .map_err(|error| SearchError::Sqlite(error.to_string()))?
            .collect::<Result<_, _>>()
            .map_err(|error| SearchError::Sqlite(error.to_string()))
    }

    /// The rows of one window and its probe: the title matches, then the slabs of
    /// the tail in turn ([`stage_cte`]), each ordered by `(rank, id)` and each
    /// read only when the stage before it did not fill the window. A cursor
    /// resumes in its own stage, past its own `(rank, id)`.
    ///
    /// A slab that is not full ends the walk with the next stage's empty answer,
    /// a read of the few matches it holds; no slab is read twice.
    fn walk(
        &self,
        request: &SearchRequest,
        kinds: &[Kind],
        after: Option<(i64, f64, &String)>,
        probe_rows: usize,
    ) -> Result<Vec<Hit>, SearchError> {
        let mut hits: Vec<Hit> = Vec::new();
        let resumed = after.map_or(0, |(tier, _, _)| tier);
        let mut stage = resumed;
        while hits.len() < probe_rows {
            let mut binds = Binds::default();
            let cte = stage_cte(
                stage,
                &request.query,
                kinds,
                &request.excluded_ids,
                &mut binds,
            )?;
            let mut keyset = String::new();
            if let Some((_, rank, id)) = after.filter(|_| stage == resumed) {
                let (rank, id) = (binds.push(Value::Real(rank)), binds.id(id)?);
                keyset = format!("WHERE (hits.rank, e.id) > ({rank}, {id})");
            }
            let limit = binds.push(Value::Integer(
                i64::try_from(probe_rows - hits.len()).unwrap_or(i64::MAX),
            ));
            let sql = format!(
                "WITH {cte}
                 SELECT e.id, e.kind, e.title, hits.tier, hits.rank, hits.doc_rowid
                   FROM hits CROSS JOIN entity e ON e.n = hits.n
                   {keyset}
                  ORDER BY hits.rank, e.id
                  LIMIT {limit}"
            );
            let rows = self.hits(&sql, binds)?;
            // A slab read whole and found empty is the end of the tail; one read
            // past a cursor may only be the end of that slab. The live tail's end is the
            // start of the items found only by what they said before.
            if stage > 0 && rows.is_empty() && stage > resumed {
                if stage >= EARLIER_STAGE {
                    break;
                }
                stage = EARLIER_STAGE + 1;
                continue;
            }
            hits.extend(rows);
            stage += 1;
        }
        Ok(hits)
    }

    fn target(
        &self,
        hit: &Hit,
        tokens: &[String],
        with_snippet: bool,
    ) -> Result<Target, SearchError> {
        let (id, kind, title, tier, _, doc_rowid) = hit;
        let earlier = *tier >= EARLIER_STAGE;
        // A photograph with no title is answered under the day it was taken.
        let title = match Kind::parse(kind) {
            Some(parsed) if title.is_empty() => {
                centraid_vault::index::untitled_label(self.connection, id, parsed)
                    .map_err(|error| SearchError::Sqlite(error.to_string()))?
                    .unwrap_or_else(|| title.clone())
            }
            _ => title.clone(),
        };
        Ok(Target {
            subtitle: kind.replace('_', " "),
            entity: kind.clone(),
            id: id.clone(),
            title,
            snippet: if with_snippet {
                self.snippet(*doc_rowid, tokens, earlier)?
            } else {
                String::new()
            },
            in_earlier_version: earlier,
        })
    }
}

fn vocab_unusable(error: impl std::fmt::Display) -> SearchError {
    SearchError::IndexUnusable {
        detail: format!("`search_vocab` is not usable: {error}"),
    }
}

impl SqliteDoor<'_> {
    /// The query with its mistyped words replaced by words the vault holds in `ix.search_vocab`.
    ///
    /// `filling` is the pass over a thin, non-empty exact answer ([`Search::correct_thin`]):
    /// there a word the vault holds as a whole word in fewer than [`THIN_ANSWER`]
    /// documents is corrected too, when a candidate holds more documents than it.
    /// A word held only as the start of longer words (still being typed) is never
    /// corrected on that pass.
    fn corrected(&self, query: &str, filling: bool) -> Result<Option<String>, SearchError> {
        try_correct_words(query, |folded| {
            let known = self
                .words
                .has_prefix(self.connection, folded)
                .map_err(vocab_unusable)?;
            if known {
                if !filling {
                    return Ok(None);
                }
                let own = self
                    .words
                    .docs_of(self.connection, folded)
                    .map_err(vocab_unusable)?;
                if own == 0 || own >= THIN_ANSWER as u64 {
                    return Ok(None);
                }
                return self.best_near(folded, own);
            }
            self.best_near(folded, 0)
        })
    }

    fn best_near(&self, folded: &str, beat: u64) -> Result<Option<String>, SearchError> {
        let same = self
            .words
            .close_same_first(self.connection, folded)
            .map_err(vocab_unusable)?;
        let same_matched = filter_close(folded, &same);
        if !same_matched.is_empty() {
            return Ok(pick_best(same_matched, beat));
        }

        let other = self
            .words
            .close_other_first(self.connection, folded)
            .map_err(vocab_unusable)?;
        let other_matched = filter_close(folded, &other);
        if !other_matched.is_empty() {
            return Ok(pick_best(other_matched, beat));
        }

        if !fragment_is_read(folded) {
            return Ok(None);
        }
        let inside = self
            .words
            .containing(self.connection, folded)
            .map_err(vocab_unusable)?;
        Ok(pick_best(
            inside.iter().map(|(term, docs)| (term.as_str(), *docs)),
            beat,
        ))
    }
}

fn filter_close<'a>(folded: &str, raw: &'a [(String, u64)]) -> Vec<(&'a str, u64)> {
    let matched: HashSet<&str> = near_words_close(folded, raw.iter().map(|(w, _)| w.as_str()))
        .into_iter()
        .collect();
    raw.iter()
        .filter(|(w, _)| matched.contains(w.as_str()))
        .map(|(w, d)| (w.as_str(), *d))
        .collect()
}

fn pick_best<'a>(
    candidates: impl IntoIterator<Item = (&'a str, u64)>,
    beat: u64,
) -> Option<String> {
    let mut best: Option<(&str, u64)> = None;
    for (candidate, docs) in candidates {
        if docs > beat
            && best
                .is_none_or(|held| rank_order((candidate, docs), held) == std::cmp::Ordering::Less)
        {
            best = Some((candidate, docs));
        }
    }
    best.map(|(word, _)| word.to_owned())
}

/// The statement behind [`Search::query_each`] and its parameters.
fn each_statement(request: &EachRequest, kinds: &[Kind]) -> Result<(String, Binds), SearchError> {
    let mut binds = Binds::default();
    let cte = hits_cte(&request.query, kinds, &request.excluded_ids, &mut binds)?;
    let per_kind = binds.push(Value::Integer(
        i64::try_from(request.per_kind).unwrap_or(i64::MAX),
    ));
    let sql = format!(
        "WITH {cte}
         SELECT id, kind, title, tier, rank, doc_rowid FROM (
           SELECT e.id, e.kind, e.title, hits.tier AS tier, hits.rank AS rank,
                  hits.doc_rowid AS doc_rowid,
                  row_number() OVER (
                    PARTITION BY e.kind ORDER BY hits.tier, hits.rank, e.id) AS place
             FROM hits CROSS JOIN entity e ON e.n = hits.n)
          WHERE place <= {per_kind}
          ORDER BY kind, place"
    );
    Ok((sql, binds))
}

impl Search for SqliteDoor<'_> {
    fn query(
        &self,
        _principal: &Principal,
        request: &SearchRequest,
    ) -> Result<Answer, SearchError> {
        let kinds = kinds_of(&request.kinds)?;
        // Compiled before the window is read, so a query with nothing to search
        // is refused whatever its window.
        match_expression(&request.query)?;

        // BOTH CLAMPS, and the answer reports the one that applied. The kit's
        // probe is the window plus one: the only thing separating "the window
        // filled" from "the rows ended here".
        let window = request.page.limit.min(MAX_MATCH_ROWS);
        let clamped = PageRequest {
            limit: window,
            after: request.page.after.clone(),
        };
        let probe_rows = probe_limit(&clamped)?;

        let after = clamped
            .after
            .as_ref()
            .map(|after| {
                parse_cursor_key(&after.sort_key).map(|(tier, rank)| (tier, rank, &after.pk))
            })
            .transpose()?;
        let hits = self.walk(request, &kinds, after, probe_rows)?;

        // The snippet is excerpted from the text the entity was indexed from;
        // only the window's own rows are read, never the probe's.
        let tokens = words(&request.query);
        let mut fetched: Vec<(Target, i64, f64)> = Vec::with_capacity(hits.len());
        for (index, hit) in hits.iter().enumerate() {
            fetched.push((self.target(hit, &tokens, index < window)?, hit.3, hit.4));
        }

        let page = page_of(fetched, &clamped, |(target, tier, rank)| {
            Ok(PageCursor {
                sort_key: cursor_key(*tier, *rank),
                pk: target.id.clone(),
            })
        })?;
        Ok(Answer::Data {
            page: Page {
                rows: page.rows.into_iter().map(|(target, _, _)| target).collect(),
                next: page.next,
            },
            window,
        })
    }

    /// Several kinds in ONE statement: the same two-tier match set, then at most
    /// `per_kind` rows of each kind by `row_number() OVER (PARTITION BY e.kind
    /// ORDER BY tier, rank, id)`.
    ///
    /// The cap of [`TAIL_ROWS`] counts across the kinds asked, so a kind whose
    /// only matches are in a body and older than the newest 500 matches of the
    /// kinds beside it is not answered; a match in a title always is.
    fn query_each(
        &self,
        _principal: &Principal,
        request: &EachRequest,
    ) -> Result<Vec<Target>, SearchError> {
        let kinds = kinds_of(&request.kinds)?;
        match_expression(&request.query)?;
        let (sql, binds) = each_statement(request, &kinds)?;
        let hits = self.hits(&sql, binds)?;
        let tokens = words(&request.query);
        // The kinds come back in the order the request named them.
        let mut targets = Vec::with_capacity(hits.len());
        for kind in &kinds {
            for hit in hits.iter().filter(|hit| hit.1 == kind.as_str()) {
                targets.push(self.target(hit, &tokens, true)?);
            }
        }
        Ok(targets)
    }

    /// The correction: the words of `query` the index does not hold, replaced
    /// by the words it does. `None` when no word changed.
    ///
    /// The word list is the one index's, so the kinds named only have to be
    /// searchable. A sealed secret is never indexed, so the list holds no word of
    /// one.
    fn correct(
        &self,
        _principal: &Principal,
        entities: &[&str],
        query: &str,
    ) -> Result<Option<String>, SearchError> {
        kinds_of(
            &entities
                .iter()
                .map(|word| (*word).to_owned())
                .collect::<Vec<_>>(),
        )?;
        self.corrected(query, false)
    }

    fn correct_thin(
        &self,
        _principal: &Principal,
        entities: &[&str],
        query: &str,
    ) -> Result<Option<String>, SearchError> {
        kinds_of(
            &entities
                .iter()
                .map(|word| (*word).to_owned())
                .collect::<Vec<_>>(),
        )?;
        self.corrected(query, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_nobody_searches_is_refused_by_name_and_none_means_all() {
        for word in ["locker.item", "flag", "account", "calendar", "nonsense"] {
            assert!(
                matches!(
                    kinds_of(&[word.to_owned()]),
                    Err(SearchError::NotSearchable { .. })
                ),
                "{word}"
            );
        }
        assert_eq!(kinds_of(&[]).expect("all").len(), SEARCHABLE.len());
        assert_eq!(
            kinds_of(&["note".to_owned(), "note".to_owned()]).expect("one"),
            vec![Kind::Note]
        );
    }

    #[test]
    fn locker_items_are_searchable_by_name_and_by_default() {
        assert!(kinds_of(&["locker_item".to_owned()]).is_ok());
        assert!(
            kinds_of(&["note".to_owned(), "locker_item".to_owned()])
                .expect("two")
                .contains(&Kind::LockerItem)
        );
        assert!(kinds_of(&[]).expect("all").contains(&Kind::LockerItem));
    }

    /// THE CAP IS NOT COSMETIC: the tail leg is walked by FTS5 in rowid
    /// descending order (`INDEX 192` is `ORDER_ROWID | ORDER_DESC`, the order
    /// handed to the module) and nothing inside the leg sorts, so `LIMIT` ends
    /// the walk. The final `USE TEMP B-TREE` orders the at most
    /// `title matches + TAIL_ROWS` rows the legs produced, and is outside it.
    #[test]
    fn the_tail_leg_streams_the_index_and_does_not_sort_its_matches() {
        let dir = tempfile::tempdir().expect("a directory");
        let vault = centraid_vault::Vault::create(dir.path().join("vault.db")).expect("a vault");
        vault.found("Search", "Ada").expect("founded");
        let plan: Vec<(i64, i64, String)> = vault
            .read(|connection| {
                let mut binds = Binds::default();
                let cte = hits_cte("ca", &[Kind::Note], &[], &mut binds).expect("compiles");
                let sql = format!(
                    "EXPLAIN QUERY PLAN WITH {cte}
                     SELECT e.id, e.kind, e.title, hits.tier, hits.rank
                       FROM hits JOIN entity e ON e.n = hits.n
                      ORDER BY hits.tier, hits.rank, e.id LIMIT 5"
                );
                let mut statement = connection.prepare(&sql)?;
                Ok(statement
                    .query_map(rusqlite::params_from_iter(binds.0), |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(3)?))
                    })?
                    .collect::<rusqlite::Result<Vec<_>>>()?)
            })
            .expect("explains");
        let detail = |needle: &str| plan.iter().find(|(_, _, text)| text.contains(needle));
        assert!(
            detail("SCAN ix.search VIRTUAL TABLE INDEX 192:").is_some(),
            "the tail leg is not ordered by the index: {plan:?}"
        );
        let (tail, _, _) = detail("CO-ROUTINE (subquery-").expect("the tail leg is a subquery");
        assert!(
            plan.iter()
                .all(|(_, parent, text)| !(parent == tail && text.contains("TEMP B-TREE"))),
            "the tail leg sorts its matches: {plan:?}"
        );
    }

    /// The per-kind statement reads the index twice, once per tier, and the earlier-version
    /// index once, newest first and capped like the tail (`search_past`'s walk streams in rowid
    /// order and stops at the cap), probing the live index by rowid and the earlier index by
    /// the item's rowid range for each version it yields; it probes `entity` by its key; the
    /// window function orders the rows the tiers produced and nothing else.
    #[test]
    fn the_per_kind_statement_reads_the_index_once_per_tier() {
        let dir = tempfile::tempdir().expect("a directory");
        let vault = centraid_vault::Vault::create(dir.path().join("vault.db")).expect("a vault");
        vault.found("Search", "Ada").expect("founded");
        let request = EachRequest::new(
            [Kind::Note, Kind::Person].map(|kind| kind.as_str().to_owned()),
            "ca",
            8,
        );
        let (sql, binds) = each_statement(&request, &[Kind::Note, Kind::Person]).expect("compiles");
        let plan: Vec<String> = vault
            .read(|connection| {
                let mut statement = connection.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
                Ok(statement
                    .query_map(rusqlite::params_from_iter(binds.0), |row| row.get(3))?
                    .collect::<rusqlite::Result<Vec<String>>>()?)
            })
            .expect("explains");
        let scans = |needle: &str| plan.iter().filter(|text| text.contains(needle)).count();
        assert_eq!(
            scans("SCAN ix.search VIRTUAL TABLE INDEX 192:"),
            1,
            "{plan:?}"
        );
        assert_eq!(
            scans("SCAN ix.search VIRTUAL TABLE INDEX 0:rM"),
            1,
            "{plan:?}"
        );
        assert_eq!(
            scans("SCAN ix.search_past VIRTUAL TABLE INDEX 192:"),
            1,
            "{plan:?}"
        );
        // The two probes of the earlier leg: the live index by the item's rowid, and the
        // earlier index above the version by `search_past_doc`'s `(entity_n, revision_seq)` index.
        assert_eq!(
            scans("SCAN ix.search VIRTUAL TABLE INDEX 0:=M"),
            1,
            "{plan:?}"
        );
        assert_eq!(scans("SCAN q VIRTUAL TABLE INDEX 0:=M"), 1, "{plan:?}");
        assert_eq!(scans("SCAN e"), 0, "{plan:?}");
    }
}
