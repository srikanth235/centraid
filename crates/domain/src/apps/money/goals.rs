use super::*;
use centraid_vault::time::zone::parse_wall_iso;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Goal {
    pub id: String,
    pub title: String,
    pub account_id: String,
    pub currency: String,
    pub rev: i64,
    pub target_minor: i64,
    pub by_day: Option<String>,
    pub starting_minor: i64,
    pub monthly_minor: Option<i64>,
    pub saved_minor: i64,
    /// The day of the first entry, if there is one.
    pub first_day: Option<String>,
}

fn months_between(from: &str, to: &str) -> Option<i64> {
    let whole = |day: &str| parse_wall_iso(day).filter(|_| day.len() == 10);
    let (from, to) = (whole(from)?, whole(to)?);
    Some((to.year - from.year) * 12 + to.month - from.month)
}

impl Goal {
    #[must_use]
    pub fn still_to_go_minor(&self) -> i64 {
        (self.target_minor - self.saved_minor).max(0)
    }

    /// Calendar months to the goal's date, at least one.
    #[must_use]
    pub fn months_left(&self, today: &str) -> Option<i64> {
        months_between(today, self.by_day.as_deref()?).map(|months| months.max(1))
    }

    /// What the entries come to for each month since the first one.
    #[must_use]
    pub fn adding_minor(&self, today: &str) -> Option<i64> {
        let months = months_between(self.first_day.as_deref()?, today)?.max(0) + 1;
        Some((self.saved_minor - self.starting_minor) / months).filter(|minor| *minor > 0)
    }

    #[must_use]
    pub fn monthly_needed_minor(&self, today: &str) -> Option<i64> {
        let months = self.months_left(today)?;
        let remaining = self.still_to_go_minor();
        Some(remaining / months + i64::from(remaining % months != 0))
    }

