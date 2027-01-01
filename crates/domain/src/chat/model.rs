use std::collections::BTreeSet;
use std::sync::OnceLock;

use super::{KINDS, WriteAction, WriteField, writes};
pub use centraid_vault::views::{ColType, ColumnDef, TableDef};
use centraid_vault::views::{table_from_kind, vault_search_table};

#[derive(Debug)]
pub struct KindSchema {
    pub id: &'static str,
    pub table: Option<TableDef>,
    pub add: Option<&'static WriteAction>,
    pub edit: Option<&'static WriteAction>,
}

#[derive(Debug)]
pub struct KindField<'a> {
    pub name: &'a str,
    pub read: Option<&'a ColumnDef>,
    pub add: Option<&'a WriteField>,
    pub edit: Option<&'a WriteField>,
}

impl KindField<'_> {
    #[must_use]
    pub fn required_on_add(&self) -> bool {
        self.add.is_some_and(|f| f.required)
    }
}

impl KindSchema {
    #[must_use]
    pub fn fields(&self) -> Vec<KindField<'_>> {
        let columns = self
            .table
            .as_ref()
            .map_or(&[][..], |t| t.columns.as_slice());
        let add = self.add.map_or(&[][..], |a| a.fields.as_slice());
        let edit = self.edit.map_or(&[][..], |a| a.fields.as_slice());
        let mut seen = BTreeSet::new();
        add.iter()
            .chain(edit)
            .map(|f| f.name)
            .chain(columns.iter().map(|c| c.name.as_str()))
            .filter(|name| seen.insert(*name))
            .map(|name| KindField {
                name,
                read: columns.iter().find(|c| c.name == name),
                add: add.iter().find(|f| f.name == name),
                edit: edit.iter().find(|f| f.name == name),
            })
            .collect()
    }
}

#[must_use]
pub fn kinds() -> &'static [KindSchema] {
    static KINDS_SCHEMA: OnceLock<Vec<KindSchema>> = OnceLock::new();
    KINDS_SCHEMA.get_or_init(|| {
        let mut kinds: Vec<_> = KINDS
            .iter()
            .filter(|kind| kind.id != "locker_item")
            .map(|kind| KindSchema {
                id: kind.id,
                table: Some(table_from_kind(kind)),
                add: None,
                edit: None,
            })
            .collect();
        kinds.push(KindSchema {
            id: "vault",
            table: Some(vault_search_table()),
            add: None,
            edit: None,
        });
        for action in writes() {
            let Some((id, verb)) = action.op.split_once('.') else {
                continue;
            };
            if !matches!(verb, "add" | "edit") || id == "tag" {
                continue;
            }
            let kind = if let Some(kind) = kinds.iter_mut().find(|kind| kind.id == id) {
                kind
            } else {
                kinds.push(KindSchema {
                    id,
                    table: None,
                    add: None,
                    edit: None,
                });
                kinds.last_mut().unwrap()
            };
            if verb == "add" {
                kind.add = Some(action);
            } else {
                kind.edit = Some(action);
            }
        }
        kinds
    })
}
