use std::collections::BTreeMap;

use centraid_vault::commands::food::Entry;
use centraid_vault::model::fold_label;

use crate::civil::shift_day;
use crate::read::{
    Args, DEFAULT_PAGE, MAX_PAGE, ParamTy, Read, ReadDecl, ReadError, Reader, Shape, asc_id,
    asc_int, desc, desc_id, param, read,
};

#[derive(Debug, Clone, PartialEq)]
pub struct Food {
    pub rev: i64,
    pub entry: Entry,
}

impl Food {
    fn of(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            rev: row.get("edit_version")?,
            entry: Entry::of(row)?,
        })
    }
}

pub const DAY: Read<Food> = read(
    ReadDecl {
        name: "health.food_day",
        shape: Shape::PagedList,
        sql: "SELECT f.id, e.title, e.edit_version, f.day, f.meal, f.meal_order,
                     f.amount, f.kcal, f.protein_g, f.carbs_g, f.fat_g
              FROM food_entry f INDEXED BY food_by_meal CROSS JOIN entity e ON e.id = f.id
              WHERE f.day = :day AND (f.meal_order, f.id) > (:a, :b) AND e.deleted_at IS NULL
              ORDER BY f.meal_order, f.id LIMIT :n",
        params: &[param("day", ParamTy::Day)],
        reads: &["food_entry"],
        across: &["entity"],
        bound: DEFAULT_PAGE,
        cursor: &[asc_int("meal_order", "a"), asc_id("id", "b")],
    },
    Food::of,
);

pub const ENTRY: Read<Food> = read(
    ReadDecl {
        name: "health.food_entry",
        shape: Shape::ByKey,
        sql: "SELECT food_entry.id, entity.title, entity.edit_version, day, meal,
                     amount, kcal, protein_g, carbs_g, fat_g
              FROM food_entry JOIN entity ON entity.id = food_entry.id
              WHERE food_entry.id = :id AND entity.deleted_at IS NULL",
        params: &[param("id", ParamTy::Id)],
        reads: &["food_entry"],
        across: &["entity"],
        bound: 1,
        cursor: &[],
    },
    Food::of,
);

pub fn yesterday(today: &str) -> Option<Args> {
    Some(Args::new().day("day", shift_day(today, -1)?))
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Figure {
    pub amount: Option<f64>,
    pub missing: i64,
}

impl Figure {
    fn add(&mut self, next: &Self) {
        if let Some(value) = next.amount {
            *self.amount.get_or_insert(0.) += value;
        }
        self.missing += next.missing;
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Totals {
    pub items: i64,
    pub no_figures: i64,
    pub kcal: Figure,
    pub protein_g: Figure,
    pub carbs_g: Figure,
    pub fat_g: Figure,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Meal {
    pub meal: String,
    pub totals: Totals,
}

pub fn total(meals: &[Meal]) -> Option<Totals> {
    if meals.is_empty() {
        return None;
    }
    let mut total = Totals::default();
    for meal in meals {
        let next = &meal.totals;
        total.items += next.items;
        total.no_figures += next.no_figures;
        total.kcal.add(&next.kcal);
        total.protein_g.add(&next.protein_g);
        total.carbs_g.add(&next.carbs_g);
        total.fat_g.add(&next.fat_g);
    }
    Some(total)
}

pub const MEALS: Read<Meal> = read(
    ReadDecl {
        name: "health.food_meals",
        shape: Shape::Aggregate,
        sql: "SELECT f.meal, count(*) AS items,
                     count(*) - count(coalesce(f.kcal,f.protein_g,f.carbs_g,f.fat_g)) AS no_figures,
                     sum(f.kcal) AS kcal, count(*) - count(f.kcal) AS no_kcal,
                     sum(f.protein_g) AS protein_g, count(*) - count(f.protein_g) AS no_protein,
                     sum(f.carbs_g) AS carbs_g, count(*) - count(f.carbs_g) AS no_carbs,
                     sum(f.fat_g) AS fat_g, count(*) - count(f.fat_g) AS no_fat
              FROM food_entry f INDEXED BY food_by_meal CROSS JOIN entity e ON e.id = f.id
              WHERE f.day = :day AND e.deleted_at IS NULL
              GROUP BY f.meal_order ORDER BY f.meal_order",
        params: &[param("day", ParamTy::Day)],
        reads: &["food_entry"],
        across: &["entity"],
        bound: 4,
        cursor: &[],
    },
    |row| {
        let figure = |value: &str, missing: &str| -> rusqlite::Result<Figure> {
            Ok(Figure {
                amount: row.get(value)?,
                missing: row.get(missing)?,
            })
        };
        Ok(Meal {
            meal: row.get("meal")?,
            totals: Totals {
                items: row.get("items")?,
                no_figures: row.get("no_figures")?,
                kcal: figure("kcal", "no_kcal")?,
                protein_g: figure("protein_g", "no_protein")?,
                carbs_g: figure("carbs_g", "no_carbs")?,
                fat_g: figure("fat_g", "no_fat")?,
            },
        })
    },
);

pub const HISTORY: Read<Food> = read(
    ReadDecl {
        name: "health.food_history",
        shape: Shape::PagedList,
        sql: "SELECT f.id, e.title, e.edit_version, f.day, f.meal,
                     f.amount, f.kcal, f.protein_g, f.carbs_g, f.fat_g
              FROM food_entry f INDEXED BY food_by_day CROSS JOIN entity e ON e.id = f.id
              WHERE f.day <= :day AND (f.day, f.id) < (:a, :b) AND e.deleted_at IS NULL
                AND instr(lower(e.title), lower(:query)) > 0
              ORDER BY f.day DESC, f.id DESC LIMIT :n",
        params: &[param("day", ParamTy::Day), param("query", ParamTy::Text)],
        reads: &["food_entry"],
        across: &["entity"],
        bound: MAX_PAGE,
        cursor: &[desc("day", "a"), desc_id("id", "b")],
    },
    Food::of,
);

#[derive(Debug, Clone, PartialEq)]
pub struct Frequent {
    pub times: usize,
    pub last: Entry,
}

pub fn often(reader: &Reader, day: &str) -> Result<Vec<Frequent>, ReadError> {
    let recent = reader.run(&HISTORY, &Args::new().day("day", day).text("query", ""))?;
    let mut foods = BTreeMap::new();
    for food in recent.rows {
        let name = fold_label(&food.entry.title);
        foods
            .entry(name)
            .or_insert(Frequent {
                times: 0,
                last: food.entry,
            })
            .times += 1;
    }
    let mut foods: Vec<_> = foods.into_values().filter(|food| food.times > 1).collect();
    foods.sort_by(|a, b| {
        b.times
            .cmp(&a.times)
            .then_with(|| b.last.day.cmp(&a.last.day))
    });
    Ok(foods)
}
