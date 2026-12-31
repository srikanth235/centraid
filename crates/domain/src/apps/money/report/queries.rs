use crate::apps::{id, opt_id};
use crate::read::{MAX_PAGE, ParamTy, Read, ReadDecl, Shape, asc, asc_id, param, read};

use super::spent::{BUCKETS, Largest, SpentRow};
use super::{CategoryRow, DetailRow, Monthly, Payment};

macro_rules! months {
    ($amount:literal) => {
        months!($amount; 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11,
            12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23)
    };
    ($amount:literal; $($offset:literal),+) => {
        concat!($(
            ", SUM(", $amount, ") FILTER (WHERE substr(t.posted_on,1,7) = \
               substr(date(:to_day,'start of month','-", $offset, " months'),1,7))"
        ),+)
    };
}

macro_rules! posted {
    () => {
        " CROSS JOIN account a ON a.id = t.account_id \
          CROSS JOIN entity ae ON ae.id = a.id \
          WHERE t.posted_on BETWEEN :from_day AND :to_day AND t.status = 'posted' \
            AND a.currency = :currency AND ae.deleted_at IS NULL AND e.deleted_at IS NULL \
            AND NOT EXISTS (SELECT 1 FROM transfer tr WHERE tr.outflow_id = t.id) \
            AND NOT EXISTS (SELECT 1 FROM transfer tr WHERE tr.inflow_id = t.id) "
    };
}

macro_rules! payments {
    () => {
        " COUNT(*) FILTER (WHERE t.posted_on >= :start_day AND (s.category_id IS NULL OR ( \
            SELECT MIN(p.position) = s.position AND SUM(p.amount_minor) < 0 \
            FROM txn_split p INDEXED BY split_by_txn_category \
            WHERE p.txn_id = s.txn_id AND p.category_id = s.category_id))) AS payments "
    };
}

pub const OVERVIEW: Read<CategoryRow> = read(
    ReadDecl {
        name: "money.report",
        shape: Shape::PagedList,
        sql: concat!(
            "SELECT s.category_id AS category_key, s.category_id, c.title, ",
            payments!(),
            months!("s.amount_minor"),
            " FROM txn_split s INDEXED BY txn_split_by_category \
              CROSS JOIN txn t ON t.id = s.txn_id \
              CROSS JOIN entity e ON e.id = t.id \
              CROSS JOIN entity c ON c.id = s.category_id ",
            posted!(),
            " AND s.category_id > :after_id AND c.deleted_at IS NULL \
              GROUP BY s.category_id COLLATE BINARY \
              UNION ALL \
              SELECT x'00', NULL, NULL, COUNT(*) FILTER (WHERE t.posted_on >= :start_day)",
            months!("t.amount_minor"),
            " FROM txn t INDEXED BY txn_by_day CROSS JOIN entity e ON e.id = t.id ",
            posted!(),
            " AND x'00' > :after_id AND t.amount_minor < 0 \
              AND NOT EXISTS (SELECT 1 FROM txn_split s WHERE s.txn_id = t.id) \
              HAVING COUNT(*) > 0 \
              ORDER BY category_key LIMIT :n"
        ),
        params: &[
            param("currency", ParamTy::Text),
            param("from_day", ParamTy::Day),
            param("start_day", ParamTy::Day),
            param("to_day", ParamTy::Day),
        ],
        reads: &["txn", "account", "txn_split", "transfer"],
        across: &["entity"],
        bound: MAX_PAGE,
        cursor: &[asc_id("category_key", "after_id")],
    },
    |row| {
        Ok(CategoryRow {
            category_id: opt_id(row, "category_id")?,
            title: row.get("title")?,
            payments: row.get("payments")?,
            amounts: monthly(row, 4)?,
        })
    },
);

macro_rules! category {
    () => {
        concat!(
            " LEFT JOIN txn_split s INDEXED BY split_by_txn_category ON s.txn_id = t.id ",
            posted!(),
            " AND coalesce(s.category_id,x'') = :category \
              AND (s.category_id IS NOT NULL OR t.amount_minor < 0) "
        )
    };
}

