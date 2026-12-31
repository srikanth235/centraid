use unicode_normalization::UnicodeNormalization;

pub use crate::lookups::{KIND_SPECS, Kind, Rel};

/// Which host table holds a kind's own row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KindGroup {
    /// Its own table, selected by [`KindSpec::host_table`].
    Own,
    /// Labels in `grouping`.
    Concept,
    /// Collections in `grouping`.
    Container,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KindSpec {
    pub kind: Kind,
    pub name: &'static str,
    pub group: KindGroup,
    /// Whether a member can add/import an item of this kind (`first_item`).
    pub member_item: bool,
    /// Whether a general link (`links`) may end at this kind.
    pub link_end: bool,
    pub may_be_top: bool,
    pub may_be_named: bool,
    pub may_be_unnamed: bool,
    /// Whether a member's delete goes through the trash rather than purging outright.
    pub has_trash: bool,
    /// Whether [`crate::index::text::text_of`] indexes this kind as its own row in `search`.
    pub searchable: bool,
}

impl KindSpec {
    pub(crate) const fn new(
        kind: Kind,
        group: KindGroup,
        link_end: bool,
        may_be_top: bool,
        may_be_named: bool,
        may_be_unnamed: bool,
    ) -> Self {
        let kept = !matches!(group, KindGroup::Concept);
        let member_item = kept && !matches!(kind, Kind::TaskFilter | Kind::Widget);
        Self {
            kind,
            name: kind.as_str(),
            group,
            member_item,
            link_end,
            may_be_top,
            may_be_named,
            may_be_unnamed,
            has_trash: kept,
            searchable: kept
                && !matches!(
                    kind,
                    Kind::Reading
                        | Kind::FoodEntry
                        | Kind::CycleDay
                        | Kind::Medicine
                        | Kind::Widget
                ),
        }
    }

    #[must_use]
    pub const fn host_table(&self) -> &'static str {
        match self.group {
            KindGroup::Own if matches!(self.kind, Kind::Workout | Kind::Touch) => "activity",
            KindGroup::Own if matches!(self.kind, Kind::Transaction) => "txn",
            KindGroup::Own => self.name,
            KindGroup::Concept | KindGroup::Container => "grouping",
        }
    }
}

#[derive(Clone, Copy)]
enum KindFilter {
    LinkEnd,
    MemberItem,
    Concept,
    Container,
    Searchable,
}

impl KindFilter {
    const fn count(self) -> usize {
        let mut count = 0;
        let mut i = 0;
        while i < KIND_SPECS.len() {
            if self.matches(&KIND_SPECS[i]) {
                count += 1;
            }
            i += 1;
        }
        count
    }

    const fn matches(self, s: &KindSpec) -> bool {
        match self {
            Self::LinkEnd => s.link_end,
            Self::MemberItem => s.member_item,
            Self::Concept => matches!(s.group, KindGroup::Concept),
            Self::Container => matches!(s.group, KindGroup::Container),
            Self::Searchable => s.searchable,
        }
    }
}

const fn collect_kinds<const N: usize>(filter: KindFilter) -> [Kind; N] {
    let mut out = [Kind::ALL[0]; N];
    let mut write = 0;
    let mut i = 0;
    while i < KIND_SPECS.len() {
        if filter.matches(&KIND_SPECS[i]) {
            out[write] = KIND_SPECS[i].kind;
            write += 1;
        }
        i += 1;
    }
    assert!(write == N, "KIND_SPECS filter count mismatch");
    out
}

const fn const_str_eq(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

const fn collect_host_tables() -> [&'static str; 20] {
    let mut out = [""; 20];
    let mut write = 0;
    let mut i = 0;
    while i < KIND_SPECS.len() {
        let table = KIND_SPECS[i].host_table();
        let mut seen = false;
        let mut j = 0;
        while j < write {
            if const_str_eq(out[j], table) {
                seen = true;
                break;
            }
            j += 1;
        }
        if !seen {
            out[write] = table;
            write += 1;
        }
        i += 1;
    }
    assert!(write == 20, "distinct host table count mismatch");
    out
}

/// The 20 distinct host tables across [`KIND_SPECS`], matching `history::shape::TABLES`'s `Role::Host` entries.
pub const HOST_TABLES: [&str; 20] = collect_host_tables();

impl Kind {
    /// The kinds a general link (`links`) may end at: the linkable items defined by the model,
    /// including Locker items and the things items are about (#1185).
    pub const LINK_ENDS: [Self; KindFilter::LinkEnd.count()] = collect_kinds(KindFilter::LinkEnd);

    /// THE KINDS A MEMBER CAN ADD OR IMPORT, one definition for "the member holds something": every
    /// app's items and the containers they make (a workout, a place, an assistant thread, a notebook,
    /// folder, album, list, task list or calendar included). Not the concepts (a tag, a flag, a
    /// category, a kind of workout or activity, a relation). `person` and `calendar` are here, but the founding person and the default Calendar the
    /// vault is founded with never count (see [`crate::first_item`]).
    pub const MEMBER_ITEMS: [Self; KindFilter::MemberItem.count()] =
        collect_kinds(KindFilter::MemberItem);

    /// Label kinds from `concept_kind`.
    pub const CONCEPTS: [Self; KindFilter::Concept.count()] = collect_kinds(KindFilter::Concept);

    /// Collection kinds from the `container_kind` vocabulary.
    pub const CONTAINERS: [Self; KindFilter::Container.count()] =
        collect_kinds(KindFilter::Container);

    /// The kinds [`crate::index::text::text_of`] indexes directly in `search`.
    pub const SEARCHABLE: [Self; KindFilter::Searchable.count()] =
        collect_kinds(KindFilter::Searchable);

    /// This kind's declarative [`KindSpec`].
    #[must_use]
    pub const fn spec(self) -> &'static KindSpec {
        &KIND_SPECS[self as usize]
    }

    /// Whether a general link (`links`) may END at this kind ([`Self::LINK_ENDS`]).
    #[must_use]
    pub const fn is_link_end(self) -> bool {
        self.spec().link_end
    }

    /// Whether a general link may START at this kind: a link has no direction, so the same ends (K1).
    #[must_use]
    pub const fn is_link_start(self) -> bool {
        self.is_link_end()
    }

    #[must_use]
    pub const fn is_concept(self) -> bool {
        matches!(self.spec().group, KindGroup::Concept)
    }

    #[must_use]
    pub const fn is_container(self) -> bool {
        matches!(self.spec().group, KindGroup::Container)
    }

    #[must_use]
    pub const fn host(self) -> &'static str {
        self.spec().host_table()
    }

    /// Whether a member's delete of this kind goes through the trash. The rest
    /// are deleted outright: a tag or a category is not something
    /// a member wants back after thirty days (a calendar is a holder: it takes its events to the
    /// trash with it and they come back with it), and a chat is deleted when the member says so
    /// (R-CHAT-8).
    #[must_use]
    pub const fn has_trash(self) -> bool {
        self.spec().has_trash
    }

    /// A short noun for a sentence about the kind ("a workout kind").
    #[must_use]
    pub fn noun(self) -> String {
        self.as_str().replace('_', " ")
    }
}

