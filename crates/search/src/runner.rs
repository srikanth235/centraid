use crate::sqlite::{QueryControl, VM_STEP_BUDGET, install_budget};
use crate::{
    Answer, EachRequest, Page, Principal, Search, SearchError, SearchRequest, SqliteDoor, Target,
};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Condvar, Mutex, PoisonError,
    atomic::{AtomicU64, Ordering},
};

/// Four that Home shows, one that may be its top hit, and one that says there is more to see.
pub const HOME_ROWS_PER_APP: usize = 6;

/// How long a refresh waits before it reads, so that writes landing together are one search.
const REFRESH_PAUSE: std::time::Duration = std::time::Duration::from_millis(400);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub channel: u64,
    /// Tells one ask of a channel from the next: the same words are searched again under a new run.
    pub run: u64,
    /// The results are already shown and only what was written since is missing: this job lets
    /// every other go first.
    pub refresh: bool,
    pub request: SearchRequest,
    pub home: bool,
}

#[derive(Clone, Debug)]
pub struct Batch {
    pub page: Page<Target>,
    pub corrected: String,
    pub indexing: bool,
    pub scope: String,
}

#[derive(Clone, Debug)]
pub enum Status {
    Pending,
    Ready(Result<Batch, String>),
}

struct Channel {
    key: (PathBuf, Job),
    generation: Arc<AtomicU64>,
    result: Option<Result<Batch, String>>,
    notify: Option<Box<dyn Fn(u64) + Send>>,
}

#[derive(Default)]
struct State {
    channels: std::collections::BTreeMap<u64, Channel>,
    queue: std::collections::VecDeque<u64>,
    ready_channel: Option<u64>,
    running: bool,
}

impl State {
    fn take_asked(&mut self) -> Option<u64> {
        let at = self.queue.iter().position(|id| {
            self.channels
                .get(id)
                .is_none_or(|channel| !channel.key.1.refresh)
        })?;
        self.queue.remove(at)
    }
}

#[derive(Default)]
pub struct Runner {
    state: Mutex<State>,
    asked: Condvar,
}

impl Runner {
    pub fn submit(
        self: &Arc<Self>,
        path: &Path,
        job: &Job,
        notify: impl Fn(u64) + Send + 'static,
    ) -> Status {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let key = (path.to_owned(), job.clone());
        if let Some(channel) = state.channels.get(&job.channel) {
            if channel.key == key {
                return channel
                    .result
                    .clone()
                    .map_or(Status::Pending, Status::Ready);
            }
            channel.generation.fetch_add(1, Ordering::AcqRel);
        }
        state.channels.insert(
            job.channel,
            Channel {
                key,
                generation: Arc::new(AtomicU64::new(0)),
                result: None,
                notify: Some(Box::new(notify)),
            },
        );
        if !state.queue.contains(&job.channel) {
            state.queue.push_back(job.channel);
        }
        self.asked.notify_one();
        if !state.running {
            state.running = true;
            let this = Arc::clone(self);
            std::thread::spawn(move || {
                loop {
                    let (path, job, generation) = {
                        let mut state = this.state.lock().unwrap_or_else(PoisonError::into_inner);
                        let id = loop {
                            if let Some(id) = state.take_asked() {
                                break id;
                            }
                            if state.queue.is_empty() {
                                state.running = false;
                                return;
                            }
                            let (held, paused) = this
                                .asked
                                .wait_timeout(state, REFRESH_PAUSE)
                                .unwrap_or_else(PoisonError::into_inner);
                            state = held;
                            if paused.timed_out()
                                && let Some(id) = state.queue.pop_front()
                            {
                                break id;
                            }
                        };
                        let Some(channel) = state.channels.get(&id) else {
                            continue;
                        };
                        (
                            channel.key.0.clone(),
                            channel.key.1.clone(),
                            Arc::clone(&channel.generation),
                        )
                    };
                    let result = read_file(
                        &path,
                        &job,
                        QueryControl {
                            generation: Arc::clone(&generation),
                            expected: 0,
                            steps: VM_STEP_BUDGET,
                        },
                    );
                    let mut state = this.state.lock().unwrap_or_else(PoisonError::into_inner);
                    if generation.load(Ordering::Acquire) != 0 {
                        continue;
                    }
                    let Some(channel) = state.channels.get_mut(&job.channel) else {
                        continue;
                    };
                    channel.result = Some(result);
                    let notify = channel.notify.take();
                    state.ready_channel = Some(job.channel);
                    drop(state);
                    if let Some(notify) = notify {
                        notify(job.channel);
                    }
                }
            });
        }
        Status::Pending
    }

