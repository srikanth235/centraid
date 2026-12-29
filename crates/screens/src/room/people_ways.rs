//! What a tap on a person's number, address or date does, and what holding it offers.

use std::collections::BTreeMap;

use centraid_api_proto::core_v1 as wire;
use centraid_domain::apps::people as reads;
use centraid_domain::read::Args;
use serde_json::json;

use super::blocks;
use super::door::{Door, Refused};
use super::people::{
    UPCOMING_DAYS, capitalised, date_words, days_until_month_day, lowered, read_person_pages,
    when_words,
};
use super::screen::{Build, Input, Outcome};
use super::selector::{Act, Handler, Sel};
use crate::kit::civil;
use crate::strings::{Locale, chat, fill, people as words};

const EN: Locale = Locale::En;
const GIFT_LEAD_DAYS: i64 = 7;
const GIFT_HOUR: &str = "T09:00";
pub(super) const REACHED: &str = "reached";

struct Way {
    id: &'static str,
    label: String,
    spoken: String,
    icon: &'static str,
    url: String,
}

fn place_word(label: &str) -> Option<String> {
    match label {
        "mobile" => Some(words::label_mobile(EN)),
        "work" => Some(words::label_work(EN)),
        "home" => Some(words::label_home(EN)),
        _ => None,
    }
}

pub(super) fn kind_words(kind: &str) -> String {
    match kind {
        "phone" => words::kind_phone(EN),
        "email" => words::kind_email(EN),
        "address" => words::kind_address(EN),
        "url" => words::kind_url(EN),
        "handle" => words::kind_handle(EN),
        other => other.to_owned(),
    }
}

/// "Mobile", "Work", "Work email", "Home" for an address, or the member's own word.
fn contact_words(point: &reads::ContactPoint) -> String {
    let what = kind_words(&point.kind);
    let label = point.label.as_deref().map(str::trim).unwrap_or_default();
    match (label, place_word(label)) {
        ("", _) => what,
        ("mobile", Some(place)) => place,
        (_, Some(place)) if matches!(point.kind.as_str(), "phone" | "address") => place,
        (_, Some(place)) => format!("{place} {}", lowered(&what)),
        ("other", None) => format!("{} {}", words::label_other(EN), lowered(&what)),
        (own, None) => capitalised(own),
    }
}

