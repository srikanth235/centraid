//! The cities a time zone is known by. `zones.tsv` holds one row per zone of the public-domain tz
//! database's `zone.tab`, named for that zone, then the big cities that have no zone of their own.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use centraid_vault::model::fold_label;

pub struct Place {
    pub city: String,
    /// Empty for a name that belongs to no country, or is an older name of a zone.
    pub country: &'static str,
    pub zone: String,
    /// The zone is named for this city, or has no nearer one.
    own: bool,
    city_key: String,
    key: String,
}

fn fold(text: &str) -> String {
    fold_label(&text.replace(['’', '\''], "").replace('/', " "))
}

fn last_name(zone: &str) -> String {
    zone.rsplit('/').next().unwrap_or(zone).replace('_', " ")
}

impl Place {
    fn new(city: String, country: &'static str, zone: String, own: bool) -> Self {
        let city_key = fold(&city);
        let key = format!("{} {}", fold(country), fold(&zone));
        Self {
            city,
            country,
            zone,
            own,
            city_key,
            key,
        }
    }

    /// How well a folded term names this place, the best first; `None` when it does not.
    fn rank(&self, term: &str) -> Option<u8> {
        let starts_a_word = |text: &str| text.split(' ').any(|word| word.starts_with(term));
        if self.city_key.starts_with(term) {
            Some(0)
        } else if starts_a_word(&self.city_key) {
            Some(1)
        } else if self.key.starts_with(term) || self.key.contains(&format!(" {term}")) {
            Some(2)
        } else if self.city_key.contains(term) || self.key.contains(term) {
            Some(3)
        } else {
            None
        }
    }
}

/// Every zone the core's own data has, by city, and the older names last.
static PLACES: LazyLock<Vec<Place>> = LazyLock::new(|| {
    let mut known: HashSet<String> = HashSet::new();
    let mut places: Vec<Place> = include_str!("zones.tsv")
        .lines()
        .chain(std::iter::once("UTC\t\tEtc/UTC"))
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let (city, country, zone) = (parts.next()?, parts.next()?, parts.next()?);
            let own = known.insert(zone.to_owned());
            Some(Place::new(city.to_owned(), country, zone.to_owned(), own))
        })
        .collect();
    let mut older: Vec<Place> = centraid_vault::time::zone::names()
        .filter(|name| !known.contains(name))
        .map(|name| Place::new(last_name(&name), "", name, true))
        .collect();
    places.sort_by(|a, b| (&a.city_key, a.country).cmp(&(&b.city_key, b.country)));
    older.sort_by(|a, b| (&a.city_key, &a.zone).cmp(&(&b.city_key, &b.zone)));
    places.extend(older);
    places
});

/// The place each zone is known by: its own city, or its last name for an older one.
static OWN: LazyLock<HashMap<&'static str, usize>> = LazyLock::new(|| {
    let mut own: HashMap<&'static str, usize> = HashMap::new();
    for (at, place) in PLACES.iter().enumerate() {
        let held = own.entry(&place.zone).or_insert(at);
        if place.own {
            *held = at;
        }
    }
    own
});

#[must_use]
pub fn places() -> &'static [Place] {
    &PLACES
}

/// The city a zone is said by, and its country: "Kolkata" and "India" for `Asia/Kolkata`.
#[must_use]
pub fn own(zone: &str) -> (&'static str, &'static str) {
    OWN.get(zone).map_or(("", ""), |at| {
        let place = &PLACES[*at];
        (&place.city, place.country)
    })
}

/// How a zone reads on a page.
#[must_use]
pub fn city(zone: &str) -> String {
    match own(zone).0 {
        "" => last_name(zone),
        city => city.to_owned(),
    }
}

/// The places a search names, the closest first, as positions in [`places`].
#[must_use]
pub fn matching(term: &str) -> Vec<usize> {
    let term = fold(term);
    let mut found: Vec<(u8, usize)> = PLACES
        .iter()
        .enumerate()
        .filter_map(|(at, place)| Some((place.rank(&term)?, at)))
        .collect();
    found.sort_unstable();
    found.into_iter().map(|(_, at)| at).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use centraid_vault::time::FireZone;

    fn cities(term: &str) -> Vec<&'static str> {
        matching(term)
            .into_iter()
            .map(|at| places()[at].city.as_str())
            .collect()
    }

    #[test]
    fn every_zone_of_the_data_is_listed_and_every_listed_zone_is_in_the_data() {
        let listed: HashSet<&str> = places().iter().map(|place| place.zone.as_str()).collect();
        for name in centraid_vault::time::zone::names() {
            assert!(listed.contains(name.as_str()), "{name}");
        }
        for zone in listed {
            assert!(FireZone::named(zone).is_ok(), "{zone}");
        }
    }

    #[test]
    fn a_place_is_found_by_city_country_or_zone_name_with_or_without_accents() {
        assert_eq!(cities("Mumbai"), ["Mumbai"]);
        assert_eq!(cities("sao paulo")[0], "São Paulo");
        assert_eq!(cities("St Johns")[0], "St John’s");
        assert!(cities("man").starts_with(&["Managua", "Manaus", "Manchester", "Manila"]));
        assert!(cities("man").contains(&"Muscat"), "Oman");
        assert!(cities("india").contains(&"Bengaluru"));
        assert!(cities("America/New_York").contains(&"Boston"));
        assert!(cities("calcutta").contains(&"Calcutta"));
        assert!(cities("zzz").is_empty());
        assert_eq!(city("Asia/Kolkata"), "Kolkata");
        assert_eq!(city("America/Los_Angeles"), "Los Angeles");
        assert_eq!(city("Etc/UTC"), "UTC");
    }
}
