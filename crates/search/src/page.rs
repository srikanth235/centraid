//! Search page window and keyset cursor types.

use centraid_domain::error::{KitError, KitResult};

/// Where a search page stopped: the last row's sort key and primary key.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PageCursor {
    #[serde(rename = "sortKey")]
    pub sort_key: String,
    pub pk: String,
}

/// A window, and where to start it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageRequest {
    pub limit: usize,
    /// `None` means the first page.
    pub after: Option<PageCursor>,
}

impl PageRequest {
    /// The first page of `limit` rows.
    #[must_use]
    pub const fn first(limit: usize) -> Self {
        Self { limit, after: None }
    }

    /// The page after `cursor`.
    #[must_use]
    pub const fn after(limit: usize, cursor: PageCursor) -> Self {
        Self {
            limit,
            after: Some(cursor),
        }
    }
}

/// One page of rows, and the cursor to continue from.
#[derive(Debug, Clone, PartialEq)]
pub struct Page<Row> {
    pub rows: Vec<Row>,
    pub next: Option<PageCursor>,
}

/// The ceiling a search page clamps to.
pub const MAX_PAGE_ROWS: usize = 500;

/// The number of rows asked of SQLite: the clamped window plus one probe row.
pub fn probe_limit(request: &PageRequest) -> KitResult<usize> {
    if request.limit < 1 {
        return Err(KitError::BadLimit {
            limit: request.limit,
        });
    }
    Ok(request.limit.min(MAX_PAGE_ROWS) + 1)
}

/// Build a page from `probe_limit` fetched rows, dropping the probe and deriving `next`.
pub fn page_of<Row, F>(fetched: Vec<Row>, request: &PageRequest, key_of: F) -> KitResult<Page<Row>>
where
    F: Fn(&Row) -> KitResult<PageCursor>,
{
    if request.limit < 1 {
        return Err(KitError::BadLimit {
            limit: request.limit,
        });
    }
    let window = request.limit.min(MAX_PAGE_ROWS);
    let filled = fetched.len() > window;
    let mut rows = fetched;
    rows.truncate(window);
    let next = match (filled, rows.last()) {
        (true, Some(last)) => Some(key_of(last)?),
        _ => None,
    };
    Ok(Page { rows, next })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(row: &(String, String)) -> KitResult<PageCursor> {
        Ok(PageCursor {
            sort_key: row.0.clone(),
            pk: row.1.clone(),
        })
    }

    #[test]
    fn a_zero_window_is_refused_by_both_ends() {
        let request = PageRequest::first(0);
        assert!(matches!(
            probe_limit(&request),
            Err(KitError::BadLimit { limit: 0 })
        ));
        assert!(matches!(
            page_of(Vec::<(String, String)>::new(), &request, key),
            Err(KitError::BadLimit { limit: 0 })
        ));
    }

    #[test]
    fn the_probe_is_the_window_plus_one_and_the_ceiling_clamps() {
        assert_eq!(probe_limit(&PageRequest::first(10)).unwrap(), 11);
        assert_eq!(probe_limit(&PageRequest::first(10_000)).unwrap(), 501);
    }

    #[test]
    fn next_is_absent_when_the_rows_ended() {
        let rows = vec![("a".to_owned(), "1".to_owned())];
        let page = page_of(rows, &PageRequest::first(2), key).unwrap();
        assert_eq!(page.rows.len(), 1);
        assert_eq!(page.next, None);
    }

    #[test]
    fn the_probe_row_is_dropped_and_becomes_the_cursor_of_the_last_survivor() {
        let rows = vec![
            ("a".to_owned(), "1".to_owned()),
            ("b".to_owned(), "2".to_owned()),
            ("c".to_owned(), "3".to_owned()),
        ];
        let page = page_of(rows, &PageRequest::first(2), key).unwrap();
        assert_eq!(page.rows.len(), 2);
        assert_eq!(
            page.next,
            Some(PageCursor {
                sort_key: "b".to_owned(),
                pk: "2".to_owned()
            })
        );
    }
}
