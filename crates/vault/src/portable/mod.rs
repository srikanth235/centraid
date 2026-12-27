//! File names and the streaming archive writer shared by the export commands.

use std::collections::{BTreeMap, BTreeSet};

use unicode_normalization::UnicodeNormalization as _;

pub mod zip;

#[derive(Default)]
pub(crate) struct ArchivePaths {
    taken: BTreeSet<String>,
    next: BTreeMap<String, usize>,
    folders: BTreeMap<Vec<u8>, String>,
}

fn key(path: &str) -> String {
    if path.is_ascii() {
        return path.to_ascii_uppercase();
    }
    path.nfd()
        .flat_map(char::to_lowercase)
        .flat_map(char::to_uppercase)
        .nfc()
        .collect()
}

impl ArchivePaths {
    pub(crate) fn reserve(&mut self, path: &str) -> bool {
        self.taken.insert(key(path))
    }

    fn allocate(&mut self, path: &str, numbered: impl Fn(usize) -> String) -> String {
        if self.reserve(path) {
            return path.to_owned();
        }
        let next = self.next.entry(key(&numbered(2))).or_insert(2);
        loop {
            let candidate = numbered(*next);
            *next += 1;
            if self.taken.insert(key(&candidate)) {
                return candidate;
            }
        }
    }

    pub(crate) fn file(&mut self, path: &str) -> String {
        let leaf = path.rsplit('/').next().unwrap_or(path);
        let suffix = leaf
            .rfind('.')
            .filter(|&index| index > 0)
            .map_or("", |index| &leaf[index..]);
        let stem = &path[..path.len() - suffix.len()];
        self.allocate(path, |n| format!("{stem} {n}{suffix}"))
    }

    pub(crate) fn attachment(&mut self, name: &str) -> String {
        self.allocate(name, |n| format!("{n} {name}"))
    }

    pub(crate) fn folder(&mut self, id: &[u8], parent: &str, name: &str) -> String {
        if let Some(path) = self.folders.get(id) {
            return path.clone();
        }
        let base = format!("{parent}{name}");
        let mut path = self.allocate(&base, |n| {
            if n == 2 {
                format!("{base} folder")
            } else {
                format!("{base} folder {}", n - 1)
            }
        });
        path.push('/');
        self.folders.insert(id.to_vec(), path.clone());
        path
    }
}
