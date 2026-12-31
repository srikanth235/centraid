use crate::matching::match_expression;
use crate::page::{Page, PageCursor, probe_limit};
use crate::{
    Answer, EachRequest, MAX_MATCH_ROWS, MatchedIn, Principal, Search, SearchError, SearchRequest,
    Target,
};
use centraid_domain::spelling::{
    eligible, near_words_close, rank_order, try_correct_words, within_one,
};
use centraid_vault::{
    index::{SEARCHABLE, kind_mask},
    model::Kind,
    words::Words,
};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::sync::{
    Arc,
    atomic::{AtomicU64, Ordering},
};

pub const TAIL_ROWS: usize = 300;
pub const IDENTITY_ROWS: usize = 200;
const MAX_SLABS_PER_PAGE: usize = 8;
pub const VM_STEP_BUDGET: u64 = 5_000_000;
const EXACT_RANK: f64 = -1e90;
const RELATION_SOURCE: &str =
    "((s.kind='note' AND l.rel='about') OR (s.kind='touch' AND l.rel='with'))";

#[derive(Clone)]
pub struct QueryControl {
    pub generation: Arc<AtomicU64>,
    pub expected: u64,
    pub steps: u64,
}

pub fn install_budget(
    connection: &mut Connection,
    control: QueryControl,
) -> Result<(), SearchError> {
    let ticks = AtomicU64::new(0);
    connection
        .progress_handler(
            1_000,
            Some(move || {
                let count = ticks.fetch_add(1_000, Ordering::Relaxed) + 1_000;
                count > control.steps
                    || control.generation.load(Ordering::Acquire) != control.expected
            }),
        )
        .map_err(sqlite)
}

#[derive(Debug, Clone, Copy, Default)]
pub struct QueryStats {
    pub identity_rows: usize,
    pub prose_rows: usize,
    pub past_rows: usize,
    pub reranked_rows: usize,
}

/// One kind's titles that start with a letter, in order: a walk of the titles' index from the last
/// one shown.
pub const STARTS_WITH: &str = "SELECT e.rowid,e.id,e.display_title,e.folded_title,e.summary_json \
     FROM ix.search_entry e INDEXED BY search_entry_title \
     WHERE e.kind=?1 AND (e.folded_title,e.rowid)>(?2,?3) AND e.folded_title<?4 \
       AND (?6=0 OR e.flags & 2=0) \
       AND NOT EXISTS(SELECT 1 FROM main.search_owed o WHERE o.n=e.rowid) \
     ORDER BY e.folded_title,e.rowid LIMIT ?5";

/// Where a one-letter search goes on from: the kind it reached and the last title shown.
#[derive(Default, Serialize, Deserialize)]
struct Started {
    kind: usize,
    title: String,
    rowid: i64,
}

pub struct SqliteDoor<'a> {
    connection: &'a Connection,
    words: &'a Words,
    stats: Cell<QueryStats>,
    indexing: bool,
}

#[derive(Default, Serialize, Deserialize)]
struct Cursor {
    identity_rank: f64,
    identity_id: i64,
    #[serde(default)]
    identity_target: i64,
    prose_id: i64,
    #[serde(default)]
    part_id: i64,
    #[serde(default)]
    part_target: i64,
    #[serde(default)]
    prose_target: i64,
    #[serde(default)]
    gram_id: i64,
    past_id: i64,
    query: String,
    #[serde(default)]
    pending: Vec<Target>,
    #[serde(default)]
    range: Option<ScoreRange>,
    #[serde(default)]
    exhausted: bool,
}

#[derive(Clone)]
struct Candidate {
    n: i64,
    id: String,
    kind: String,
    title: String,
    facets: String,
    body: String,
    context: String,
    summary: String,
    sort_at: i64,
    flags: i64,
    rank: f64,
    source: String,
    earlier: bool,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct ScoreRange {
    newest: i64,
    strongest: f64,
    weakest: f64,
}

impl ScoreRange {
    fn of<'a>(candidates: impl IntoIterator<Item = &'a Candidate>) -> Self {
        let mut range = Self {
            newest: i64::MIN,
            strongest: 0.0,
            weakest: f64::INFINITY,
        };
        for candidate in candidates {
            range.newest = range.newest.max(candidate.sort_at);
            if candidate.rank != EXACT_RANK {
                range.strongest = range.strongest.max(-candidate.rank);
                range.weakest = range.weakest.min(-candidate.rank);
            }
        }
        if !range.weakest.is_finite() {
            range.weakest = range.strongest;
        }
        range
    }
}

fn sqlite(error: rusqlite::Error) -> SearchError {
    SearchError::Sqlite(error.to_string())
}
fn kinds_of(words: &[String]) -> Result<Vec<Kind>, SearchError> {
    if words.is_empty() {
        return Ok(SEARCHABLE.to_vec());
    }
    words
        .iter()
        .map(|s| {
            Kind::parse(s)
                .filter(|k| SEARCHABLE.contains(k))
                .ok_or_else(|| SearchError::NotSearchable {
                    kind: s.clone(),
                    count: SEARCHABLE.len(),
                })
        })
        .collect()
}