macro_rules! charges {
    () => {
        concat!(
            "SELECT t.id, e.title, t.posted_on, SUM(coalesce(s.amount_minor,t.amount_minor)) AS paid \
             FROM txn t INDEXED BY txn_by_day CROSS JOIN entity e ON e.id = t.id ",
            category!(),
            " AND t.posted_on >= :start_day AND :after_kind = '' \
              GROUP BY t.posted_on, t.id HAVING paid < 0"
        )
    };
}

macro_rules! largest {
    () => {
        "MAX(CAST(printf('%019d', -(paid + 1)) || posted_on || id AS BLOB))"
    };
}

macro_rules! payment {
    ($order:literal) => {
        concat!(
            " UNION ALL SELECT '', '",
            $order,
            "', title, id, posted_on, paid, ",
            largest!(),
            ", NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL, \
               NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL \
              FROM (",
            charges!(),
            ") "
        )
    };
}

pub const CATEGORY: Read<DetailRow> = read(
    ReadDecl {
        name: "money.report_category",
        shape: Shape::PagedList,
        sql: concat!(
            "SELECT e.title AS sort_title, e.kind AS sort_kind, MIN(e.title) AS payee, \
                    NULL AS id, NULL AS posted_on, NULL AS paid, ",
            payments!(),
            months!("coalesce(s.amount_minor,t.amount_minor)"),
            " FROM entity e INDEXED BY entity_by_title_nocase CROSS JOIN txn t ON t.id = e.id ",
            category!(),
            " AND e.kind = 'transaction' AND e.title COLLATE NOCASE >= :after_title \
              AND (e.title COLLATE NOCASE,e.kind) > (:after_title,:after_kind) \
              GROUP BY e.title COLLATE NOCASE, e.kind COLLATE BINARY ",
            payment!("first"),
            " HAVING COUNT(*) > 0 ",
            payment!("second"),
            " WHERE id <> (SELECT id FROM (SELECT id, ",
            largest!(),
            " FROM (",
            charges!(),
            "))) \
              HAVING COUNT(*) > 0 \
              ORDER BY sort_title COLLATE NOCASE, sort_kind LIMIT :n"
        ),
        params: &[
            param("currency", ParamTy::Text),
            param("from_day", ParamTy::Day),
            param("start_day", ParamTy::Day),
            param("to_day", ParamTy::Day),
            param("category", ParamTy::OptId),
        ],
        reads: &["txn", "account", "txn_split", "transfer"],
        across: &["entity"],
        bound: MAX_PAGE,
        cursor: &[
            asc("sort_title", "after_title"),
            asc("sort_kind", "after_kind"),
        ],
    },
    |row| {
        if row.get::<_, String>("sort_kind")? == "transaction" {
            Ok(DetailRow::Payee {
                title: row.get("payee")?,
                payments: row.get("payments")?,
                amounts: Box::new(monthly(row, 7)?),
            })
        } else {
            Ok(DetailRow::Payment(Payment {
                id: id(row, "id")?,
                payee: row.get("payee")?,
                posted_on: row.get("posted_on")?,
                amount_minor: row.get("paid")?,
            }))
        }
    },
);

macro_rules! buckets {
    ($amount:literal) => {
        buckets!($amount; 0 1, 1 2, 2 3, 3 4, 4 5, 5 6, 6 7, 7 8, 8 9, 9 10, 10 11, 11 12, 12 13)
    };
    ($amount:literal; $($from:literal $to:literal),+) => {
        concat!($(
            ", SUM(", $amount, ") FILTER (WHERE t.posted_on >= :d", $from,
            " AND t.posted_on < :d", $to, ")"
        ),+)
    };
}

macro_rules! titled {
    () => {
        " AND (:title = '' OR instr(lower(e.title), :title) > 0) "
    };
}

