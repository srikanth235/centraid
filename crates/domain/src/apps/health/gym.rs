use crate::apps::{id, instant, opt_instant};
use crate::read::{
    DEFAULT_PAGE, ParamTy, Read, ReadDecl, Shape, asc, desc_id, desc_int, param, read,
};
use centraid_vault::commands::gym::Set;
use rusqlite::Row;

pub const EXERCISES: &[(&str, &str)] = &[
    ("Ab rollout", "Core"),
    ("Arnold press", "Shoulders"),
    ("Assisted pull-up", "Back"),
    ("Back extension", "Back"),
    ("Back squat", "Legs"),
    ("Barbell row", "Back"),
    ("Bench press", "Chest"),
    ("Bent-over dumbbell row", "Back"),
    ("Biceps curl", "Arms"),
    ("Bicycle crunch", "Core"),
    ("Bird dog", "Core"),
    ("Box jump", "Full body"),
    ("Bulgarian split squat", "Legs"),
    ("Burpee", "Full body"),
    ("Cable crossover", "Chest"),
    ("Cable crunch", "Core"),
    ("Cable curl", "Arms"),
    ("Cable row", "Back"),
    ("Calf raise", "Legs"),
    ("Chest dip", "Chest"),
    ("Chest fly", "Chest"),
    ("Chest press", "Chest"),
    ("Chin-up", "Back"),
    ("Clean and jerk", "Full body"),
    ("Close-grip bench press", "Arms"),
    ("Concentration curl", "Arms"),
    ("Crunch", "Core"),
    ("Dead bug", "Core"),
    ("Deadlift", "Back"),
    ("Decline bench press", "Chest"),
    ("Donkey kick", "Legs"),
    ("Dumbbell bench press", "Chest"),
    ("Dumbbell fly", "Chest"),
    ("Dumbbell kickback", "Arms"),
    ("Dumbbell shoulder press", "Shoulders"),
    ("Face pull", "Back"),
    ("Farmer’s carry", "Full body"),
    ("Flutter kick", "Core"),
    ("Front raise", "Shoulders"),
    ("Front squat", "Legs"),
    ("Glute bridge", "Legs"),
    ("Goblet squat", "Legs"),
    ("Good morning", "Legs"),
    ("Hack squat", "Legs"),
    ("Hammer curl", "Arms"),
    ("Hanging knee raise", "Core"),
    ("Hip abduction", "Legs"),
    ("Hip adduction", "Legs"),
    ("Hip thrust", "Legs"),
    ("Incline curl", "Arms"),
    ("Incline dumbbell press", "Chest"),
    ("Incline press", "Chest"),
    ("Incline push-up", "Chest"),
    ("Inverted row", "Back"),
    ("Kettlebell swing", "Full body"),
    ("Knee push-up", "Chest"),
    ("Lat pulldown", "Back"),
    ("Lateral raise", "Shoulders"),
    ("Leg curl", "Legs"),
    ("Leg extension", "Legs"),
    ("Leg press", "Legs"),
    ("Leg raise", "Core"),
    ("Lunge", "Legs"),
    ("Lying triceps extension", "Arms"),
    ("Medicine ball slam", "Full body"),
    ("Military press", "Shoulders"),
    ("Mountain climber", "Core"),
    ("Overhead press", "Shoulders"),
    ("Overhead triceps extension", "Arms"),
    ("Pec deck", "Chest"),
    ("Plank", "Core"),
    ("Power clean", "Full body"),
    ("Preacher curl", "Arms"),
    ("Pull-up", "Back"),
    ("Push press", "Full body"),
    ("Push-up", "Chest"),
    ("Rack pull", "Back"),
    ("Rear delt fly", "Shoulders"),
    ("Reverse crunch", "Core"),
    ("Reverse curl", "Arms"),
    ("Reverse lunge", "Legs"),
    ("Reverse pec deck", "Shoulders"),
    ("Romanian deadlift", "Legs"),
    ("Russian twist", "Core"),
    ("Seated calf raise", "Legs"),
    ("Seated row", "Back"),
    ("Shoulder press", "Shoulders"),
    ("Shrug", "Shoulders"),
    ("Side plank", "Core"),
    ("Single-arm row", "Back"),
    ("Single-leg deadlift", "Legs"),
    ("Sit-up", "Core"),
    ("Snatch", "Full body"),
    ("Step-up", "Legs"),
    ("Straight-arm pulldown", "Back"),
    ("Sumo squat", "Legs"),
    ("T-bar row", "Back"),
    ("Thruster", "Full body"),
    ("Triceps dip", "Arms"),
    ("Triceps pushdown", "Arms"),
    ("Upright row", "Shoulders"),
    ("Walking lunge", "Legs"),
    ("Wall sit", "Legs"),
    ("Wrist curl", "Arms"),
];

