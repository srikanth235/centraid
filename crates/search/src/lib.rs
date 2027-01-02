#![forbid(unsafe_code)]
pub mod matching;
pub mod page;
pub mod ranking;
pub mod runner;
pub mod snippet;
pub mod sqlite;

pub use matching::{
    MAX_MATCH_TOKENS, MIN_WORD_LETTERS, match_expression, one_letter, title_expression,
};
pub use page::{Page, PageCursor, PageRequest};
pub use sqlite::{SqliteDoor, TAIL_ROWS};

pub const MAX_MATCH_ROWS: usize = 1_000;

pub const THIN_ANSWER: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Principal {
    Owner,
    App { app_id: String },
}

impl Principal {
    #[must_use]
    pub fn app_id(&self) -> Option<&str> {
        match self {
            Self::Owner => None,
            Self::App { app_id } => Some(app_id),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchRequest {
    pub kinds: Vec<String>,
    pub mode: SearchMode,
    pub include_metrics: bool,
    pub include_related: bool,
    pub original_query: Option<String>,
    pub query: String,
    pub page: PageRequest,
    pub excluded_ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SearchMode {
    #[default]
    All,
    Any,
    Mention,
    LinkPicker,
}

impl SearchRequest {
    #[must_use]
    pub fn new(kind: impl Into<String>, query: impl Into<String>, limit: usize) -> Self {
        Self::across([kind.into()], query, limit)
    }

    #[must_use]
    pub fn across(
        kinds: impl IntoIterator<Item = String>,
        query: impl Into<String>,
        limit: usize,
    ) -> Self {
        let mut kinds: Vec<String> = kinds.into_iter().collect();
        let include_metrics = kinds.iter().any(|s| s == "metric");
        kinds.retain(|s| s != "metric");
        Self {
            kinds,
            mode: SearchMode::All,
            include_metrics,
            include_related: true,
            original_query: None,
            query: query.into(),
            page: PageRequest::first(limit),
            excluded_ids: Vec::new(),
        }
    }

    pub fn any_words(mut self) -> Self {
        self.mode = SearchMode::Any;
        self
    }

    #[must_use]
    pub fn direct(mut self) -> Self {
        self.include_related = false;
        self
    }

    pub fn mentions(query: impl Into<String>, limit: usize) -> Self {
        let mut r = Self::across(Vec::<String>::new(), query, limit);
        r.mode = SearchMode::Mention;
        r.include_related = false;
        r
    }

    pub fn link_picker(query: impl Into<String>, limit: usize) -> Self {
        let mut request = Self::mentions(query, limit);
        request.mode = SearchMode::LinkPicker;
        request
    }

    #[must_use]
    pub fn excluding(mut self, ids: Vec<String>) -> Self {
        self.excluded_ids = ids;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EachRequest {
    pub kinds: Vec<String>,
    pub original_query: Option<String>,
    pub query: String,
    pub per_kind: usize,
    pub excluded_ids: Vec<String>,
}

impl EachRequest {
    #[must_use]
    pub fn new(
        kinds: impl IntoIterator<Item = String>,
        query: impl Into<String>,
        per_kind: usize,
    ) -> Self {
        Self {
            kinds: kinds.into_iter().collect(),
            original_query: None,
            query: query.into(),
            per_kind,
            excluded_ids: Vec::new(),
        }
    }

    #[must_use]
    pub fn excluding(mut self, ids: Vec<String>) -> Self {
        self.excluded_ids = ids;
        self
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Denial {
    pub code: Option<String>,
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Denied(Denial),
    Data { page: Page<Target>, window: usize },
}

impl Answer {
    #[must_use]
    pub fn targets(&self) -> Option<&[Target]> {
        match self {
            Self::Data { page, .. } => Some(&page.rows),
            Self::Denied(_) => None,
        }
    }

    #[must_use]
    pub const fn window(&self) -> Option<usize> {
        match self {
            Self::Data { window, .. } => Some(*window),
            Self::Denied(_) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchedIn {
    #[default]
    Text,
    Tag,
    Context,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Target {
    #[serde(rename = "type")]
    pub entity: String,
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub snippet: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_earlier_version: bool,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub score: i64,
    #[serde(default)]
    pub title_highlights: Vec<Highlight>,
    #[serde(default)]
    pub snippet_highlights: Vec<Highlight>,
    #[serde(default)]
    pub matched_in: MatchedIn,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Highlight {
    pub start: u32,
    pub length: u32,
}

pub trait Search {
    fn query(&self, principal: &Principal, request: &SearchRequest) -> Result<Answer, SearchError>;

    fn query_each(
        &self,
        principal: &Principal,
        request: &EachRequest,
    ) -> Result<Vec<Target>, SearchError> {
        let kinds: Vec<String> = if request.kinds.is_empty() {
            centraid_vault::index::SEARCHABLE
                .iter()
                .map(|kind| kind.as_str().to_owned())
                .collect()
        } else {
            request.kinds.clone()
        };
        let mut targets = Vec::new();
        for kind in kinds {
            let mut one = SearchRequest::new(kind, request.query.clone(), request.per_kind)
                .excluding(request.excluded_ids.clone());
            one.original_query.clone_from(&request.original_query);
            if let Answer::Data { page, .. } = self.query(principal, &one)? {
                targets.extend(page.rows);
            }
        }
        Ok(targets)
    }

    fn correct(
        &self,
        principal: &Principal,
        entities: &[&str],
        query: &str,
    ) -> Result<Option<String>, SearchError> {
        let _ = (principal, entities, query);
        Ok(None)
    }

    fn correct_thin(
        &self,
        principal: &Principal,
        entities: &[&str],
        query: &str,
    ) -> Result<Option<String>, SearchError> {
        self.correct(principal, entities, query)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SearchError {
    #[error(
        "`{kind}` is not a kind the vault searches: its index holds {count} kinds, and a secret cannot become one (#1135)"
    )]
    NotSearchable { kind: String, count: usize },

    #[error("\"{query}\" has no searchable words")]
    NoSearchableWords { query: String },

    #[error("the search index is not usable: {detail}")]
    IndexUnusable { detail: String },

    #[error("{0}")]
    Window(#[from] centraid_domain::error::KitError),

    #[error("search: {0}")]
    Sqlite(String),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_keeps_denied_and_empty_apart() {
        let denied = Answer::Denied(Denial::default());
        assert!(denied.targets().is_none());
        assert!(denied.window().is_none());
        let empty = Answer::Data {
            page: Page {
                rows: Vec::new(),
                next: None,
            },
            window: 8,
        };
        assert_eq!(empty.targets().map(<[Target]>::len), Some(0));
        assert_eq!(empty.window(), Some(8));
    }

    #[test]
    fn a_principal_never_reports_an_unknown_app() {
        assert_eq!(Principal::Owner.app_id(), None);
        assert_eq!(
            Principal::App {
                app_id: "notes".to_owned()
            }
            .app_id(),
            Some("notes")
        );
    }
}