    fn of(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: id(row, "id")?,
            title: row.get("title")?,
            account_id: id(row, "account_id")?,
            currency: row.get("currency")?,
            rev: row.get("rev")?,
            target_minor: row.get("target_minor")?,
            by_day: row.get("by_day")?,
            starting_minor: row.get("starting_minor")?,
            monthly_minor: row.get("monthly_minor")?,
            saved_minor: row.get("saved_minor")?,
            first_day: row.get("first_day")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub entry_id: String,
    pub day: String,
    pub amount_minor: i64,
}

macro_rules! goal_columns {
    () => {
        "SELECT e.id AS id,e.title AS title,e.parent_id AS account_id,a.currency AS currency,e.edit_version AS rev,
             g.target_minor AS target_minor,g.by_day AS by_day,g.starting_minor AS starting_minor,g.monthly_minor AS monthly_minor,"
    };
}

pub const GOALS: Read<Goal> = read(
    ReadDecl {
        name: "money.goals",
        shape: Shape::PagedList,
        sql: concat!(
            goal_columns!(),
            "g.starting_minor+COALESCE(SUM(x.amount_minor),0) AS saved_minor,MIN(x.day) AS first_day
             FROM entity e INDEXED BY entity_by_title
             CROSS JOIN goal g ON g.id=e.id CROSS JOIN account a ON a.id=e.parent_id
             LEFT JOIN goal_entry x ON x.goal_id=g.id
             WHERE e.kind='goal' AND e.deleted_at IS NULL AND (e.title,e.id)>(:after_title,:after_id)
             GROUP BY e.title,e.id ORDER BY e.title,e.id LIMIT :n"
        ),
        params: &[],
        reads: &["goal", "account", "goal_entry"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("title", "after_title"), asc_id("id", "after_id")],
    },
    Goal::of,
);

pub const GOAL_BY_ID: Read<Goal> = read(
    ReadDecl {
        name: "money.goal_by_id",
        shape: Shape::Aggregate,
        sql: concat!(
            goal_columns!(),
            "g.starting_minor+COALESCE((SELECT SUM(x.amount_minor) FROM goal_entry x WHERE x.goal_id=g.id),0) AS saved_minor,
             (SELECT MIN(x.day) FROM goal_entry x WHERE x.goal_id=g.id) AS first_day
             FROM entity e CROSS JOIN goal g ON g.id=e.id CROSS JOIN account a ON a.id=e.parent_id
             WHERE e.id=:id AND e.deleted_at IS NULL"
        ),
        params: &[param("id", ParamTy::Id)],
        reads: &["goal", "account", "goal_entry"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    Goal::of,
);

/// An account and what its goals hold of its balance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetAside {
    pub account_id: String,
    pub title: String,
    pub currency: String,
    pub held_minor: i64,
    pub balance_minor: i64,
}

pub const SET_ASIDE: Read<SetAside> = read(
    ReadDecl {
        name: "money.set_aside",
        shape: Shape::PagedList,
        sql: "SELECT e.id AS id,e.title AS title,a.currency AS currency,
             (SELECT SUM(g.starting_minor+COALESCE((SELECT SUM(x.amount_minor) FROM goal_entry x WHERE x.goal_id=g.id),0))
              FROM entity held INDEXED BY entity_by_home CROSS JOIN goal g ON g.id=held.id
              WHERE held.parent_id=e.id AND held.kind='goal' AND held.deleted_at IS NULL) AS held_minor,
             a.opening_minor+COALESCE((SELECT SUM(t.amount_minor) FROM txn t INDEXED BY txn_by_account_day
              CROSS JOIN entity line ON line.id=t.id
              WHERE t.account_id=e.id AND t.posted_on>COALESCE(a.opening_on,'') AND t.status='posted'
              AND line.deleted_at IS NULL),0) AS balance_minor
             FROM entity e INDEXED BY entity_by_title CROSS JOIN account a ON a.id=e.id
             WHERE e.kind='account' AND e.deleted_at IS NULL AND EXISTS(SELECT 1 FROM entity held INDEXED BY entity_by_home
              WHERE held.parent_id=e.id AND held.kind='goal' AND held.deleted_at IS NULL)
             AND (e.title,e.id)>(:after_title,:after_id) ORDER BY e.title,e.id LIMIT :n",
        params: &[],
        reads: &["goal", "account", "goal_entry", "txn"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("title", "after_title"), asc_id("id", "after_id")],
    },
    |row| {
        Ok(SetAside {
            account_id: id(row, "id")?,
            title: row.get("title")?,
            currency: row.get("currency")?,
            held_minor: row.get("held_minor")?,
            balance_minor: row.get("balance_minor")?,
        })
    },
);

pub const ENTRIES: Read<Entry> = read(
    ReadDecl {
        name: "money.goal_entries",
        shape: Shape::PagedList,
        sql: "SELECT x.entry_id AS entry_id,x.day AS day,x.amount_minor AS amount_minor \
             FROM goal_entry x INDEXED BY goal_entry_by_day CROSS JOIN entity e ON e.id=x.goal_id \
             WHERE x.goal_id=:id AND e.deleted_at IS NULL AND (x.day,x.entry_id)<(:after_day,:after_id) \
             ORDER BY x.day DESC,x.entry_id DESC LIMIT :n",
        params: &[param("id", ParamTy::Id)],
        reads: &["goal_entry"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc("day", "after_day"), desc_id("entry_id", "after_id")],
    },
    |row| {
        Ok(Entry {
            entry_id: id(row, "entry_id")?,
            day: row.get("day")?,
            amount_minor: row.get("amount_minor")?,
        })
    },
);

pub const HELD: Read<Option<i64>> = read(
    ReadDecl {
        name: "money.goals_held",
        shape: Shape::Aggregate,
        sql: "SELECT SUM(g.starting_minor)+COALESCE((SELECT SUM(x.amount_minor) FROM entity entry_home INDEXED BY entity_by_home \
             CROSS JOIN goal_entry x ON x.goal_id=entry_home.id WHERE entry_home.parent_id=:account \
             AND entry_home.kind='goal' AND entry_home.deleted_at IS NULL),0) AS amount \
             FROM entity e INDEXED BY entity_by_home CROSS JOIN goal g ON g.id=e.id \
             WHERE e.parent_id=:account AND e.kind='goal' AND e.deleted_at IS NULL",
        params: ACCOUNT_PARAM,
        reads: &["goal", "goal_entry"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    |row| row.get("amount"),
);