/// What the phone can do with `point`, in the order drawn. The last one is what a tap on the line does.
fn ways(door: &dyn Door, point: &reads::ContactPoint) -> Vec<Way> {
    let value = point.value.trim();
    let at = match point.label.as_deref().map(str::trim) {
        None | Some("") => value.to_owned(),
        Some(label) => place_word(label).map_or_else(|| label.to_owned(), |place| lowered(&place)),
    };
    let spoken = |template: String| fill(&template, &[("place", &at)]);
    let dialled: String = value
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '+')
        .collect();
    match point.kind.as_str() {
        "phone" if !dialled.is_empty() => [
            Way {
                id: "message",
                label: words::reach_message(EN),
                spoken: spoken(words::reach_message_at(EN)),
                icon: "MessageCircle",
                url: format!("sms:{dialled}"),
            },
            Way {
                id: "call",
                label: words::reach_call(EN),
                spoken: spoken(words::reach_call_at(EN)),
                icon: "Phone",
                url: format!("tel:{dialled}"),
            },
        ]
        .into_iter()
        .filter(|way| {
            way.url
                .split_once(':')
                .is_some_and(|(scheme, _)| door.can_open(scheme))
        })
        .collect(),
        "email" if !value.is_empty() && door.can_open("mailto") => vec![Way {
            id: "mail",
            label: words::reach_mail(EN),
            spoken: spoken(words::reach_email_at(EN)),
            icon: "EnvelopeSimple",
            url: format!("mailto:{value}"),
        }],
        "address" => super::calendar::directions_url(&door.platform(), Some(value), None)
            .map(|url| Way {
                id: "directions",
                label: words::reach_directions(EN),
                spoken: spoken(words::reach_directions_to(EN)),
                icon: "Compass",
                url,
            })
            .into_iter()
            .collect(),
        "url" => super::locker::website(value)
            .map(|url| Way {
                id: "website",
                label: words::reach_website(EN),
                spoken: words::reach_website(EN),
                icon: "Globe",
                url,
            })
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

fn reach(url: &str) -> Handler {
    Handler::Tag(format!("reach:{url}"))
}

/// The large keys under the name: the preferred number and the preferred email address.
pub(super) fn reach_actions(
    door: &dyn Door,
    sel: &mut Sel,
    points: &[&reads::ContactPoint],
) -> Vec<wire::RoomAction> {
    ["phone", "email"]
        .into_iter()
        .filter_map(|kind| points.iter().find(|point| point.kind == kind))
        .flat_map(|point| ways(door, point))
        .map(|way| {
            let id = format!("reach/{}", way.id);
            let mut action = blocks::action(sel, &id, &way.label, way.icon, reach(&way.url));
            action.tonal = true;
            action
        })
        .collect()
}

/// Whether the phone opened what was tapped.
pub(super) fn reached(input: &Input) -> Outcome {
    match input {
        Input::Effect(result)
            if !matches!(
                result.outcome,
                Some(wire::shell_effect_result::Outcome::Done(_))
            ) =>
        {
            Outcome::refuse(&words::reach_failed(EN))
        }
        _ => Outcome::default(),
    }
}

/// A person's numbers and addresses, one line each. Without `reachable` (the member's own card) a
/// tap copies.
pub(super) fn contact_lines(
    door: &dyn Door,
    sel: &mut Sel,
    points: &[&reads::ContactPoint],
    reachable: bool,
) -> Vec<wire::RoomFact> {
    points
        .iter()
        .map(|point| {
            let at = format!("cp/{}", point.id);
            let label = contact_words(point);
            let shown = if point.preferred {
                format!("{label} · {}", words::preferred(EN))
            } else {
                label.clone()
            };
            let copy = || Handler::Tag(format!("copy:cp:{}", point.id));
            let ways = if reachable {
                ways(door, point)
            } else {
                Vec::new()
            };
            let open = ways.last().map_or_else(copy, |way| reach(&way.url));
            let keys = ways
                .iter()
                .map(|way| {
                    let id = format!("{at}/{}", way.id);
                    blocks::action(sel, &id, &way.spoken, way.icon, reach(&way.url))
                })
                .collect();
            let mut items = vec![blocks::iconed_item(
                blocks::menu_item(sel, &format!("{at}/copy"), &chat::copy(EN), copy()),
                "Copy",
            )];
            let others = points
                .iter()
                .any(|other| other.kind == point.kind && other.id != point.id);
            if others && !point.preferred {
                let act = Act::new(
                    "person.prefer_contact_point",
                    json!({ "point_id": point.id }),
                );
                items.push(blocks::iconed_item(
                    blocks::menu_item(
                        sel,
                        &format!("{at}/prefer"),
                        &words::make_preferred(EN),
                        Handler::Act(act),
                    ),
                    "Star",
                ));
            }
            let menu = blocks::menu(
                &format!("{at}/menu"),
                vec![blocks::menu_section("", items)],
                sel,
            );
            let base = blocks::fact(&shown, &point.value, fact_kind(&point.kind));
            let base = blocks::fact_actions(sel, base, &at, Some(open), None);
            blocks::fact_keys(base, keys, Some(menu))
        })
        .collect()
}

fn fact_kind(kind: &str) -> wire::RoomFactKind {
    match kind {
        "phone" => wire::RoomFactKind::Phone,
        "email" => wire::RoomFactKind::Email,
        "address" => wire::RoomFactKind::Address,
        "url" => wire::RoomFactKind::Link,
        _ => wire::RoomFactKind::Text,
    }
}

/// How old someone turns on the next `MM-DD` on or after `today`. None without a year of birth.
fn turning(date: &str, today: &str) -> Option<i64> {
    let born: i64 = date.get(..4)?.parse().ok()?;
    let days = days_until_month_day(date.get(5..)?, today)?;
    let next = civil::plus_days(today, days)?;
    let year: i64 = next.get(..4)?.parse().ok()?;
    let age = year - born;
    (age > 0).then_some(age)
}

/// A person's dates, one line each. A tap turns the reminder on the day on or off. `gift` is the
/// person a birthday's gift reminder is for, or none on the member's own card.
pub(super) fn date_lines(
    sel: &mut Sel,
    dates: &[reads::PersonDate],
    reminders: &BTreeMap<String, String>,
    today: &str,
    gift: Option<&str>,
) -> Vec<wire::RoomFact> {
    dates
        .iter()
        .map(|date| {
            let at = format!("date/{}", date.id);
            let mut label = date_words(&date.kind, date.label.as_deref());
            let day = date
                .date
                .get(date.date.len().saturating_sub(5)..)
                .unwrap_or_default();
            if let Some(days) =
                days_until_month_day(day, today).filter(|days| *days <= UPCOMING_DAYS)
            {
                label = format!("{label} · {}", lowered(&when_words(days)));
            }
            let birthday = date.kind == "birthday";
            let mut value = civil::yearly(EN, &date.date);
            if let Some(age) = turning(&date.date, today).filter(|_| birthday) {
                value = fill(
                    &words::day_turning(EN),
                    &[
                        ("day", &civil::yearly(EN, &format!("--{day}"))),
                        ("age", &age.to_string()),
                    ],
                );
            }
            let (note, item, tag) = match reminders.get(&date.id) {
                Some(reminder) => (
                    words::reminder_on(EN),
                    words::reminder_stop(EN),
                    format!("rem:off:{reminder}"),
                ),
                None => (
                    words::remind_me(EN),
                    words::remind_me(EN),
                    format!("rem:on:{}", date.id),
                ),
            };
            let keys = gift
                .filter(|_| birthday)
                .map(|person| {
                    blocks::action(
                        sel,
                        &format!("{at}/gift"),
                        &words::gift_reminder(EN),
                        "Gift",
                        Handler::Open(super::reminders::gift_route(person, &date.id)),
                    )
                })
                .into_iter()
                .collect();
            let menu = blocks::menu_item(
                sel,
                &format!("{at}/remind"),
                &item,
                Handler::Tag(tag.clone()),
            );
            let menu = blocks::menu(
                &format!("{at}/menu"),
                vec![blocks::menu_section(
                    "",
                    vec![blocks::iconed_item(menu, "Bell")],
                )],
                sel,
            );
            let base = blocks::fact(&label, &value, wire::RoomFactKind::Text);
            let base = blocks::noted(base, &note);
            let base = blocks::fact_actions(sel, base, &at, Some(Handler::Tag(tag)), None);
            blocks::fact_keys(base, keys, Some(menu))
        })
        .collect()
}

/// Who a birthday's gift reminder is for, and when it falls: a week before, at nine, or tomorrow
/// when that has passed. None when the person or the date is gone.
pub(super) fn gift(
    b: &mut Build<'_>,
    person: &str,
    date: &str,
) -> Result<Option<(String, String)>, Refused> {
    let who = b.run(&reads::BY_ID, &Args::new().text("id", person))?;
    let Some(who) = who.rows.into_iter().next() else {
        return Ok(None);
    };
    let dates = read_person_pages(b, &reads::DATES, Args::new().text("person", person))?;
    Ok(dates
        .iter()
        .find(|held| held.id == date)
        .and_then(|held| held.date.get(held.date.len().saturating_sub(5)..))
        .and_then(|day| gift_due(day, &b.door.now_local()))
        .map(|due| (who.title, due)))
}

fn gift_due(day: &str, now: &str) -> Option<String> {
    let today = now.get(..10)?;
    let tomorrow = civil::plus_days(today, 1)?;
    let next = days_until_month_day(day, &tomorrow)?;
    let before = civil::plus_days(&tomorrow, next - GIFT_LEAD_DAYS)?;
    let due = format!("{before}{GIFT_HOUR}");
    Some(if due.as_str() > now {
        due
    } else {
        format!("{tomorrow}{GIFT_HOUR}")
    })
}

#[cfg(test)]
mod tests {
    use super::{gift_due, turning};

    #[test]
    fn a_gift_reminder_falls_a_week_before_at_nine_and_never_in_the_past() {
        for (now, due) in [
            ("2026-06-01T12:00", "2026-06-07T09:00"),
            ("2026-06-07T08:59", "2026-06-07T09:00"),
            ("2026-06-07T09:00", "2026-06-08T09:00"),
            ("2026-06-13T20:00", "2026-06-14T09:00"),
            ("2026-06-14T08:00", "2027-06-07T09:00"),
        ] {
            assert_eq!(gift_due("06-14", now).as_deref(), Some(due), "{now}");
        }
        assert_eq!(
            gift_due("02-29", "2026-02-01T10:00").as_deref(),
            Some("2026-02-21T09:00")
        );
    }

    #[test]
    fn an_age_is_the_one_reached_on_the_coming_birthday() {
        assert_eq!(turning("1987-06-14", "2026-06-13"), Some(39));
        assert_eq!(turning("1987-06-14", "2026-06-14"), Some(39));
        assert_eq!(turning("1987-06-14", "2026-06-15"), Some(40));
        assert_eq!(turning("2000-02-29", "2026-02-28"), Some(26));
        assert_eq!(turning("2000-02-29", "2026-03-01"), Some(27));
        assert_eq!(turning("--06-14", "2026-06-13"), None);
        assert_eq!(turning("2026-06-14", "2026-06-01"), None);
    }
}
