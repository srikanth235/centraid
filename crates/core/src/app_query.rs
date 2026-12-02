//! Shell app queries run in the core (`chat_threads`, `chat_thread`, `chat_card`) and time zone
//! resolution ([`zone_of`]).

use std::cell::RefCell;
use std::collections::BTreeSet;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::error::{KitError, KitResult};
use centraid_vault::Vault;
use centraid_vault::time::zone::{FireZone, ZoneUnset};

use crate::error::{CoreError, Result};

pub(crate) mod chat;

/// Answer one app query against the open vault.
pub fn answer(vault: &Vault, request: &wire::AppQueryRequest) -> Result<wire::AppQueryResponse> {
    answer_recording(vault, request, &mut BTreeSet::new())
}

/// [`answer`], returning the set of tables touched (empty for chat queries).
pub(crate) fn answer_recording(
    vault: &Vault,
    request: &wire::AppQueryRequest,
    tables: &mut BTreeSet<String>,
) -> Result<wire::AppQueryResponse> {
    use wire::app_query_request::Query as Q;
    let Some(query) = &request.query else {
        return Err(CoreError::InvalidRequest {
            detail: "an app query names no query".to_owned(),
        });
    };
    let failure = SearchFailure::new();
    let answer = match query {
        Q::ChatThreads(asked) => chat::threads(vault, &failure, asked)?,
        Q::ChatThread(asked) => chat::thread(vault, asked)?,
        Q::ChatCard(asked) => chat::card(vault, asked)?,
    };
    tables.clear();
    Ok(wire::AppQueryResponse {
        answer: Some(answer),
    })
}

fn non_empty(value: &str) -> Option<&str> {
    (!value.is_empty()).then_some(value)
}

/// Resolve the IANA time zone for a query: the request's `tz`, else the vault's own, else refuse.
pub(crate) fn zone_of(vault: &Vault, stated: &str) -> Result<FireZone> {
    let stated = non_empty(stated.trim());
    let vault_zone = match stated {
        Some(_) => None,
        None => vault.time_zone()?,
    };
    FireZone::resolve(stated, vault_zone.as_deref()).map_err(|unset| CoreError::InvalidRequest {
        detail: match unset {
            ZoneUnset::Missing => "a query states no `tz` and this vault's settings \
                                   name no zone; the device's own zone is the answer, and \
                                   00:00Z is somebody else's midnight"
                .to_owned(),
            ZoneUnset::Unknown { name } => {
                format!("`{name}` is not a time zone this build's bundled database knows")
            }
        },
    })
}

/// Records the first failure from a search/vault read during a chat thread search.
pub(crate) struct SearchFailure {
    failure: RefCell<Option<CoreError>>,
}

impl SearchFailure {
    pub(crate) const fn new() -> Self {
        Self {
            failure: RefCell::new(None),
        }
    }

    pub(crate) fn keep(&self, failure: CoreError) {
        let mut kept = self.failure.borrow_mut();
        if kept.is_none() {
            *kept = Some(failure);
        }
    }
}

fn settle<T>(
    failure: &SearchFailure,
    loaded: KitResult<(T, Option<centraid_domain::Denial>)>,
    data: impl FnOnce(T) -> wire::app_query_response::Answer,
) -> Result<wire::app_query_response::Answer> {
    if let Some(failure) = failure.failure.borrow_mut().take() {
        return Err(failure);
    }
    match loaded {
        Ok((_, Some(denial))) => Ok(wire::app_query_response::Answer::Denied(
            wire::AppQueryDenial {
                code: denial.code,
                message: denial.message,
            },
        )),
        Ok((value, None)) => Ok(data(value)),
        Err(KitError::FanOutExceeded { query, cap }) => {
            Err(CoreError::ReadBoundReached { query, cap })
        }
        Err(other) => Err(CoreError::Invariant {
            context: format!("an app query broke its own read contract: {other}"),
        }),
    }
}

struct RecordingSearch<'a> {
    inner: &'a dyn centraid_search::Search,
    failure: &'a SearchFailure,
}

impl centraid_search::Search for RecordingSearch<'_> {
    fn query(
        &self,
        principal: &centraid_search::Principal,
        request: &centraid_search::SearchRequest,
    ) -> std::result::Result<centraid_search::Answer, centraid_search::SearchError> {
        self.inner
            .query(principal, request)
            .inspect_err(|error| self.keep(error))
    }

    fn query_each(
        &self,
        principal: &centraid_search::Principal,
        request: &centraid_search::EachRequest,
    ) -> std::result::Result<Vec<centraid_search::Target>, centraid_search::SearchError> {
        self.inner
            .query_each(principal, request)
            .inspect_err(|error| self.keep(error))
    }

    fn correct_thin(
        &self,
        principal: &centraid_search::Principal,
        entities: &[&str],
        query: &str,
    ) -> std::result::Result<Option<String>, centraid_search::SearchError> {
        self.inner
            .correct_thin(principal, entities, query)
            .inspect_err(|error| self.keep(error))
    }

    fn correct(
        &self,
        principal: &centraid_search::Principal,
        entities: &[&str],
        query: &str,
    ) -> std::result::Result<Option<String>, centraid_search::SearchError> {
        self.inner
            .correct(principal, entities, query)
            .inspect_err(|error| self.keep(error))
    }
}

impl RecordingSearch<'_> {
    fn keep(&self, error: &centraid_search::SearchError) {
        if !matches!(
            error,
            centraid_search::SearchError::NoSearchableWords { .. }
        ) {
            self.failure.keep(CoreError::Invariant {
                context: format!("the search index refused: {error}"),
            });
        }
    }
}

type Corrected<T> = ((T, String), Option<centraid_domain::Denial>);

const FILL_BELOW: usize = centraid_search::THIN_ANSWER;

fn corrected_search<T>(
    search: &dyn centraid_search::Search,
    entities: &[&str],
    term: &str,
    rows: impl Fn(&T) -> usize,
    fill: impl Fn(T, T) -> T,
    mut run: impl FnMut(&str) -> KitResult<(T, Option<centraid_domain::Denial>)>,
) -> KitResult<Corrected<T>> {
    let (exact, denial) = run(term)?;
    if denial.is_some() || rows(&exact) >= FILL_BELOW || term.trim().is_empty() {
        return Ok(((exact, String::new()), denial));
    }
    let principal = centraid_search::Principal::Owner;
    let corrected = if rows(&exact) == 0 {
        search.correct(&principal, entities, term)
    } else {
        search.correct_thin(&principal, entities, term)
    };
    let Ok(Some(words)) = corrected else {
        return Ok(((exact, String::new()), None));
    };
    let (again, denial) = run(&words)?;
    if denial.is_some() || rows(&again) == 0 {
        return Ok(((exact, String::new()), None));
    }
    let had = rows(&exact);
    let filled = fill(exact, again);
    if rows(&filled) > had {
        Ok(((filled, words), None))
    } else {
        Ok(((filled, String::new()), None))
    }
}

fn filled<R, K: Ord>(
    mut exact: Vec<R>,
    extra: Vec<R>,
    window: usize,
    key: impl Fn(&R) -> K,
) -> Vec<R> {
    let mut seen: std::collections::BTreeSet<K> = exact.iter().map(&key).collect();
    for row in extra {
        if exact.len() >= window {
            break;
        }
        if seen.insert(key(&row)) {
            exact.push(row);
        }
    }
    exact
}
