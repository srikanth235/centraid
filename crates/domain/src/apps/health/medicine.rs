use crate::apps::id;
use crate::read::{DEFAULT_PAGE, ParamTy, Read, ReadDecl, Shape, asc, asc_id, param, read};
use centraid_vault::commands::{
    health_log::column,
    medicine::{Plan, plan_of},
};
use centraid_vault::time::zone::{FireZone, parse_wall_iso};
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Taken,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Decision {
    pub slot: String,
    pub status: Status,
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dose {
    pub slot: String,
    pub due: String,
    pub recorded: Option<Decision>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Medicine {
    pub id: String,
    pub rev: i64,
    pub name: String,
    pub plan: Plan,
    pub day: String,
    pub supply: Option<i64>,
    pub low_at: Option<i64>,
    pub recorded: Vec<Decision>,
}

impl Medicine {
    pub fn low(&self) -> Option<bool> {
        Some(self.supply? <= self.low_at?)
    }

    pub fn doses(&self, zone: &FireZone) -> Vec<Dose> {
        if !self.plan.on(&self.day) {
            return Vec::new();
        }
        self.plan
            .times
            .iter()
            .map(|slot| {
                let wall = parse_wall_iso(&format!("{}T{slot}", self.day))
                    .expect("stored medicine times are valid civil minutes");
                Dose {
                    slot: slot.clone(),
                    due: zone.resolve_wall_time_forward(wall).instant,
                    recorded: self
                        .recorded
                        .iter()
                        .find(|record| record.slot == *slot)
                        .cloned(),
                }
            })
            .collect()
    }
}

pub const DAY: Read<Medicine> = read(
    ReadDecl {
        name: "health.medicines",
        shape: Shape::PagedList,
        sql: "SELECT e.id,e.title,e.edit_version,m.low_at,:day AS day,p.starts_on,p.dose,p.note,p.rule,p.times,p.supply,
              s.supply-(SELECT count(*) FROM medicine_dose d INDEXED BY doses_taken
               WHERE d.medicine_id=m.id AND d.day BETWEEN s.starts_on AND :day AND d.status='taken') AS remaining,
              (SELECT '[' || coalesce(group_concat(printf('{\"slot\":\"%s\",\"status\":\"%s\",\"at\":%lld}',
                t.slot,t.status,t.at)),'') || ']' FROM medicine_dose t
               WHERE t.medicine_id=m.id AND t.day=:day) AS recorded
             FROM entity e INDEXED BY entity_by_title
             CROSS JOIN medicine m INDEXED BY sqlite_autoindex_medicine_1 ON m.id=e.id
             CROSS JOIN medicine_plan p INDEXED BY sqlite_autoindex_medicine_plan_1 ON p.medicine_id=m.id AND p.starts_on=(
                 SELECT max(starts_on) FROM medicine_plan WHERE medicine_id=m.id AND starts_on<=:day)
             LEFT JOIN medicine_plan s INDEXED BY sqlite_autoindex_medicine_plan_1 ON s.medicine_id=m.id AND s.starts_on=(
                 SELECT max(starts_on) FROM medicine_plan INDEXED BY medicine_stock
                 WHERE medicine_id=m.id AND starts_on<=:day AND supply IS NOT NULL)
             WHERE e.kind='medicine' AND e.deleted_at IS NULL AND (e.title,e.id)>(:a,:b)
             AND instr(lower(e.title),lower(:query))>0 ORDER BY e.title,e.id LIMIT :n",
        params: &[param("day",ParamTy::Day),param("query",ParamTy::Text)],
        reads: &["medicine","medicine_plan","medicine_dose"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("title","a"),asc_id("id","b")],
    },
    |row| {
        Ok(Medicine {
            id: id(row, "id")?,
            rev: row.get("edit_version")?,
            name: row.get("title")?,
            plan: plan_of(row)?,
            day: row.get("day")?,
            supply: row.get("remaining")?,
            low_at: row.get("low_at")?,
            recorded: column(row, "recorded")?,
        })
    },
);