impl<'a> SqliteDoor<'a> {
    pub fn open(connection: &'a Connection, words: &'a Words) -> Result<Self, SearchError> {
        let (valid,indexing)=connection.prepare_cached("WITH main_state AS MATERIALIZED (SELECT EXISTS(SELECT 1 FROM main.search_owed) behind) SELECT count(*),coalesce((SELECT ready=0 FROM ix.index_state WHERE id=1),1) OR main_state.behind FROM main_state CROSS JOIN ix.sqlite_master WHERE name IN ('search','search_entry','search_lexicon','search_gram','search_past_doc')")
            .and_then(|mut s|s.query_row([],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,bool>(1)?)))).map_err(|error|{
                let vault=connection.query_row("SELECT EXISTS(SELECT 1 FROM main.sqlite_master WHERE name='entity')",[],|r|r.get::<_,bool>(0)).unwrap_or(false);
                if vault{sqlite(error)}else{SearchError::IndexUnusable{detail:error.to_string()}}
            })?;
        if valid != 5 {
            return Err(SearchError::IndexUnusable {
                detail: "the search projection is missing".to_owned(),
            });
        }
        Ok(Self {
            connection,
            words,
            stats: Cell::default(),
            indexing,
        })
    }
    pub fn stats(&self) -> QueryStats {
        self.stats.get()
    }
    pub fn indexing(&self) -> Result<bool, SearchError> {
        Ok(self.indexing)
    }
    fn expression(
        &self,
        request: &SearchRequest,
        kinds: &[Kind],
        fields: &str,
    ) -> Result<String, SearchError> {
        let mut scope = kinds
            .iter()
            .map(|k| format!("\"k_{}\" OR \"x_{}\"", k.as_str(), k.as_str()))
            .collect::<Vec<_>>()
            .join(" OR ");
        if request.include_metrics {
            scope.push_str(" OR \"k_metric\"");
        }
        let mut expression = format!(
            "{{scope}}:({scope}) AND ({{{fields}}}:({}))",
            if request.mode == crate::SearchMode::Any {
                crate::matching::disjunctive_expression(&request.query)?
            } else {
                match_expression(&request.query)?
            }
        );
        if notes_scope(request) {
            expression = format!("({expression}) NOT {{scope}}:s_journal");
        }
        Ok(expression)
    }
    fn history_expression(
        &self,
        request: &SearchRequest,
        kinds: &[Kind],
    ) -> Result<String, SearchError> {
        let mut expression = self.expression(request, kinds, "title facets body context")?;
        for kind in kinds {
            expression = expression.replace(&format!(" OR \"x_{}\"", kind.as_str()), "");
        }
        Ok(expression)
    }
    fn candidates(
        &self,
        request: &SearchRequest,
        kinds: &[Kind],
        cursor: &Cursor,
    ) -> Result<(Vec<Candidate>, Cursor, bool), SearchError> {
        let short = self.expression(request, kinds, "title facets")?;
        let identity = format!("({short}) NOT {{scope}}:c_inherited");
        let prose = format!(
            "({}) NOT ({short})",
            self.expression(request, kinds, "title facets body context")?
        );
        let mut next = Cursor {
            query: cursor.query.clone(),
            gram_id: cursor.gram_id,
            ..Cursor::default()
        };
        let kind_list = sql_kinds(kinds, request.include_metrics);
        let exact_title = centraid_ontology::text::fold_like_index(request.query.trim());
        let journal = notes_scope(request);
        let mut found = Vec::new();
        let mut more = false;
        let mut identity_used = 0;
        for (expression, cap, identity_leg) in
            [(&identity, IDENTITY_ROWS, true), (&prose, TAIL_ROWS, false)]
        {
            let seek = if identity_leg {
                "AND (rank > ?2 OR (rank = ?2 AND (rowid > ?3 OR (rowid = ?3 AND ?6>0)))) ORDER BY rank"
            } else {
                "AND (rowid < ?3 OR (rowid = ?3 AND ?6>0)) ORDER BY rowid DESC"
            };
            let boundary = if identity_leg {
                cursor.identity_id
            } else {
                cursor.prose_id
            };

            let boundary = if boundary == 0 && !identity_leg {
                i64::MAX
            } else {
                boundary
            };
            let part_boundary = cursor.part_id;
            let full = self.expression(request, kinds, "title facets body context")?;
            let rank_boundary = cursor.identity_rank;
            let target_boundary = if identity_leg {
                cursor.identity_target
            } else {
                cursor.prose_target
            };
            let expanded_order = if identity_leg {
                "rank,rid,n"
            } else {
                "rid DESC,n"
            };
            let expanded_last = if identity_leg {
                "rank DESC,rid DESC,n DESC"
            } else {
                "rid,n DESC"
            };
            let raw = if identity_leg {
                format!(
                    "exact AS MATERIALIZED (
                    SELECT rowid, {EXACT_RANK:e} AS rank FROM search_entry e
                    WHERE folded_title=?8 AND kind IN ({kind_list}) AND (NOT ?7 OR flags & 2=0)
                      AND NOT EXISTS (SELECT 1 FROM main.search_owed o WHERE o.n=e.rowid)
                      AND ({EXACT_RANK:e}>?2 OR ({EXACT_RANK:e}=?2 AND (rowid>?3 OR (rowid=?3 AND ?6>0))))
                    ORDER BY rowid LIMIT ?4),
                  raw AS MATERIALIZED (
                    SELECT rowid,rank FROM exact
                    UNION ALL SELECT rowid,rank FROM (
                        SELECT rowid,rank FROM ix.search WHERE search MATCH ?1
                          AND rank MATCH 'bm25(0,10,5,1.5,0.5)'
                          AND NOT EXISTS(SELECT 1 FROM search_entry e WHERE e.rowid=search.rowid
                            AND e.folded_title=?8 AND e.kind IN ({kind_list}))
                          {seek} LIMIT (?4-(SELECT count(*) FROM exact))))"
                )
            } else {
                format!(
                    "raw AS MATERIALIZED (
                        SELECT rowid,rank FROM (SELECT rowid,rank FROM ix.search
                            WHERE search MATCH ?1 AND rank MATCH 'bm25(0,10,5,1.5,0.5)' AND rowid>0
                            {seek} LIMIT (?4/2))
                        UNION ALL SELECT rowid,rank FROM (SELECT rowid,rank FROM ix.search
                            WHERE search MATCH ?1 AND rank MATCH 'bm25(0,10,5,1.5,0.5)' AND rowid<0
                              AND (rowid<{part_boundary} OR (rowid={part_boundary} AND {part_target}>0))
                            ORDER BY rowid DESC LIMIT (?4/2)))",
                    part_target=cursor.part_target
                )
            };
            let last_part = if identity_leg {
                "0".to_owned()
            } else {
                format!("coalesce((SELECT min(rowid) FROM raw WHERE rowid<0),{part_boundary})")
            };
            let last_source = if identity_leg {
                "coalesce((SELECT rowid FROM raw ORDER BY rank DESC,rowid DESC LIMIT 1),?3)"
            } else {
                "coalesce((SELECT min(rowid) FROM raw WHERE rowid>0),?3)"
            };
            // Start at the bounded matches. A target-first plan repeats both MATCH probes for every unrelated entry.
            let expanded = if request.include_related {
                format!("SELECT s.rowid n,s.id,s.kind,s.display_title,s.facets,s.match_body,s.context_text,s.match_summary,s.sort_at,s.flags,s.rank,'' source,s.rid FROM sources s
                UNION ALL SELECT t.rowid,t.id,t.kind,t.display_title,t.facets,s.match_body,s.context_text,t.summary_json,t.sort_at,t.flags,s.rank,s.display_title,s.rid FROM sources s CROSS JOIN main.edge l ON l.from_id=s.id AND {RELATION_SOURCE} CROSS JOIN search_entry t ON t.id=l.to_id WHERE t.kind!='locker_item' AND NOT EXISTS(SELECT 1 FROM main.search_owed o WHERE o.n=t.rowid) AND s.rid=(SELECT rowid FROM search WHERE search MATCH (?5||' AND {{scope}}:r_'||t.rowid) ORDER BY rowid DESC LIMIT 1) AND NOT EXISTS(SELECT 1 FROM search WHERE search MATCH (?5||' AND {{scope}}:e_'||t.rowid))")
            } else {
                "SELECT s.rowid n,s.id,s.kind,s.display_title,s.facets,s.match_body,s.context_text,s.match_summary,s.sort_at,s.flags,s.rank,'' source,s.rid FROM sources s".to_owned()
            };
            let sql=format!("WITH {raw},
                source_rows AS MATERIALIZED (SELECT raw.rowid rid,raw.rank,s.*,coalesce(p.body,s.body_text) match_body,CASE WHEN p.page>0 THEN json_set(s.summary_json,'$.page',p.page) ELSE s.summary_json END match_summary FROM raw LEFT JOIN search_part p ON raw.rowid<0 AND p.rowid=-raw.rowid JOIN search_entry s ON s.rowid=CASE WHEN raw.rowid<0 THEN p.entity_n ELSE raw.rowid END
                WHERE NOT EXISTS(SELECT 1 FROM main.search_owed o WHERE o.n=s.rowid)),
                dedup AS MATERIALIZED (SELECT max(rid) chosen,* FROM source_rows GROUP BY rowid),
                sources AS MATERIALIZED (SELECT * FROM dedup s WHERE rid>0 OR rid=(SELECT rowid FROM search WHERE search MATCH (?5 || ' AND {{scope}}:e_' || s.rowid) ORDER BY rowid DESC LIMIT 1)),
                meta AS (SELECT count(*) size,coalesce((SELECT rank FROM raw ORDER BY rank DESC,rowid DESC LIMIT 1),?2) last_rank,{last_source} last_id,{last_part} last_part FROM raw),
                expanded AS MATERIALIZED ({expanded}),
                chosen AS MATERIALIZED (SELECT * FROM expanded WHERE kind IN ({kind_list}) AND (NOT ?7 OR flags & 2=0) AND (rid<>?3 OR n>?6) AND (rid<>{part_boundary} OR n>{part_target}) ORDER BY {expanded_order} LIMIT {cap})
                SELECT e.*,m.size,m.last_rank,m.last_id,(SELECT count(*) FROM chosen),(SELECT rank FROM chosen ORDER BY {expanded_last} LIMIT 1),(SELECT rid FROM chosen ORDER BY {expanded_last} LIMIT 1),(SELECT n FROM chosen ORDER BY {expanded_last} LIMIT 1)  ,m.last_part FROM meta m LEFT JOIN chosen e ON true", part_target=cursor.part_target);
            let mut stmt = self.connection.prepare_cached(&sql).map_err(sqlite)?;
            let limit = cap as i64;
            let common = params![
                expression,
                rank_boundary,
                boundary,
                limit,
                full,
                target_boundary,
                journal
            ];
            let title_parameter = identity_leg.then_some(&exact_title as &dyn rusqlite::ToSql);
            let mut rows = stmt
                .query(rusqlite::params_from_iter(
                    common.iter().copied().chain(title_parameter),
                ))
                .map_err(sqlite)?;
            let mut count = 0;
            let mut last_rank = rank_boundary;
            let mut last_id = boundary;
            let mut last_target = 0;
            let mut chosen_count = 0;
            let mut last_part = cursor.part_id;
            let mut source_boundary = boundary;
            while let Some(r) = rows.next().map_err(sqlite)? {
                count = r.get::<_, i64>(13).map_err(sqlite)? as usize;
                last_rank = r.get(14).map_err(sqlite)?;
                last_id = r.get(15).map_err(sqlite)?;
                source_boundary = last_id;
                last_part = r.get(20).map_err(sqlite)?;
                chosen_count = r.get::<_, i64>(16).map_err(sqlite)? as usize;
                if chosen_count == cap {
                    last_rank = r.get(17).map_err(sqlite)?;
                    last_id = r.get(18).map_err(sqlite)?;
                    last_target = r.get(19).map_err(sqlite)?;
                }
                if r.get::<_, Option<Vec<u8>>>(1).map_err(sqlite)?.is_none() {
                    continue;
                }
                let id = centraid_vault::id::get_id(r, 1).map_err(sqlite)?;
                if request.excluded_ids.contains(&id)
                    || !(kinds
                        .iter()
                        .any(|k| r.get::<_, String>(2).is_ok_and(|s| s == k.as_str()))
                        || (request.include_metrics
                            && r.get::<_, String>(2).is_ok_and(|s| s == "metric")))
                {
                    continue;
                }
                found.push(Candidate {
                    n: r.get(0).map_err(sqlite)?,
                    id,
                    kind: r.get(2).map_err(sqlite)?,
                    title: r.get(3).map_err(sqlite)?,
                    facets: r.get(4).map_err(sqlite)?,
                    body: r.get(5).map_err(sqlite)?,
                    context: r.get(6).map_err(sqlite)?,
                    summary: r.get(7).map_err(sqlite)?,
                    sort_at: r.get(8).map_err(sqlite)?,
                    flags: r.get(9).map_err(sqlite)?,
                    rank: r.get(10).map_err(sqlite)?,
                    source: r.get(11).map_err(sqlite)?,
                    earlier: false,
                });
            }
            if identity_leg {
                identity_used = count.max(chosen_count);
                next.identity_rank = last_rank;
                next.identity_id = last_id;
                next.identity_target = last_target;
            } else {
                next.prose_id = source_boundary;
                next.part_id = last_part;
                if chosen_count == cap {
                    if last_id > 0 {
                        next.prose_id = last_id;
                        next.prose_target = last_target;
                        next.part_id = cursor.part_id;
                        next.part_target = cursor.part_target;
                    } else {
                        next.part_id = last_id;
                        next.part_target = last_target;
                    }
                }
            }
            let mut stats = self.stats.get();
            if identity_leg {
                stats.identity_rows = count;
            } else {
                stats.prose_rows = count;
            }
            self.stats.set(stats);
            more |= count >= if identity_leg { cap } else { cap / 2 } || chosen_count >= cap;
        }
        let capacity = IDENTITY_ROWS.saturating_sub(identity_used);
        if capacity > 0 {
            let (fragments, last, has_more) =
                self.title_fragments(request, kinds, cursor.gram_id, capacity)?;
            next.gram_id = last;
            more |= has_more;
            let mut stats = self.stats.get();
            stats.identity_rows += fragments.len();
            self.stats.set(stats);
            let remaining = 500_usize.saturating_sub(found.len());
            found.extend(fragments.into_iter().take(remaining));
        }
        if found.len() < 500 {
            let expr = self.history_expression(request, kinds)?;
            let cap = 500 - found.len();
            let mut stmt=self.connection.prepare_cached("WITH slab AS MATERIALIZED (SELECT rowid,rank FROM search_past WHERE search_past MATCH ?1 AND rowid<?2 ORDER BY rowid DESC LIMIT ?3), dedup AS (SELECT d.entity_n,max(d.revision_seq) seq FROM slab JOIN search_past_doc d ON d.rowid=slab.rowid GROUP BY d.entity_n),
                hits AS (SELECT e.rowid,e.id,e.kind,e.display_title,d.facets,d.facets||char(10)||d.body,e.context_text,e.summary_json,e.sort_at,e.flags,s.rank,d.rowid rid FROM dedup x JOIN search_past_text d ON d.entity_n=x.entity_n AND d.revision_seq=x.seq JOIN slab s ON s.rowid=d.rowid JOIN search_entry e ON e.rowid=x.entity_n
                    WHERE (NOT ?4 OR e.flags & 2=0) AND NOT EXISTS(SELECT 1 FROM main.search_owed o WHERE o.n=e.rowid) AND d.rowid=(SELECT rowid FROM search_past WHERE search_past MATCH (?1 || ' AND {scope}:e_' || e.rowid) ORDER BY rowid DESC LIMIT 1)
                    AND NOT EXISTS(SELECT 1 FROM search WHERE search MATCH (?1 || ' AND {scope}:e_' || e.rowid))),
                meta AS (SELECT count(*) size,coalesce(min(rowid),?2) last_id FROM slab)
                SELECT h.*,m.size,m.last_id FROM meta m LEFT JOIN hits h ON true").map_err(sqlite)?;
            let mut rows = stmt
                .query(params![
                    expr,
                    if cursor.past_id == 0 {
                        i64::MAX
                    } else {
                        cursor.past_id
                    },
                    cap as i64,
                    journal,
                ])
                .map_err(sqlite)?;
            let mut count = 0;
            next.past_id = cursor.past_id;
            while let Some(r) = rows.next().map_err(sqlite)? {
                count = r.get::<_, i64>(12).map_err(sqlite)? as usize;
                next.past_id = r.get(13).map_err(sqlite)?;
                if r.get::<_, Option<Vec<u8>>>(1).map_err(sqlite)?.is_none() {
                    continue;
                }
                let id = centraid_vault::id::get_id(r, 1).map_err(sqlite)?;
                if request.excluded_ids.contains(&id)
                    || !(kinds
                        .iter()
                        .any(|k| r.get::<_, String>(2).is_ok_and(|s| s == k.as_str()))
                        || (request.include_metrics
                            && r.get::<_, String>(2).is_ok_and(|s| s == "metric")))
                {
                    continue;
                }
                found.push(Candidate {
                    n: r.get(0).map_err(sqlite)?,
                    id,
                    kind: r.get(2).map_err(sqlite)?,
                    title: r.get(3).map_err(sqlite)?,
                    facets: r.get(4).map_err(sqlite)?,
                    body: r.get(5).map_err(sqlite)?,
                    context: r.get(6).map_err(sqlite)?,
                    summary: r.get(7).map_err(sqlite)?,
                    sort_at: r.get(8).map_err(sqlite)?,
                    flags: r.get(9).map_err(sqlite)?,
                    rank: r.get(10).map_err(sqlite)?,
                    source: String::new(),
                    earlier: true,
                });
            }
            let mut stats = self.stats.get();
            stats.past_rows = count;
            self.stats.set(stats);
            more |= count >= cap;
        } else {
            next.past_id = cursor.past_id;
        }
        found.truncate(500);
        Ok((found, next, more))
    }
    fn title_fragments(
        &self,
        request: &SearchRequest,
        kinds: &[Kind],
        after: i64,
        limit: usize,
    ) -> Result<(Vec<Candidate>, i64, bool), SearchError> {
        let Some(expression) = fragment_expression(&request.query, kinds) else {
            return Ok((Vec::new(), after, false));
        };
        let ordinary = self.expression(request, kinds, "title facets body context")?;
        // CROSS JOIN keeps the trigram matches first. Otherwise SQLite can run MATCH once per entry.
        let sql = format!(
            "SELECT e.rowid,e.id,e.kind,e.display_title,e.facets,e.body_text,e.context_text,e.summary_json,e.sort_at,e.flags,g.rank FROM search_gram g CROSS JOIN search_entry e ON e.rowid=g.rowid WHERE search_gram MATCH ?1 AND g.rowid>0 AND g.rowid<?2 AND e.kind IN ({}) AND NOT EXISTS(SELECT 1 FROM main.search_owed o WHERE o.n=e.rowid) AND NOT EXISTS(SELECT 1 FROM search WHERE search.rowid=e.rowid AND search MATCH ?3) AND (?5=0 OR e.flags & 2=0) ORDER BY g.rowid DESC LIMIT ?4",
            sql_kinds(kinds, request.include_metrics)
        );
        let exclude_journal = notes_scope(request);
        let mut statement = self.connection.prepare_cached(&sql).map_err(sqlite)?;
        let rows = statement
            .query_map(
                params![
                    expression,
                    if after == 0 { i64::MAX } else { after },
                    ordinary,
                    limit as i64,
                    exclude_journal
                ],
                |r| {
                    Ok(Candidate {
                        n: r.get(0)?,
                        id: centraid_vault::id::get_id(r, 1)?,
                        kind: r.get(2)?,
                        title: r.get(3)?,
                        facets: r.get(4)?,
                        body: r.get(5)?,
                        context: r.get(6)?,
                        summary: r.get(7)?,
                        sort_at: r.get(8)?,
                        flags: r.get(9)?,
                        rank: r.get(10)?,
                        source: String::new(),
                        earlier: false,
                    })
                },
            )
            .map_err(sqlite)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite)?;
        let last = rows.last().map_or(after, |r| r.n);
        let more = rows.len() == limit;
        Ok((
            rows.into_iter()
                .filter(|r| !request.excluded_ids.contains(&r.id))
                .collect(),
            last,
            more,
        ))
    }

    fn targets(
        &self,
        request: &SearchRequest,
        candidates: Vec<Candidate>,
        visible: usize,
        range: Option<ScoreRange>,
    ) -> Vec<Target> {
        let mut stats = self.stats.get();
        stats.reranked_rows = stats.reranked_rows.max(candidates.len());
        self.stats.set(stats);
        let ScoreRange {
            newest,
            strongest,
            weakest,
        } = range.unwrap_or_else(|| ScoreRange::of(&candidates));
        let tokens = centraid_ontology::text::search_words(&request.query)
            .into_iter()
            .take(crate::MAX_MATCH_TOKENS)
            .collect::<Vec<_>>();
        let folded_query = centraid_ontology::text::fold_like_index(&request.query);
        let mut by_entity = BTreeMap::<i64, (Candidate, i64)>::new();
        for candidate in candidates {
            let score = crate::ranking::score(&crate::ranking::Features {
                title: &candidate.title,
                facets: &candidate.facets,
                words: &tokens,
                folded_query: &folded_query,
                text_relevance: if candidate.rank == EXACT_RANK {
                    1.0
                } else if strongest > weakest {
                    (-candidate.rank - weakest) / (strongest - weakest)
                } else {
                    0.0
                },
                sort_at: candidate.sort_at,
                newest,
                flags: candidate.flags,
                kind: &candidate.kind,
                corrected: request.original_query.is_some(),
            });
            if by_entity.get(&candidate.n).is_none_or(|(old, old_score)| {
                (!candidate.earlier && old.earlier)
                    || (candidate.earlier == old.earlier && score > *old_score)
            }) {
                by_entity.insert(candidate.n, (candidate, score));
            }
        }
        let mut ranked = by_entity.into_values().collect::<Vec<_>>();
        ranked.sort_by(|(a, sa), (b, sb)| {
            a.earlier
                .cmp(&b.earlier)
                .then(sb.cmp(sa))
                .then(a.id.cmp(&b.id))
        });
        ranked
            .into_iter()
            .enumerate()
            .map(|(index, (c, score))| {
                let (excerpt, matched_in) = if index < visible {
                    let text =
                        crate::snippet::snippet_of(&crate::snippet::unheaded(&c.body), &tokens)
                            .map(|found| (found, MatchedIn::Text));
                    text.or_else(|| {
                        if c.kind == "transaction" {
                            serde_json::from_str::<serde_json::Value>(&c.summary)
                                .ok()
                                .and_then(|s| {
                                    s.get("stated_title")
                                        .and_then(serde_json::Value::as_str)
                                        .and_then(|t| crate::snippet::snippet_of(t, &tokens))
                                })
                                .map(|found| (found, MatchedIn::Text))
                        } else if matches!(c.kind.as_str(), "photo" | "event") {
                            None
                        } else {
                            crate::snippet::snippet_of(&c.facets, &tokens)
                                .map(|found| (found, MatchedIn::Text))
                        }
                    })
                    .or_else(|| {
                        let tags = tags_of(&c.summary);
                        let (tags, holders): (Vec<&str>, Vec<&str>) = c
                            .context
                            .lines()
                            .partition(|line| tags.iter().any(|tag| tag == line));
                        crate::snippet::snippet_of(&holders.join("\n"), &tokens)
                            .map(|found| (found, MatchedIn::Context))
                            .or_else(|| {
                                crate::snippet::snippet_of(&tags.join("\n"), &tokens)
                                    .map(|found| (found, MatchedIn::Tag))
                            })
                    })
                    .unwrap_or_default()
                } else {
                    Default::default()
                };
                let (snippet, snippet_highlights) = crate::snippet::unmark(&excerpt);
                let title_highlights = if index < visible {
                    crate::snippet::title_highlights(&c.title, &tokens)
                } else {
                    Vec::new()
                };
                Target {
                    subtitle: centraid_ontology::strings::search::kind_label(&c.kind).to_owned(),
                    entity: c.kind,
                    id: c.id,
                    title: c.title,
                    snippet,
                    in_earlier_version: c.earlier,
                    summary: c.summary,
                    source: c.source,
                    score,
                    title_highlights,
                    snippet_highlights,
                    matched_in,
                }
            })
            .collect()
    }
    fn corrected(
        &self,
        kinds: &[Kind],
        query: &str,
        thin: bool,
    ) -> Result<Option<String>, SearchError> {
        let mask = kinds.iter().fold(0, |m, k| m | kind_mask(*k));
        try_correct_words(query, |folded| {
            let letters = folded.chars().take(65).count();
            if !eligible(folded) || letters > 64 {
                return Ok(None);
            }
            let docs = self
                .words
                .docs_in(self.connection, folded, mask)
                .map_err(|e| SearchError::Sqlite(e.to_string()))?;
            if self
                .words
                .has_prefix_in(self.connection, folded, mask)
                .map_err(|e| SearchError::Sqlite(e.to_string()))?
                && (!thin || docs >= 3 || docs == 0)
            {
                return Ok(None);
            }
            let raw = self
                .words
                .candidates(self.connection, folded, mask)
                .map_err(|e| SearchError::Sqlite(e.to_string()))?;
            let raw = raw
                .into_iter()
                .filter(|(word, _)| word.chars().take(65).count() <= 64)
                .collect::<Vec<_>>();
            // A rare whole word may be a typo, but only compare it to other whole words.
            // Otherwise "Hill" is one edit from "Will" and starts matching "Willowfield".
            let candidates = raw.iter().filter(|(word, _)| {
                docs == 0
                    || (letters.abs_diff(word.chars().count()) <= 1 && within_one(folded, word))
            });
            let near: HashSet<_> = near_words_close(folded, candidates.map(|(w, _)| w.as_str()))
                .into_iter()
                .collect();
            let mut accepted: Vec<_> = raw
                .iter()
                .filter(|(w, d)| {
                    *d > docs
                        && !w.starts_with(folded)
                        && (near.contains(w.as_str())
                            || (letters >= 8 && distance(folded, w) <= 2)
                            || (docs == 0 && w.contains(folded)))
                })
                .collect();
            accepted.sort_by(|a, b| rank_order((&a.0, a.1), (&b.0, b.1)));
            Ok(accepted.first().map(|(w, _)| w.clone()))
        })
    }
    fn tagged(
        &self,
        request: &SearchRequest,
        prefix: &str,
        grouped: bool,
    ) -> Result<Page<Target>, SearchError> {
        let kinds = kinds_of(&request.kinds)?;
        let limit = request.page.limit.min(MAX_MATCH_ROWS);
        probe_limit(&request.page)?;
        let (start, after) = if let Some(cursor) = &request.page.after {
            let (key, label) = serde_json::from_str::<(String, String)>(&cursor.sort_key)
                .map_err(|_| SearchError::Sqlite("invalid search cursor".to_owned()))?;
            if key != request_key(request) || !label.starts_with(prefix) {
                return Err(SearchError::Sqlite(
                    "the cursor belongs to another query".to_owned(),
                ));
            }
            let id = centraid_vault::id::parse_id_bytes(&cursor.pk)
                .map_err(|_| SearchError::Sqlite("invalid search cursor".to_owned()))?;
            (label, id.to_vec())
        } else {
            (prefix.to_owned(), Vec::new())
        };
        let allowed = sql_kinds(&kinds, false);
        let mut statement = self
            .connection
            .prepare_cached(&format!(
                "SELECT g.key, x.from_id, e.kind, e.display_title, e.summary_json, tag.title
             FROM main.grouping g
             CROSS JOIN main.entity tag ON tag.id=g.id AND tag.deleted_at IS NULL
             CROSS JOIN main.edge x ON x.to_id=g.id AND x.rel='tagged'
             CROSS JOIN ix.search_entry e ON e.id=x.from_id
             WHERE g.kind='tag' AND g.key>=?1 AND g.key<?2
               AND x.from_id>CASE WHEN g.key=?1 THEN ?3 ELSE X'' END
               AND e.kind IN ({allowed}) AND (?4=0 OR e.flags & 2=0)
               AND NOT EXISTS(SELECT 1 FROM main.search_owed o WHERE o.n=e.rowid)
               AND NOT EXISTS(
                   SELECT 1 FROM main.edge other
                   JOIN main.grouping first ON first.id=other.to_id
                   JOIN main.entity live ON live.id=other.to_id AND live.deleted_at IS NULL
                   WHERE other.from_id=x.from_id AND other.rel='tagged' AND first.kind='tag'
                     AND first.key>=?5 AND first.key<g.key)
             ORDER BY g.key, g.rowid, tag.rowid, x.from_id"
            ))
            .map_err(sqlite)?;
        let mut matched = statement
            .query(params![
                start,
                format!("{prefix}{}", char::MAX),
                after,
                notes_scope(request),
                prefix
            ])
            .map_err(sqlite)?;
        let length = u32::try_from(prefix.encode_utf16().count()).unwrap_or_default();
        let mut counts = BTreeMap::<String, usize>::new();
        let mut rows = Vec::<Target>::new();
        let mut last_key = String::new();
        let mut next = None;
        while let Some(row) = matched.next().map_err(sqlite)? {
            let kind: String = row.get(2).map_err(sqlite)?;
            let count = counts.entry(kind.clone()).or_default();
            if grouped && *count == limit {
                continue;
            }
            let id = centraid_vault::id::get_id(row, 1).map_err(sqlite)?;
            if request.excluded_ids.contains(&id) {
                continue;
            }
            if !grouped && rows.len() == limit {
                next = Some(PageCursor {
                    sort_key: serde_json::to_string(&(request_key(request), last_key))
                        .map_err(|error| SearchError::Sqlite(error.to_string()))?,
                    pk: rows.last().map_or_else(String::new, |row| row.id.clone()),
                });
                break;
            }
            *count += 1;
            last_key = row.get(0).map_err(sqlite)?;
            rows.push(Target {
                subtitle: centraid_ontology::strings::search::kind_label(&kind).to_owned(),
                entity: kind,
                id,
                title: row.get(3).map_err(sqlite)?,
                summary: row.get(4).map_err(sqlite)?,
                snippet: row.get(5).map_err(sqlite)?,
                snippet_highlights: vec![crate::Highlight { start: 0, length }],
                matched_in: MatchedIn::Tag,
                ..Target::default()
            });
            if grouped && rows.len() == limit * kinds.len() {
                break;
            }
        }
        if grouped {
            rows.sort_by_key(|target| kinds.iter().position(|kind| kind.as_str() == target.entity));
        }
        Ok(Page { rows, next })
    }

    fn starting(
        &self,
        request: &SearchRequest,
        kind: Kind,
        letter: &str,
        from: &Started,
        limit: usize,
    ) -> Result<Vec<(Target, Started)>, SearchError> {
        let (title, rowid) = if from.title.is_empty() {
            (letter, -1)
        } else {
            (from.title.as_str(), from.rowid)
        };
        let mut statement = self
            .connection
            .prepare_cached(STARTS_WITH)
            .map_err(sqlite)?;
        let mut rows = statement
            .query(params![
                kind.as_str(),
                title,
                rowid,
                format!("{letter}{}", char::MAX),
                (limit + request.excluded_ids.len()) as i64,
                notes_scope(request)
            ])
            .map_err(sqlite)?;
        let mut found = Vec::new();
        while let Some(row) = rows.next().map_err(sqlite)? {
            let id = centraid_vault::id::get_id(row, 1).map_err(sqlite)?;
            if request.excluded_ids.contains(&id) || found.len() == limit {
                continue;
            }
            let title: String = row.get(2).map_err(sqlite)?;
            let title_highlights = title
                .chars()
                .next()
                .map(|first| crate::Highlight {
                    start: 0,
                    length: first.len_utf16() as u32,
                })
                .into_iter()
                .collect();
            found.push((
                Target {
                    entity: kind.as_str().to_owned(),
                    id,
                    subtitle: centraid_ontology::strings::search::kind_label(kind.as_str())
                        .to_owned(),
                    title,
                    summary: row.get(4).map_err(sqlite)?,
                    title_highlights,
                    ..Target::default()
                },
                Started {
                    kind: from.kind,
                    title: row.get(3).map_err(sqlite)?,
                    rowid: row.get(0).map_err(sqlite)?,
                },
            ));
        }
        Ok(found)
    }

    fn starting_page(&self, request: &SearchRequest, letter: &str) -> Result<Answer, SearchError> {
        let kinds = kinds_of(&request.kinds)?;
        let limit = request.page.limit.min(MAX_MATCH_ROWS);
        let mut from = match &request.page.after {
            Some(after) => serde_json::from_str::<Started>(&after.sort_key)
                .map_err(|_| SearchError::Sqlite("invalid search cursor".to_owned()))?,
            None => Started::default(),
        };
        let mut rows = Vec::new();
        while rows.len() < limit
            && let Some(kind) = kinds.get(from.kind)
        {
            let wanted = limit - rows.len();
            let found = self.starting(request, *kind, letter, &from, wanted)?;
            let full = found.len() == wanted;
            let next = Started {
                kind: from.kind + 1,
                ..Started::default()
            };
            for (target, at) in found {
                rows.push(target);
                from = at;
            }
            if !full {
                from = next;
            }
        }
        let next = (rows.len() == limit && from.kind < kinds.len())
            .then(|| {
                Ok::<_, SearchError>(PageCursor {
                    sort_key: serde_json::to_string(&from)
                        .map_err(|error| SearchError::Sqlite(error.to_string()))?,
                    pk: rows.last().map_or_else(String::new, |row| row.id.clone()),
                })
            })
            .transpose()?;
        Ok(Answer::Data {
            page: Page { rows, next },
            window: limit,
        })
    }

    pub fn mentions(&self, query: &str, limit: usize) -> Result<Vec<Target>, SearchError> {
        self.picker(query, limit, false)
    }

    fn picker(&self, query: &str, limit: usize, links: bool) -> Result<Vec<Target>, SearchError> {
        let live = if links {
            "AND EXISTS (SELECT 1 FROM main.entity x WHERE x.n=e.rowid AND x.deleted_at IS NULL AND x.archived_at IS NULL)"
        } else {
            ""
        };
        let kinds: Vec<_> = SEARCHABLE
            .iter()
            .filter(|k| matches!(k, Kind::Person | Kind::Note | Kind::Event))
            .map(|k| k.as_str().to_owned())
            .collect();
        let tokens = centraid_ontology::text::search_words(query);
        let initial = tokens.len() == 1
            && tokens[0].chars().count() == 1
            && !tokens[0].chars().any(centraid_ontology::text::segmented);
        if query.trim().is_empty() || initial {
            let mut parameters = vec![rusqlite::types::Value::Integer(limit.min(8) as i64)];
            let (predicate, order) = if initial {
                parameters.push(format!("{}*", tokens[0]).into());
                ("AND folded_title GLOB ?2", "folded_title, kind, rowid")
            } else if links {
                ("", "touched_at DESC, rowid DESC")
            } else {
                ("", "(kind = 'person') DESC, touched_at DESC, rowid DESC")
            };
            let sql = format!(
                "SELECT id,kind,display_title,summary_json FROM search_entry e
                WHERE flags & 32 != 0 AND kind!='locker_item' {predicate} {live}
                  AND NOT EXISTS(SELECT 1 FROM main.search_owed o WHERE o.n=e.rowid)
                ORDER BY {order} LIMIT ?1"
            );
            let mut statement = self.connection.prepare_cached(&sql).map_err(sqlite)?;
            return statement
                .query_map(rusqlite::params_from_iter(parameters), |row| {
                    let entity: String = row.get(1)?;
                    let title: String = row.get(2)?;
                    Ok(Target {
                        id: centraid_vault::id::get_id(row, 0)?,
                        subtitle: centraid_ontology::strings::search::kind_label(&entity)
                            .to_owned(),
                        entity,
                        title_highlights: crate::snippet::title_highlights(&title, &tokens),
                        title,
                        summary: row.get(3)?,
                        ..Target::default()
                    })
                })
                .map_err(sqlite)?
                .collect::<rusqlite::Result<_>>()
                .map_err(sqlite);
        }
        let request = SearchRequest::across(kinds, query, limit);
        let words = match_expression(query)?;
        let fields = if links {
            format!(
                "({{title facets}}:({words}) OR ({{scope}}:k_note AND {{title facets body}}:({words})))"
            )
        } else {
            format!("{{title facets}}:({words})")
        };
        let expr = format!("{{scope}}:s_mentionable AND {fields}");
        let body = if links { "''" } else { "e.body_text" };
        let sql = format!(
            "SELECT e.rowid,e.id,e.kind,e.display_title,e.facets,{body},e.context_text,
                    e.summary_json,e.sort_at,e.flags,search.rank
             FROM search JOIN search_entry e ON e.rowid=search.rowid
             WHERE search MATCH ?1 {live}
               AND NOT EXISTS(SELECT 1 FROM main.search_owed o WHERE o.n=e.rowid)
             ORDER BY rank LIMIT ?2"
        );
        let mut s = self.connection.prepare_cached(&sql).map_err(sqlite)?;
        let rows = s
            .query_map(params![expr, IDENTITY_ROWS as i64], |r| {
                Ok(Candidate {
                    n: r.get(0)?,
                    id: centraid_vault::id::get_id(r, 1)?,
                    kind: r.get(2)?,
                    title: r.get(3)?,
                    facets: r.get(4)?,
                    body: r.get(5)?,
                    context: r.get(6)?,
                    summary: r.get(7)?,
                    sort_at: r.get(8)?,
                    flags: r.get(9)?,
                    rank: r.get(10)?,
                    source: String::new(),
                    earlier: false,
                })
            })
            .map_err(sqlite)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(sqlite)?;
        Ok(self
            .targets(&request, rows, limit.min(8), None)
            .into_iter()
            .take(limit.min(8))
            .collect())
    }
}