    pub fn cancel(&self, channel: u64) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(channel) = state.channels.remove(&channel) {
            channel.generation.fetch_add(1, Ordering::AcqRel);
        }
        state.queue.retain(|id| *id != channel);
        if state.ready_channel == Some(channel) {
            state.ready_channel = None;
        }
    }

    pub fn invalidate(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        for channel in state.channels.values() {
            channel.generation.fetch_add(1, Ordering::AcqRel);
        }
        state.channels.clear();
        state.queue.clear();
        state.ready_channel = None;
    }

    pub fn is_ready(&self, channel: u64) -> bool {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .channels
            .get(&channel)
            .is_some_and(|channel| channel.result.is_some())
    }

    pub fn ready_channel(&self) -> Option<u64> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .ready_channel
    }
}

pub fn home_scope(query: &str) -> Option<(&'static str, String)> {
    let words: Vec<_> = query.split_whitespace().collect();
    if words.len() < 2 {
        return None;
    }
    for at in [0, words.len() - 1] {
        let word = words[at].to_lowercase();
        let app = match word.as_str() {
            "notes" => "notes",
            "photos" => "photos",
            "money" => "money",
            "locker" => "locker",
            "calendar" => "calendar",
            "reminders" => "reminders",
            "people" => "people",
            "docs" => "docs",
            _ => continue,
        };
        return Some((
            app,
            words
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != at)
                .map(|(_, w)| *w)
                .collect::<Vec<_>>()
                .join(" "),
        ));
    }
    None
}

pub fn load(search: &dyn Search, job: &Job, indexing: bool) -> Result<Batch, SearchError> {
    let mut request = job.request.clone();
    let mut scope = String::new();
    if job.home
        && let Some((app, term)) = home_scope(&request.query)
    {
        request.query = term;
        request.kinds = centraid_vault::index::SEARCHABLE
            .iter()
            .filter(|k| centraid_vault::index::app_of(**k) == app)
            .map(|k| k.as_str().to_owned())
            .collect();
        scope = app.to_owned();
    }
    let mut result = load_page(search, &request, job.home && scope.is_empty())?;
    if !scope.is_empty() && result.0.rows.is_empty() {
        scope.clear();
        result = load_page(search, &job.request, true)?;
    }
    let (page, corrected) = result;
    Ok(Batch {
        page,
        corrected,
        indexing,
        scope,
    })
}

#[derive(serde::Serialize, serde::Deserialize)]
struct CorrectionCursor {
    literal: Option<crate::PageCursor>,
    extra: Option<crate::PageCursor>,
    replacement: String,
    pending: Vec<Target>,
    seen: std::collections::BTreeSet<String>,
}