#[derive(Debug, Clone, PartialEq)]
pub struct Exercise {
    pub name: String,
    pub muscle: String,
    pub rest_s: i64,
    pub sets: Vec<Set>,
    pub last_time: Option<String>,
    pub previous: Vec<Set>,
    pub rev: i64,
}

fn sets(row: &Row<'_>, column: &str) -> rusqlite::Result<Vec<Set>> {
    let Some(raw) = row.get::<_, Option<String>>(column)? else {
        return Ok(Vec::new());
    };
    serde_json::from_str(&raw).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            row.as_ref().column_index(column).unwrap_or(0),
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

pub const SESSION: Read<Exercise> = read(
    ReadDecl {
        name: "health.gym",
        shape: Shape::BoundedChild,
        sql: "SELECT x.name,x.muscle,x.rest_s,x.sets,e.edit_version,p.sets AS previous,h.starts AS last_time
             FROM workout_exercise x CROSS JOIN activity w ON w.id=x.workout_id
             CROSS JOIN entity e ON e.id=w.id
             LEFT JOIN workout_exercise p ON p.rowid=(
               SELECT y.rowid FROM workout_exercise y INDEXED BY exercise_by_name
               CROSS JOIN activity a ON a.id=y.workout_id CROSS JOIN entity v ON v.id=a.id
               WHERE y.name=x.name AND y.muscle=x.muscle AND a.starts<w.starts
                 AND a.ends IS NOT NULL AND v.deleted_at IS NULL
               GROUP BY y.name,y.muscle HAVING max(a.starts) IS NOT NULL
             )
             LEFT JOIN activity h ON h.id=p.workout_id
             WHERE x.workout_id=:id AND e.deleted_at IS NULL ORDER BY x.position LIMIT 33",
        params: &[param("id",ParamTy::Id)],
        reads: &["workout_exercise","activity"],
        across: &["entity"],
        bound: 32,
        cursor: &[],
    },
    |row| {
        Ok(Exercise {
            name: row.get("name")?,
            muscle: row.get("muscle")?,
            rest_s: row.get("rest_s")?,
            sets: sets(row, "sets")?,
            last_time: opt_instant(row, "last_time")?,
            previous: sets(row, "previous")?.into_iter().filter(|set| set.done).collect(),
            rev: row.get("edit_version")?,
        })
    },
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Running {
    pub id: String,
    pub starts: String,
    pub title: String,
    pub rev: i64,
}

pub const RUNNING: Read<Running> = read(
    ReadDecl {
        name: "health.running_gym",
        shape: Shape::PagedList,
        sql: "SELECT a.id,a.starts,e.title,e.edit_version FROM activity a INDEXED BY workout_running
             CROSS JOIN entity e ON e.id=a.id WHERE a.kind='workout' AND a.ends IS NULL
             AND e.deleted_at IS NULL AND EXISTS(SELECT 1 FROM workout_exercise x WHERE x.workout_id=a.id)
             AND (a.starts,a.id)<(:a,:b) ORDER BY a.starts DESC,a.id DESC LIMIT :n",
        params: &[],
        reads: &["activity","workout_exercise"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[desc_int("starts","a"),desc_id("id","b")],
    },
    |row| {
        Ok(Running {
            id: id(row, "id")?,
            starts: instant(row, "starts")?,
            title: row.get("title")?,
            rev: row.get("edit_version")?,
        })
    },
);

#[derive(Debug, Clone, PartialEq)]
pub struct Used {
    pub name: String,
    pub muscle: String,
    pub last_time: String,
    pub sets: Vec<Set>,
    pub rest_s: i64,
}

pub const USED: Read<Used> = read(
    ReadDecl {
        name: "health.used_exercises",
        shape: Shape::PagedList,
        sql: "SELECT x.name,x.muscle,max(a.starts) AS last_time,x.sets,x.rest_s
             FROM workout_exercise x INDEXED BY exercise_by_name
             CROSS JOIN activity a ON a.id=x.workout_id CROSS JOIN entity e ON e.id=a.id
             WHERE (x.name,x.muscle)>(:a,:b) AND e.deleted_at IS NULL AND a.ends IS NOT NULL
             AND instr(lower(x.name),lower(:query))>0 AND (:muscle='' OR x.muscle=:muscle)
             GROUP BY x.name,x.muscle ORDER BY x.name,x.muscle LIMIT :n",
        params: &[
            param("query", ParamTy::Text),
            param("muscle", ParamTy::Text),
        ],
        reads: &["workout_exercise", "activity"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc("name", "a"), asc("muscle", "b")],
    },
    |row| {
        Ok(Used {
            name: row.get("name")?,
            muscle: row.get("muscle")?,
            last_time: instant(row, "last_time")?,
            sets: sets(row, "sets")?
                .into_iter()
                .filter(|set| set.done)
                .collect(),
            rest_s: row.get("rest_s")?,
        })
    },
);