impl Search for SqliteDoor<'_> {
    fn query(
        &self,
        _principal: &Principal,
        request: &SearchRequest,
    ) -> Result<Answer, SearchError> {
        self.stats.set(QueryStats::default());
        if matches!(
            request.mode,
            crate::SearchMode::Mention | crate::SearchMode::LinkPicker
        ) {
            return Ok(Answer::Data {
                page: Page {
                    rows: self.picker(
                        &request.query,
                        request.page.limit,
                        request.mode == crate::SearchMode::LinkPicker,
                    )?,
                    next: None,
                },
                window: request.page.limit.min(8),
            });
        }
        if let Some(prefix) = crate::matching::tag_prefix(&request.query) {
            return Ok(Answer::Data {
                page: self.tagged(request, &prefix, false)?,
                window: request.page.limit.min(MAX_MATCH_ROWS),
            });
        }
        if let Some(letter) = crate::one_letter(&request.query) {
            return self.starting_page(request, &letter);
        }
        {
            let kinds = kinds_of(&request.kinds)?;
            match_expression(&request.query)?;
            let limit = request.page.limit.min(MAX_MATCH_ROWS);
            probe_limit(&request.page)?;
            let cursor = if let Some(c) = &request.page.after {
                serde_json::from_str::<Cursor>(&c.sort_key)
                    .map_err(|_| SearchError::Sqlite("invalid search cursor".to_owned()))?
            } else {
                Cursor {
                    identity_rank: -1e100,
                    query: request_key(request),
                    ..Cursor::default()
                }
            };
            if cursor.query != request_key(request) {
                return Err(SearchError::Sqlite(
                    "the cursor belongs to another query".to_owned(),
                ));
            }
            let mut cursor = cursor;
            let mut targets = std::mem::take(&mut cursor.pending);
            let mut more = !cursor.exhausted;
            for _ in 0..MAX_SLABS_PER_PAGE {
                if targets.len() >= limit || cursor.exhausted {
                    break;
                }
                let (candidates, mut next, has_more) = self.candidates(request, &kinds, &cursor)?;
                let range = cursor
                    .range
                    .or_else(|| (!candidates.is_empty()).then(|| ScoreRange::of(&candidates)));
                targets.extend(self.targets(request, candidates, MAX_MATCH_ROWS, range));
                next.range = range;
                next.exhausted = !has_more;
                cursor = next;
                more = has_more;
                if !more {
                    break;
                }
            }
            let pending = targets.split_off(limit.min(targets.len()));
            let continuation = if more || !pending.is_empty() {
                cursor.pending = pending;
                Some(PageCursor {
                    sort_key: serde_json::to_string(&cursor)
                        .map_err(|e| SearchError::Sqlite(e.to_string()))?,
                    pk: targets
                        .last()
                        .map_or_else(String::new, |last| last.id.clone()),
                })
            } else {
                None
            };
            Ok(Answer::Data {
                page: Page {
                    rows: targets,
                    next: continuation,
                },
                window: limit,
            })
        }
    }
    fn query_each(
        &self,
        principal: &Principal,
        request: &EachRequest,
    ) -> Result<Vec<Target>, SearchError> {
        let kinds = kinds_of(&request.kinds)?;
        let mut group_request =
            SearchRequest::across(request.kinds.clone(), &request.query, request.per_kind);
        group_request
            .original_query
            .clone_from(&request.original_query);
        if let Some(prefix) = crate::matching::tag_prefix(&request.query) {
            let group_request = group_request.excluding(request.excluded_ids.clone());
            return Ok(self.tagged(&group_request, &prefix, true)?.rows);
        }
        if let Some(letter) = crate::one_letter(&request.query) {
            let group_request = group_request.excluding(request.excluded_ids.clone());
            let mut found = Vec::new();
            for kind in &kinds {
                let start = Started::default();
                found.extend(
                    self.starting(&group_request, *kind, &letter, &start, request.per_kind)?
                        .into_iter()
                        .map(|(target, _)| target),
                );
            }
            return Ok(found);
        }
        match_expression(&request.query)?;
        let mut binds = Vec::<rusqlite::types::Value>::new();
        let mut wanted = Vec::new();
        for (group, kind) in kinds.iter().enumerate() {
            let short = self.expression(&group_request, &[*kind], "title facets")?;
            let live = self.expression(&group_request, &[*kind], "title facets body context")?;
            let identity = format!("({short}) NOT {{scope}}:c_inherited");
            let prose = format!("({live}) NOT ({short})");
            let all = self.history_expression(&group_request, &[*kind])?;
            let at = binds.len();
            let gram = fragment_expression(&request.query, &[*kind])
                .unwrap_or_else(|| "text:centraidnomatchinggram".to_owned());
            binds.extend([
                identity.into(),
                prose.into(),
                all.into(),
                gram.into(),
                live.into(),
            ]);
            wanted.push(format!(
                "({group},'{}',?{},?{},?{},?{},?{})",
                kind.as_str(),
                at + 1,
                at + 2,
                at + 3,
                at + 4,
                at + 5
            ));
        }
        let folded_title = binds.len() + 1;
        binds.push(centraid_ontology::text::fold_like_index(request.query.trim()).into());
        let omit_journal = i64::from(notes_kinds(&request.kinds));
        let wanted_values = wanted.join(",");
        let sql=format!("WITH wanted0(grp,kind,identity_expr,prose_expr,all_expr,gram_expr,live_expr) AS (VALUES {wanted_values}),
            exact AS MATERIALIZED (
                SELECT w.grp, j.value rid FROM wanted0 w JOIN json_each((
                    SELECT json_group_array(rowid) FROM (
                        SELECT e.rowid FROM search_entry e WHERE e.folded_title=?{folded_title} AND e.kind=w.kind
                          AND ({omit_journal}=0 OR e.flags & 2=0)
                          AND NOT EXISTS(SELECT 1 FROM main.search_owed o WHERE o.n=e.rowid)
                        ORDER BY e.rowid LIMIT {IDENTITY_ROWS}))) j),
            wanted AS MATERIALIZED (
                SELECT w.*, (SELECT count(*) FROM exact e WHERE e.grp=w.grp) exact_count,
                       (SELECT count(*) FROM (SELECT rowid FROM search WHERE search MATCH w.identity_expr LIMIT {IDENTITY_ROWS})) identity_count
                  FROM wanted0 w),
            raw AS MATERIALIZED (
                SELECT grp,rid,{EXACT_RANK:e} rank FROM exact
                UNION ALL SELECT w.grp,json_extract(j.value,'$[0]'),json_extract(j.value,'$[1]') FROM wanted w JOIN json_each(
                    CASE WHEN w.exact_count<{IDENTITY_ROWS} THEN (SELECT json_group_array(json_array(rowid,rank)) FROM (
                        SELECT rowid,rank FROM search WHERE search MATCH w.identity_expr AND rank MATCH 'bm25(0,10,5,1.5,0.5)'
                          AND (w.exact_count=0 OR NOT EXISTS(SELECT 1 FROM exact e WHERE e.grp=w.grp AND e.rid=search.rowid))
                        ORDER BY rank LIMIT {IDENTITY_ROWS})) ELSE '[]' END) j WHERE cast(j.key AS INTEGER)<{IDENTITY_ROWS}-w.exact_count
                UNION ALL SELECT w.grp,json_extract(j.value,'$[0]'),json_extract(j.value,'$[1]') FROM wanted w JOIN json_each((
                    SELECT json_group_array(json_array(rowid,rank)) FROM (
                        SELECT rowid,rank FROM search WHERE search MATCH w.prose_expr AND rank MATCH 'bm25(0,10,5,1.5,0.5)'
                          AND (rowid>0 OR rowid=(SELECT hit.rowid FROM search hit
                              WHERE hit.search MATCH (w.live_expr||' AND {{scope}}:e_'||
                                  (SELECT p.entity_n FROM search_part p WHERE p.rowid=-search.rowid))
                              ORDER BY hit.rowid DESC LIMIT 1))
                        ORDER BY rowid DESC LIMIT {TAIL_ROWS}))) j
                UNION ALL SELECT w.grp,json_extract(j.value,'$[0]'),json_extract(j.value,'$[1]') FROM wanted w JOIN json_each(CASE WHEN w.identity_count<{IDENTITY_ROWS} THEN (SELECT json_group_array(json_array(rowid,rank)) FROM (SELECT rowid,rank FROM search_gram WHERE search_gram MATCH w.gram_expr AND rowid>0 AND NOT EXISTS(SELECT 1 FROM search WHERE search.rowid=search_gram.rowid AND search MATCH w.all_expr) ORDER BY rowid DESC LIMIT {IDENTITY_ROWS})) ELSE '[]' END) j WHERE cast(j.key AS INTEGER)<{IDENTITY_ROWS}-w.identity_count),
            sources AS MATERIALIZED (SELECT raw.grp,raw.rid,raw.rank,s.*,coalesce(p.body,s.body_text) match_body,CASE WHEN p.page>0 THEN json_set(s.summary_json,'$.page',p.page) ELSE s.summary_json END match_summary FROM raw LEFT JOIN search_part p ON raw.rid<0 AND p.rowid=-raw.rid JOIN search_entry s ON s.rowid=CASE WHEN raw.rid<0 THEN p.entity_n ELSE raw.rid END WHERE NOT EXISTS(SELECT 1 FROM main.search_owed o WHERE o.n=s.rowid)),
            past_raw AS MATERIALIZED (SELECT w.grp,json_extract(j.value,'$[0]') rid,json_extract(j.value,'$[1]') rank FROM wanted w JOIN json_each((SELECT json_group_array(json_array(rowid,rank)) FROM (SELECT rowid,rank FROM search_past WHERE search_past MATCH w.all_expr ORDER BY rowid DESC LIMIT 500))) j WHERE (SELECT count(*) FROM raw WHERE grp=w.grp)<500),
            history AS (SELECT r.grp,d.entity_n,max(d.revision_seq) seq,min(r.rank) rank FROM past_raw r JOIN search_past_doc d ON d.rowid=r.rid GROUP BY r.grp,d.entity_n),
            expanded AS (SELECT s.rowid n,s.id,s.kind,s.display_title,s.facets,s.match_body,s.context_text,s.match_summary,s.sort_at,s.flags,s.rank,'' source,0 earlier,s.grp FROM sources s
                UNION ALL SELECT t.rowid,t.id,t.kind,t.display_title,t.facets,s.match_body,s.context_text,t.summary_json,t.sort_at,t.flags,s.rank,s.display_title,0,s.grp FROM sources s JOIN wanted w ON w.grp=s.grp JOIN main.edge l ON l.from_id=s.id AND {RELATION_SOURCE} JOIN search_entry t ON t.id=l.to_id WHERE t.kind!='locker_item' AND ({omit_journal}=0 OR s.flags & 2=0) AND NOT EXISTS(SELECT 1 FROM main.search_owed o WHERE o.n=t.rowid) AND s.rid=(SELECT rowid FROM search WHERE search MATCH (w.live_expr||' AND {{scope}}:r_'||t.rowid) ORDER BY rowid DESC LIMIT 1) AND NOT EXISTS(SELECT 1 FROM search WHERE search MATCH (w.live_expr||' AND {{scope}}:e_'||t.rowid))
                UNION ALL SELECT e.rowid,e.id,e.kind,e.display_title,d.facets,d.facets||char(10)||d.body,e.context_text,e.summary_json,e.sort_at,e.flags,h.rank,'',1,h.grp FROM history h JOIN search_past_text d ON d.entity_n=h.entity_n AND d.revision_seq=h.seq JOIN search_entry e ON e.rowid=h.entity_n JOIN wanted w ON w.grp=h.grp WHERE NOT EXISTS(SELECT 1 FROM main.search_owed o WHERE o.n=e.rowid) AND NOT EXISTS(SELECT 1 FROM search WHERE search MATCH (w.live_expr||' AND {{scope}}:e_'||e.rowid)))
            , picked AS (SELECT e.*,row_number() OVER(PARTITION BY e.grp) place
                           FROM expanded e JOIN wanted w ON e.grp=w.grp AND e.kind=w.kind
                          WHERE {omit_journal}=0 OR e.flags & 2=0),
              counts AS MATERIALIZED (SELECT grp,count(*) size FROM raw GROUP BY grp),
              history_counts AS MATERIALIZED (SELECT grp,count(*) size FROM past_raw GROUP BY grp)
            SELECT e.n,e.id,e.kind,e.display_title,e.facets,e.match_body,e.context_text,e.match_summary,
                   e.sort_at,e.flags,e.rank,e.source,e.earlier,w.grp,
                   (w.identity_count>={IDENTITY_ROWS} OR c.size>={IDENTITY_ROWS} OR h.size>=500)
              FROM wanted w LEFT JOIN picked e ON e.grp=w.grp AND e.place<=500
              LEFT JOIN counts c ON c.grp=w.grp LEFT JOIN history_counts h ON h.grp=w.grp");
        let mut statement = self.connection.prepare_cached(&sql).map_err(sqlite)?;
        let mut rows = statement
            .query(rusqlite::params_from_iter(&binds))
            .map_err(sqlite)?;
        let mut groups = vec![Vec::new(); kinds.len()];
        let mut may_have_more = vec![false; kinds.len()];
        while let Some(r) = rows.next().map_err(sqlite)? {
            let group = r.get::<_, i64>(13).map_err(sqlite)? as usize;
            may_have_more[group] = r
                .get::<_, Option<bool>>(14)
                .map_err(sqlite)?
                .unwrap_or(false);
            let Some(kind) = r.get::<_, Option<String>>(2).map_err(sqlite)? else {
                continue;
            };
            let id = centraid_vault::id::get_id(r, 1).map_err(sqlite)?;
            if kinds[group].as_str() != kind
                || request.excluded_ids.contains(&id)
                || groups[group].len() >= 500
            {
                continue;
            }
            groups[group].push(Candidate {
                n: r.get(0).map_err(sqlite)?,
                id,
                kind,
                title: r.get(3).map_err(sqlite)?,
                facets: r.get(4).map_err(sqlite)?,
                body: r.get(5).map_err(sqlite)?,
                context: r.get(6).map_err(sqlite)?,
                summary: r.get(7).map_err(sqlite)?,
                sort_at: r.get(8).map_err(sqlite)?,
                flags: r.get(9).map_err(sqlite)?,
                rank: r.get(10).map_err(sqlite)?,
                source: r.get(11).map_err(sqlite)?,
                earlier: r.get(12).map_err(sqlite)?,
            });
        }
        let range = request
            .kinds
            .is_empty()
            .then(|| ScoreRange::of(groups.iter().flatten()));
        let mut result = Vec::new();
        for (group, candidates) in groups.into_iter().enumerate() {
            let mut hits = self.targets(&group_request, candidates, request.per_kind, range);
            hits.truncate(request.per_kind);
            if may_have_more[group] && hits.len() < request.per_kind {
                let mut next =
                    SearchRequest::new(kinds[group].as_str(), &request.query, request.per_kind)
                        .excluding(request.excluded_ids.clone());
                next.original_query.clone_from(&request.original_query);
                if omit_journal != 0 {
                    next.kinds.clone_from(&request.kinds);
                }
                while let Answer::Data { page, .. } = self.query(principal, &next)? {
                    for target in page.rows {
                        if target.entity == kinds[group].as_str()
                            && !hits.iter().any(|previous| previous.id == target.id)
                        {
                            hits.push(target);
                        }
                    }
                    if hits.len() >= request.per_kind || page.next.is_none() {
                        break;
                    }
                    next.page.after = page.next;
                }
                hits.truncate(request.per_kind);
            }
            result.extend(hits);
        }
        Ok(result)
    }

    fn correct(
        &self,
        _: &Principal,
        kinds: &[&str],
        query: &str,
    ) -> Result<Option<String>, SearchError> {
        {
            self.corrected(
                &kinds_of(&kinds.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())?,
                query,
                false,
            )
        }
    }
    fn correct_thin(
        &self,
        _: &Principal,
        kinds: &[&str],
        query: &str,
    ) -> Result<Option<String>, SearchError> {
        {
            self.corrected(
                &kinds_of(&kinds.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>())?,
                query,
                true,
            )
        }
    }
}