fn load_page(
    search: &dyn Search,
    request: &SearchRequest,
    grouped: bool,
) -> Result<(Page<Target>, String), SearchError> {
    let literal = crate::one_letter(&request.query).is_some()
        || crate::matching::tag_prefix(&request.query).is_some();
    if !literal
        && let Err(SearchError::NoSearchableWords { .. }) = crate::match_expression(&request.query)
    {
        return Ok((
            Page {
                rows: Vec::new(),
                next: None,
            },
            String::new(),
        ));
    }
    let run = |request: &SearchRequest| -> Result<Page<Target>, SearchError> {
        if grouped {
            let mut groups =
                EachRequest::new(request.kinds.clone(), &request.query, HOME_ROWS_PER_APP)
                    .excluding(request.excluded_ids.clone());
            groups.original_query.clone_from(&request.original_query);
            let rows = search.query_each(&Principal::Owner, &groups)?;
            return Ok(Page { rows, next: None });
        }
        match search.query(&Principal::Owner, request) {
            Ok(Answer::Data { page, .. }) => Ok(page),
            Err(SearchError::NoSearchableWords { .. }) => Ok(Page {
                rows: Vec::new(),
                next: None,
            }),
            Ok(Answer::Denied(_)) => Err(SearchError::IndexUnusable {
                detail: "search was refused".to_owned(),
            }),
            Err(e) => Err(e),
        }
    };
    if let Some(mut cursor) = request
        .page
        .after
        .as_ref()
        .and_then(|c| serde_json::from_str::<CorrectionCursor>(&c.sort_key).ok())
    {
        let mut rows = Vec::new();
        if let Some(after) = cursor.literal.take() {
            let mut literal = request.clone();
            literal.page.after = Some(after);
            let page = run(&literal)?;
            cursor.literal = page.next;
            rows.extend(
                page.rows
                    .into_iter()
                    .filter(|r| cursor.seen.insert(r.id.clone())),
            );
        }
        let mut pending = std::mem::take(&mut cursor.pending).into_iter();
        while rows.len() < request.page.limit {
            let Some(row) = pending.next() else { break };
            if cursor.seen.insert(row.id.clone()) {
                rows.push(row);
            }
        }
        cursor.pending = pending.collect();
        if rows.len() < request.page.limit
            && cursor.literal.is_none()
            && let Some(after) = cursor.extra.take()
        {
            let mut extra = request.clone();
            extra.query.clone_from(&cursor.replacement);
            extra.original_query = Some(request.query.clone());
            extra.page.after = Some(after);
            let page = run(&extra)?;
            cursor.extra = page.next;
            for row in page.rows {
                if !cursor.seen.contains(&row.id) {
                    if rows.len() < request.page.limit {
                        cursor.seen.insert(row.id.clone());
                        rows.push(row);
                    } else {
                        cursor.pending.push(row);
                    }
                }
            }
        }
        let corrected = cursor.replacement.clone();
        let next = correction_cursor(cursor)?;
        return Ok((Page { rows, next }, corrected));
    }
    let mut page = run(request)?;
    let mut corrected = request
        .original_query
        .as_ref()
        .map_or_else(String::new, |_| request.query.clone());
    if !literal && page.rows.len() < 3 && request.page.after.is_none() {
        let kinds: Vec<_> = request.kinds.iter().map(String::as_str).collect();
        let replacement = if page.rows.is_empty() {
            search.correct(&Principal::Owner, &kinds, &request.query)?
        } else {
            search.correct_thin(&Principal::Owner, &kinds, &request.query)?
        };
        if let Some(replacement) = replacement {
            let mut changed = request.clone();
            changed.query = replacement.clone();
            changed.original_query = Some(request.query.clone());
            let extra = run(&changed)?;
            let mut cursor = CorrectionCursor {
                literal: page.next.clone(),
                extra: extra.next,
                replacement: replacement.clone(),
                pending: Vec::new(),
                seen: page.rows.iter().map(|r| r.id.clone()).collect(),
            };
            let before = page.rows.len();
            for row in extra.rows {
                if !cursor.seen.contains(&row.id) {
                    if grouped || page.rows.len() < request.page.limit {
                        cursor.seen.insert(row.id.clone());
                        page.rows.push(row);
                    } else {
                        cursor.pending.push(row);
                    }
                }
            }
            if page.rows.len() > before {
                corrected = replacement;
                if !grouped {
                    page.next = correction_cursor(cursor)?;
                }
            }
        }
    }
    if grouped {
        page.rows.sort_by_key(|row| std::cmp::Reverse(row.score));
        let mut per_app = std::collections::HashMap::new();
        page.rows.retain(|row| {
            let app =
                centraid_vault::model::Kind::parse(&row.entity).map(centraid_vault::index::app_of);
            let count = per_app.entry(app).or_insert(0);
            *count += 1;
            *count <= HOME_ROWS_PER_APP
        });
    }
    Ok((page, corrected))
}

fn correction_cursor(cursor: CorrectionCursor) -> Result<Option<crate::PageCursor>, SearchError> {
    if cursor.literal.is_none() && cursor.extra.is_none() && cursor.pending.is_empty() {
        return Ok(None);
    }
    Ok(Some(crate::PageCursor {
        sort_key: serde_json::to_string(&cursor).map_err(|e| SearchError::Sqlite(e.to_string()))?,
        pk: String::new(),
    }))
}

fn read_file(path: &Path, job: &Job, control: QueryControl) -> Result<Batch, String> {
    let run = || -> Result<Batch, SearchError> {
        let mut connection = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(|e| SearchError::Sqlite(e.to_string()))?;
        centraid_vault::file::protection::unlock_search(&connection, path)
            .map_err(|e| SearchError::Sqlite(e.to_string()))?;
        connection
            .pragma_update(None, "query_only", true)
            .map_err(|e| SearchError::Sqlite(e.to_string()))?;
        install_budget(&mut connection, control)?;
        connection
            .execute_batch("BEGIN")
            .map_err(|e| SearchError::Sqlite(e.to_string()))?;
        let words = centraid_vault::words::Words::default();
        let door = SqliteDoor::open(&connection, &words)?;
        load(&door, job, door.indexing()?)
    };
    run().map_err(|e| e.to_string())
}
