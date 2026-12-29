use std::collections::BTreeSet;

use rusqlite::Row;

pub use centraid_vault::commands::money_repeat::{Mode, Payment, Term, payment_days};

use crate::apps::{id, opt_id};
use crate::read::{
    Answer, Args, DEFAULT_PAGE, ParamTy, Read, ReadDecl, Reader, Shape, asc, asc_id, asc_int,
    param, read,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repeat {
    pub id: String,
    pub revision: i64,
    pub account_id: String,
    pub currency: String,
    pub to_account_id: Option<String>,
    pub to_currency: Option<String>,
    pub source_id: Option<String>,
    pub effective_on: String,
    pub term: Term,
}

impl Repeat {
    pub(super) fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "repeat_id")?,
            revision: row.get("head")?,
            account_id: id(row, "account_id")?,
            currency: row.get("currency")?,
            to_account_id: opt_id(row, "to_account_id")?,
            to_currency: row.get("to_currency")?,
            source_id: opt_id(row, "source_id")?,
            effective_on: row.get("effective_on")?,
            term: Term::of(row)?,
        })
    }

    #[must_use]
    pub fn next_three(&self, from: &str) -> Vec<String> {
        payment_days(
            &self.term.rrule,
            &self.term.starts_on,
            from.max(&self.effective_on),
            "9999-12-31",
            3,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepeatWindow {
    pub repeat: Repeat,
    pub days: Vec<String>,
    pub linked_bill_days: BTreeSet<String>,
    /// The one day whose alert was put off, and the instant it sounds instead.
    pub snoozed: Option<(String, i64)>,
}

impl RepeatWindow {
    fn due(row: &Row<'_>) -> rusqlite::Result<Self> {
        let day: Option<String> = row.get("snoozed_day")?;
        Ok(Self {
            snoozed: day.zip(row.get("snoozed_until")?),
            ..Self::of(row)?
        })
    }

    pub(super) fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        let repeat = Repeat::of(row)?;
        let lo: String = row.get("lo")?;
        let hi: String = row.get("hi")?;
        let cutoff: Option<String> = row.get("cutoff")?;
        let handled: Option<String> = row.get("handled")?;
        let bills: Option<String> = row.get("linked_bills")?;
        let handled: BTreeSet<_> = handled.as_deref().unwrap_or_default().split(',').collect();
        let mut days = payment_days(
            &repeat.term.rrule,
            &repeat.term.starts_on,
            lo.as_str().max(&repeat.effective_on),
            &hi,
            366,
        );
        days.retain(|day| {
            cutoff.as_ref().is_none_or(|stop| day < stop) && !handled.contains(day.as_str())
        });
        let linked_bill_days = bill_days(bills.as_deref());
        Ok(Self {
            repeat,
            days,
            linked_bill_days,
            snoozed: None,
        })
    }
}

pub(super) fn bill_days(text: Option<&str>) -> BTreeSet<String> {
    text.into_iter()
        .flat_map(|days| days.split(','))
        .map(str::to_owned)
        .collect()
}

macro_rules! repeat_columns {
    () => {
        "t.repeat_id, t.revision, t.effective_on, t.starts_on, t.rrule, t.mode, t.title, t.memo,
         t.amount_minor, t.to_amount_minor, t.category_id, r.revision AS head, r.account_id,
         r.to_account_id, r.source_id, a.currency, b.currency AS to_currency"
    };
}

macro_rules! repeat_joins {
    () => {
        repeat_joins!("")
    };
    ($source:literal) => {
        concat!(
            " FROM money_repeat_term t
          CROSS JOIN money_repeat r ON r.id=t.repeat_id
          CROSS JOIN account a ON a.id=r.account_id
          CROSS JOIN entity e ON e.id=a.id
          LEFT JOIN account b ON b.id=r.to_account_id
          LEFT JOIN entity dest ON dest.id=b.id ",
            $source,
            "
          WHERE e.deleted_at IS NULL AND dest.deleted_at IS NULL "
        )
    };
}

macro_rules! linked_bills {
    ($source:literal,$lo:literal,$hi:literal) => {
       concat!("(SELECT group_concat(substr(task.due,1,10)) FROM edge x
            JOIN task ON task.id=x.to_id JOIN entity te ON te.id=task.id
            WHERE x.rel='linked' AND x.from_id=",$source,"
              AND task.status='open' AND te.deleted_at IS NULL
              AND substr(task.due,1,10) BETWEEN ",$lo," AND ",$hi,"
              AND EXISTS (SELECT 1 FROM reminder rem WHERE rem.entity_id=task.id)
              AND EXISTS (SELECT 1 FROM edge tag JOIN grouping g ON g.id=tag.to_id JOIN entity label ON label.id=g.id
                           WHERE tag.from_id=task.id AND tag.rel='tagged' AND g.kind='tag' AND g.key='bill' AND label.deleted_at IS NULL)
          )")
    };
}
pub(super) use linked_bills;

macro_rules! repeat_window {
    ($lo:literal,$hi:literal) => {
        concat!(
            ",
          ",
            $lo,
            " AS lo, ",
            $hi,
            " AS hi,
          nullif(min(coalesce(r.stopped_on,'~'),coalesce(
            (SELECT n.effective_on FROM money_repeat_term n
               WHERE n.repeat_id=t.repeat_id
                 AND (n.effective_on,n.revision)>(t.effective_on,t.revision)
               ORDER BY n.effective_on,n.revision LIMIT 1),'~')),'~') AS cutoff,
          (SELECT group_concat(d.day) FROM money_repeat_day d
           WHERE d.repeat_id=t.repeat_id AND d.day BETWEEN ",
            $lo,
            " AND ",
            $hi,
            ") AS handled,
          ",
            linked_bills!("r.source_id", $lo, $hi),
            " AS linked_bills "
        )
    };
}

pub(super) use {repeat_columns, repeat_joins, repeat_window};

pub const REPEATS: Read<Repeat> = read(
    ReadDecl {
        name: "money.repeats",
        shape: Shape::PagedList,
        sql: concat!(
            "SELECT ",
            repeat_columns!(),
            repeat_joins!(),
            "AND r.stopped_on IS NULL AND t.repeat_id>:after_id
             AND (t.effective_on,t.revision)=(SELECT v.effective_on,v.revision
                 FROM money_repeat_term v WHERE v.repeat_id=t.repeat_id
                 ORDER BY v.effective_on DESC,v.revision DESC LIMIT 1)
             ORDER BY t.repeat_id LIMIT :n"
        ),
        params: &[],
        reads: &["money_repeat", "money_repeat_term", "account"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc_id("repeat_id", "after_id")],
    },
    Repeat::of,
);

pub const REPEAT_DUE: Read<RepeatWindow> = read(
    ReadDecl {
        name: "money.repeat_due",
        shape: Shape::PagedList,
        sql: concat!(
            "SELECT ",
            repeat_columns!(),
            repeat_window!(
                ":from_day",
                "min(:to_day, coalesce(date(:from_day,'+365 days'),:to_day))"
            ),
            ", r.snoozed_day, r.snoozed_until ",
            repeat_joins!(),
            "AND t.mode='ask' AND t.mode_domain='repeat_mode' AND t.starts_on<=:to_day AND t.effective_on<=:to_day
             AND (r.stopped_on IS NULL OR r.stopped_on>:from_day)
             AND (t.repeat_id,t.effective_on,t.revision)>(:after_id,:after_day,:after_rev)
             ORDER BY t.repeat_id,t.effective_on,t.revision LIMIT :n"
        ),
        params: &[
            param("from_day", ParamTy::Day),
            param("to_day", ParamTy::Day),
        ],
        reads: &[
            "money_repeat",
            "money_repeat_term",
            "money_repeat_day",
            "account",
        ],
        across: &["entity", "edge", "task", "grouping", "reminder"],
        bound: DEFAULT_PAGE,
        cursor: &[
            asc_id("repeat_id", "after_id"),
            asc("effective_on", "after_day"),
            asc_int("revision", "after_rev"),
        ],
    },
    RepeatWindow::due,
);

macro_rules! repeat_now {
    ($which:literal) => {
        concat!(
            "SELECT ",
            repeat_columns!(),
            repeat_joins!(),
            "AND r.stopped_on IS NULL AND ",
            $which,
            " AND (t.effective_on,t.revision)=(SELECT v.effective_on,v.revision
                 FROM money_repeat_term v WHERE v.repeat_id=t.repeat_id
                 ORDER BY v.effective_on DESC,v.revision DESC LIMIT 1)
             LIMIT 2"
        )
    };
}

pub const REPEAT_BY_ID: Read<Repeat> = read(
    ReadDecl {
        name: "money.repeat_by_id",
        shape: Shape::BoundedChild,
        sql: repeat_now!("t.repeat_id=:id"),
        params: &[param("id", ParamTy::Id)],
        reads: &["money_repeat", "money_repeat_term", "account"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    Repeat::of,
);

/// The repeat that added this line, or that starts from it.
pub const REPEAT_OF_TXN: Read<Repeat> = read(
    ReadDecl {
        name: "money.repeat_of_txn",
        shape: Shape::BoundedChild,
        sql: repeat_now!(
            "t.repeat_id IN (SELECT repeat_id FROM money_repeat_day WHERE txn_id=:txn
                 UNION ALL SELECT repeat_id FROM money_repeat_day WHERE other_id=:txn
                 UNION ALL SELECT id FROM money_repeat WHERE source_id=:txn)"
        ),
        params: &[param("txn", ParamTy::Id)],
        reads: &[
            "money_repeat",
            "money_repeat_term",
            "money_repeat_day",
            "account",
        ],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    Repeat::of,
);

/// Every unanswered day of the payments that ask, for the alert schedule.
pub fn asked(
    connection: &centraid_vault::rusqlite::Connection,
    from: &str,
    through: &str,
) -> crate::read::error::Result<Vec<RepeatWindow>> {
    let mut windows = Vec::new();
    let mut args = Args::new().day("from_day", from).day("to_day", through);
    loop {
        let page = crate::read::door::run_on(connection, &REPEAT_DUE, &args)?;
        windows.extend(page.rows.into_iter().filter(|plan| !plan.days.is_empty()));
        let Some(cursor) = page.next else {
            return Ok(windows);
        };
        args = args.after(cursor);
    }
}

pub fn repeat_due(
    reader: &Reader,
    from: &str,
    through: &str,
    after: Option<&str>,
) -> crate::read::error::Result<Answer<RepeatWindow>> {
    if super::day_distance(from, through).is_none_or(|span| span >= 366) {
        return Err(crate::read::ReadError::Param {
            read: REPEAT_DUE.decl.name,
            name: "to_day".to_owned(),
            why: "must be within 366 days of the start",
        });
    }
    let mut args = Args::new().day("from_day", from).day("to_day", through);
    if let Some(cursor) = after {
        args = args.after(cursor);
    }
    let mut page = reader.run(&REPEAT_DUE, &args)?;
    page.rows.retain(|plan| !plan.days.is_empty());
    Ok(page)
}