/// What each category moved in up to [`BUCKETS`] runs of days, and the payments that have none.
pub const SPENT: Read<SpentRow> = read(
    ReadDecl {
        name: "money.spent",
        shape: Shape::PagedList,
        sql: concat!(
            "SELECT s.category_id AS category_key, s.category_id, c.title, \
                    coalesce(MIN(t.id) FILTER (WHERE s.amount_minor < 0) \
                      <> MAX(t.id) FILTER (WHERE s.amount_minor < 0), 0) AS several",
            buckets!("s.amount_minor"),
            " FROM txn_split s INDEXED BY txn_split_by_category \
              CROSS JOIN txn t ON t.id = s.txn_id \
              CROSS JOIN entity e ON e.id = t.id \
              CROSS JOIN entity c ON c.id = s.category_id ",
            posted!(),
            titled!(),
            " AND s.category_id > :after_id AND c.deleted_at IS NULL \
              GROUP BY s.category_id COLLATE BINARY \
              UNION ALL \
              SELECT x'00', NULL, NULL, COUNT(*) > 1",
            buckets!("t.amount_minor"),
            " FROM txn t INDEXED BY txn_by_day CROSS JOIN entity e ON e.id = t.id ",
            posted!(),
            titled!(),
            " AND x'00' > :after_id AND t.amount_minor < 0 \
              AND NOT EXISTS (SELECT 1 FROM txn_split s WHERE s.txn_id = t.id) \
              HAVING COUNT(*) > 0 \
              ORDER BY category_key LIMIT :n"
        ),
        params: &[
            param("currency", ParamTy::Text),
            param("title", ParamTy::Text),
            param("from_day", ParamTy::Day),
            param("to_day", ParamTy::Day),
            param("d0", ParamTy::Text),
            param("d1", ParamTy::Text),
            param("d2", ParamTy::Text),
            param("d3", ParamTy::Text),
            param("d4", ParamTy::Text),
            param("d5", ParamTy::Text),
            param("d6", ParamTy::Text),
            param("d7", ParamTy::Text),
            param("d8", ParamTy::Text),
            param("d9", ParamTy::Text),
            param("d10", ParamTy::Text),
            param("d11", ParamTy::Text),
            param("d12", ParamTy::Text),
            param("d13", ParamTy::Text),
        ],
        reads: &["txn", "account", "txn_split", "transfer"],
        across: &["entity"],
        bound: MAX_PAGE,
        cursor: &[asc_id("category_key", "after_id")],
    },
    |row| {
        let mut amounts = [None; BUCKETS];
        for (at, amount) in amounts.iter_mut().enumerate() {
            *amount = row.get(4 + at)?;
        }
        Ok(SpentRow {
            category_id: opt_id(row, "category_id")?,
            title: row.get("title")?,
            several: row.get("several")?,
            amounts,
        })
    },
);

/// The largest payment between two days, in one category or in all, and how many there were.
pub const LARGEST: Read<Largest> = read(
    ReadDecl {
        name: "money.largest_payment",
        shape: Shape::Aggregate,
        sql: concat!(
            "SELECT id, title, posted_on, paid, COUNT(*) AS payments, ",
            largest!(),
            " AS pick FROM (SELECT t.id, e.title, t.posted_on, \
              CASE WHEN :category = x'' THEN t.amount_minor ELSE ( \
                SELECT SUM(p.amount_minor) FROM txn_split p INDEXED BY split_by_txn_category \
                WHERE p.txn_id = t.id AND p.category_id = :category) END AS paid \
              FROM txn t INDEXED BY txn_by_day CROSS JOIN entity e ON e.id = t.id ",
            posted!(),
            titled!(),
            ") WHERE paid < 0 HAVING COUNT(*) > 0"
        ),
        params: &[
            param("currency", ParamTy::Text),
            param("title", ParamTy::Text),
            param("from_day", ParamTy::Day),
            param("to_day", ParamTy::Day),
            param("category", ParamTy::OptId),
        ],
        reads: &["txn", "account", "txn_split", "transfer"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    |row| {
        Ok(Largest {
            id: id(row, "id")?,
            title: row.get("title")?,
            posted_on: row.get("posted_on")?,
            amount_minor: row.get::<_, i64>("paid")?.saturating_neg(),
            payments: row.get("payments")?,
        })
    },
);

fn monthly(row: &rusqlite::Row<'_>, start: usize) -> rusqlite::Result<Monthly> {
    let mut amounts = [None; 24];
    for (offset, value) in amounts.iter_mut().enumerate() {
        *value = row.get(start + offset)?;
    }
    Ok(amounts)
}
