use crate::sqlite::{QueryControl, VM_STEP_BUDGET, install_budget};
use crate::{
    Answer, EachRequest, Page, Principal, Search, SearchError, SearchRequest, SqliteDoor, Target,
};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex, PoisonError,
    atomic::{AtomicU64, Ordering},
};

const HOME_ROWS_PER_APP: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Job {
    pub channel: u64,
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

#[derive(Default)]
struct State {
    latest: Option<(PathBuf, Job)>,
    result: Option<Result<Batch, String>>,
    running: bool,
}

#[derive(Default)]
pub struct Runner {
    generation: Arc<AtomicU64>,
    state: Mutex<State>,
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
        if state.latest.as_ref() == Some(&key) {
            return state.result.clone().map_or(Status::Pending, Status::Ready);
        }
        self.generation.fetch_add(1, Ordering::AcqRel);
        state.latest = Some(key);
        state.result = None;
        if !state.running {
            state.running = true;
            let this = Arc::clone(self);
            std::thread::spawn(move || {
                loop {
                    let (path, job, generation) = {
                        let mut state = this.state.lock().unwrap_or_else(PoisonError::into_inner);
                        let Some((path, job)) = state.latest.clone() else {
                            state.running = false;
                            return;
                        };
                        (path, job, this.generation.load(Ordering::Acquire))
                    };
                    let result = read_file(
                        &path,
                        &job,
                        QueryControl {
                            generation: Arc::clone(&this.generation),
                            expected: generation,
                            steps: VM_STEP_BUDGET,
                        },
                    );
                    let mut state = this.state.lock().unwrap_or_else(PoisonError::into_inner);
                    if this.generation.load(Ordering::Acquire) != generation {
                        continue;
                    }
                    state.result = Some(result);
                    state.running = false;
                    drop(state);
                    notify(job.channel);
                    break;
                }
            });
        }
        Status::Pending
    }
    pub fn invalidate(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        self.generation.fetch_add(1, Ordering::AcqRel);
        state.latest = None;
        state.result = None;
    }

    pub fn ready_channel(&self) -> Option<u64> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.result.as_ref()?;
        state.latest.as_ref().map(|(_, job)| job.channel)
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

fn load_page(
    search: &dyn Search,
    request: &SearchRequest,
    grouped: bool,
) -> Result<(Page<Target>, String), SearchError> {
    if let Err(SearchError::NoSearchableWords { .. }) = crate::match_expression(&request.query) {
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
    let mut page = run(request)?;
    let mut corrected = request
        .original_query
        .as_ref()
        .map_or_else(String::new, |_| request.query.clone());
    if page.rows.len() < 3 && request.page.after.is_none() {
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
            let before = page.rows.len();
            for row in extra.rows {
                if !page.rows.iter().any(|r| r.id == row.id) {
                    page.rows.push(row);
                }
            }
            if page.rows.len() > before {
                corrected = replacement;
                page.next = extra.next;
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

fn read_file(path: &Path, job: &Job, control: QueryControl) -> Result<Batch, String> {
    let run = || -> Result<Batch, SearchError> {
        let mut connection = rusqlite::Connection::open_with_flags(
            path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(|e| SearchError::Sqlite(e.to_string()))?;
        let index = centraid_vault::index::index_file_for(path);
        let index = index
            .to_string_lossy()
            .replace('%', "%25")
            .replace('?', "%3F")
            .replace('#', "%23");
        connection
            .execute(
                "ATTACH DATABASE ?1 AS ix",
                [format!("file:{index}?mode=ro")],
            )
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