impl Rel {
    /// Whether the note at the edge's start is the one whose text the edge is part of (`about`):
    /// adding or removing one touches the note.
    #[must_use]
    pub const fn belongs_to_note(self) -> bool {
        matches!(self, Self::About)
    }
}

/// The id of a SEEDED concept: `<kind>:<key>`. A concept the member makes has a minted id and is
/// found by `grouping(kind, key)`, never by this.
#[must_use]
pub fn concept_id(kind: Kind, key: &str) -> String {
    format!("{}:{key}", kind.as_str())
}

/// Whether `id` is a canonical lowercase UUIDv7: the id grammar of every row a command makes
/// (`entity.id`'s CHECK, A17). A seeded `kind:key` slug is founding's and is not one.
#[must_use]
pub fn is_minted_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => *byte == b'-',
            14 => *byte == b'7',
            19 => matches!(byte, b'8'..=b'b'),
            _ => matches!(byte, b'0'..=b'9' | b'a'..=b'f'),
        })
}

/// The id of the calendar every vault is founded with.
pub const DEFAULT_CALENDAR_ID: &str = "calendar:default";

/// A member's label as a key: NFKC, accents dropped, lowercased, whitespace collapsed.
///
/// The one function. A tag named "Road  Trip" and one named "road trip", "Café" and "cafe", are
/// the same tag, and `grouping(kind, key)` is unique on this.
#[must_use]
pub fn fold_label(label: &str) -> String {
    let folded: String = label
        .nfkd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .nfkc()
        .collect::<String>()
        .to_lowercase()
        .replace(['-', '_'], " ");
    folded.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_label_folds_to_one_key() {
        assert_eq!(fold_label("  Road \t Trip "), "road trip");
        assert_eq!(fold_label("ROAD TRIP"), fold_label("road   trip"));
        // NFKC: a full-width letter and a ligature fold to their plain forms.
        assert_eq!(fold_label("ＡＢＣ"), "abc");
        assert_eq!(fold_label("ﬁle"), "file");
        assert_eq!(fold_label("Café"), fold_label("cafe"));
        assert_eq!(fold_label("Zoë  RESUMÉ"), "zoe resume");
    }

    #[test]
    fn every_kind_round_trips_and_has_one_host() {
        assert_eq!(Kind::parse("txn"), None);
        assert_eq!(Kind::parse("transaction"), Some(Kind::Transaction));
        for kind in Kind::ALL {
            assert_eq!(Kind::parse(kind.as_str()), Some(kind));
            assert!(!(kind.is_concept() && kind.is_container()));
            let expected = match kind {
                Kind::Transaction => "txn",
                Kind::Workout | Kind::Touch => "activity",
                _ if kind.is_concept() || kind.is_container() => "grouping",
                _ => kind.as_str(),
            };
            assert_eq!(kind.host(), expected);
        }
        for rel in Rel::ALL {
            assert_eq!(Rel::parse(rel.as_str()), Some(rel));
        }
    }

    #[test]
    fn kind_specs_align_with_discriminants_and_history_hosts() {
        for (idx, spec) in KIND_SPECS.iter().enumerate() {
            assert_eq!(spec.kind as usize, idx, "spec order drifted at {idx}");
            assert_eq!(spec.kind.spec(), spec);
        }
        let history_hosts: Vec<&str> = crate::history::TABLES
            .iter()
            .filter_map(|(table, role)| {
                matches!(role, crate::history::Role::Host).then_some(*table)
            })
            .collect();
        assert_eq!(history_hosts, HOST_TABLES);
    }
}
