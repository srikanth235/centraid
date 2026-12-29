use crate::apps::{id, opt_id};
use crate::read::{MAX_PAGE, ParamTy, Read, ReadDecl, Shape, asc, asc_id, param, read};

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
        " COUNT(*) FILTER (WHERE t.posted_on >= :start_day \
            AND coalesce(s.amount_minor,t.amount_minor) < 0 \
            AND NOT EXISTS (SELECT 1 FROM txn_split p WHERE p.txn_id = s.txn_id \
                AND p.category_id = s.category_id AND p.position < s.position \
                AND p.amount_minor < 0)) AS payments "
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
            " AND e.kind = 'txn' AND e.title COLLATE NOCASE >= :after_title \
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
        if row.get::<_, String>("sort_kind")? == "txn" {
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

fn monthly(row: &rusqlite::Row<'_>, start: usize) -> rusqlite::Result<Monthly> {
    let mut amounts = [None; 24];
    for (offset, value) in amounts.iter_mut().enumerate() {
        *value = row.get(start + offset)?;
    }
    Ok(amounts)
}