fn distance(a: &str, b: &str) -> usize {
    let a: Vec<_> = a.chars().collect();
    let b: Vec<_> = b.chars().collect();
    let mut rows = vec![vec![0; b.len() + 1]; a.len() + 1];
    for (i, row) in rows.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in rows[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            rows[i][j] = (rows[i - 1][j] + 1)
                .min(rows[i][j - 1] + 1)
                .min(rows[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]));
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                rows[i][j] = rows[i][j].min(rows[i - 2][j - 2] + 1);
            }
        }
    }
    rows[a.len()][b.len()]
}

fn request_key(request: &SearchRequest) -> String {
    format!(
        "{:?}",
        (
            &request.query,
            &request.kinds,
            request.mode,
            request.include_metrics,
            &request.excluded_ids,
            &request.original_query,
            request.include_related
        )
    )
}

fn fragment_expression(query: &str, kinds: &[Kind]) -> Option<String> {
    let words = centraid_ontology::text::search_words(query)
        .into_iter()
        .take(crate::MAX_MATCH_TOKENS)
        .collect::<Vec<_>>();
    if words.is_empty() || words.iter().any(|w| w.chars().count() < 3) {
        return None;
    }
    let text = words
        .iter()
        .map(|w| format!("\"{w}\""))
        .collect::<Vec<_>>()
        .join(" AND ");
    let scope = kinds
        .iter()
        .map(|k| format!("\"k_{}|\"", k.as_str()))
        .collect::<Vec<_>>()
        .join(" OR ");
    Some(format!("text:({text}) AND kind:({scope})"))
}

fn sql_kinds(kinds: &[Kind], include_metrics: bool) -> String {
    kinds
        .iter()
        .map(|kind| format!("'{}'", kind.as_str()))
        .chain(include_metrics.then(|| "'metric'".to_owned()))
        .collect::<Vec<_>>()
        .join(",")
}

fn notes_scope(request: &SearchRequest) -> bool {
    notes_kinds(&request.kinds)
}

fn notes_kinds(kinds: &[String]) -> bool {
    kinds.len() == 2 && kinds.iter().any(|k| k == "note") && kinds.iter().any(|k| k == "notebook")
}
fn tags_of(summary: &str) -> Vec<String> {
    serde_json::from_str::<serde_json::Value>(summary)
        .ok()
        .and_then(|mut summary| summary.get_mut("tags").map(serde_json::Value::take))
        .and_then(|tags| serde_json::from_value(tags).ok())
        .unwrap_or_default()
}
