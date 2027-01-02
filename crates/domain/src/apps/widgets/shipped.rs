use super::{Saved, card::Target, draw::Pen, my_day, schedule};
use centraid_vault::commands::widget::{Part, Recipe, Size, Source};

const HEALTH: &str = "health/small";
/// What Siri answers to “What’s next”. No phone places it.
const NEXT: &str = "next";

/// The widgets every phone offers without making one, by the key the phone asks for.
#[must_use]
pub fn shipped(key: &str) -> Option<Saved> {
    let tile = |size, sources: &[Source]| Recipe {
        size,
        parts: sources.iter().map(|s| Part::new(*s, None)).collect(),
        ..Recipe::single(Part::new(Source::Events, None))
    };
    let recipe = match key {
        "today/small" => tile(Size::Small, &[Source::Events]),
        "today/medium" => tile(Size::Medium, &[Source::Events]),
        "today/large" => my_day(),
        "reminders/small" => tile(Size::Small, &[Source::Reminders]),
        "reminders/medium" => tile(Size::Medium, &[Source::Reminders]),
        HEALTH => tile(
            Size::Small,
            &[Source::Medicines, Source::Water, Source::Sleep],
        ),
        NEXT => tile(Size::Small, &[Source::Events, Source::Reminders]),
        _ => return None,
    };
    Some(Saved {
        id: key.to_owned(),
        ..Saved::preview(String::new(), recipe)
    })
}

impl Pen<'_, '_> {
    pub(super) fn tile(&mut self) {
        let source = match self.saved.id.as_str() {
            HEALTH => self.health(),
            NEXT => Some(self.whats_next()),
            _ => {
                if let Some(part) = self.recipe.parts.first() {
                    self.single(part);
                }
                return;
            }
        };
        if let Some(source) = source {
            self.single(&Part::new(source, None));
        } else {
            self.paint("night");
            self.view.open = Target::Health;
            self.say("Health", "Open Centraid");
        }
    }

    fn health(&mut self) -> Option<Source> {
        let now = self.times.clock.now;
        let doses = self.doses();
        if doses.iter().any(|dose| dose.due(now)) {
            Some(Source::Medicines)
        } else if self.drunk().is_some_and(|water| water.lately) {
            Some(Source::Water)
        } else if self.slept().is_some() {
            Some(Source::Sleep)
        } else {
            (!doses.is_empty()).then_some(Source::Medicines)
        }
    }

    fn whats_next(&mut self) -> Source {
        let events = schedule::events(&mut self.times, self.facts, 2).unwrap_or_default();
        let today = self
            .upcoming(&events)
            .is_some_and(|event| event.day <= self.times.day);
        if !today && self.tasks(Source::Reminders).total > 0 {
            Source::Reminders
        } else {
            Source::Events
        }
    }
}
