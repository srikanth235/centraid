//! What Locker makes (#1301): a password, a few words or a PIN, on one sheet over the item's form. The
//! sheet holds what it drew until the member uses it, leaves it or Locker locks. It goes into the form
//! only, says nothing of how strong it is, and is kept when the item is saved.

use centraid_api_proto::core_v1 as wire;
use zeroize::Zeroizing;

use super::blocks;
use super::form::{self, Explicit, Save};
use super::frame::room;
use super::screen::{Build, Event, Input, Outcome, RoomScreen};
use super::selector::Handler;
use crate::kit::password::{self, Words};
use crate::strings::{Locale, locker as words, shared};

const EN: Locale = Locale::En;
pub(super) const MAKE: &str = "locker/generate";
/// What the sheet answers the form with, before the thing made.
pub(super) const MADE: &str = "made:";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Password,
    Words,
    Pin,
}

impl Kind {
    const ALL: [Self; 3] = [Self::Password, Self::Words, Self::Pin];

    const fn code(self) -> &'static str {
        match self {
            Self::Password => "password",
            Self::Words => "words",
            Self::Pin => "pin",
        }
    }

    fn label(self) -> String {
        match self {
            Self::Password => words::make_password(EN),
            Self::Words => words::make_words(EN),
            Self::Pin => words::make_pin(EN),
        }
    }

    fn note(self) -> String {
        match self {
            Self::Password => words::make_password_note(EN),
            Self::Words => words::make_words_note(EN),
            Self::Pin => words::make_pin_note(EN),
        }
    }
}

pub(super) struct Make {
    kind: Kind,
    length: u32,
    symbols: bool,
    words: Words,
    digits: u32,
    made: Zeroizing<String>,
}

impl Make {
    pub(super) fn new() -> Self {
        Self {
            kind: Kind::Password,
            length: password::DEFAULT_LENGTH,
            symbols: true,
            words: Words::default(),
            digits: password::DEFAULT_PIN,
            made: Zeroizing::default(),
        }
    }

    fn draw(&mut self) {
        self.made = match self.kind {
            Kind::Password => password::generate_secure(self.length, self.symbols),
            Kind::Words => password::words_secure(self.words),
            Kind::Pin => password::pin_secure(self.digits),
        };
    }

    /// A PIN is read digit by digit, and a line of words ends between two of them.
    fn drawn(&self) -> Zeroizing<String> {
        if self.kind == Kind::Password {
            return self.made.clone();
        }
        let mut apart = Zeroizing::new(String::with_capacity(self.made.len() * 2));
        if self.kind == Kind::Words {
            for each in self.made.chars() {
                apart.push(each);
                if each == self.words.between && each != ' ' {
                    apart.push('\u{200B}');
                }
            }
            return apart;
        }
        for digit in self.made.chars() {
            if !apart.is_empty() {
                apart.push(' ');
            }
            apart.push(digit);
        }
        apart
    }

    fn settings(&self, b: &mut Build<'_>) -> Vec<wire::RoomField> {
        match self.kind {
            Kind::Password => {
                let lengths = password::LENGTHS
                    .iter()
                    .map(|length| {
                        blocks::option(
                            &length.to_string(),
                            &length.to_string(),
                            *length == self.length,
                        )
                    })
                    .collect();
                vec![
                    form::choice(
                        &mut b.sel,
                        "length",
                        &words::gen_length(EN),
                        wire::RoomChoiceStyle::Menu,
                        lengths,
                    )
                    .build(),
                    form::toggle(&mut b.sel, "symbols", &words::gen_symbols(EN), self.symbols)
                        .build(),
                ]
            }
            Kind::Words => {
                let between = password::BETWEEN
                    .iter()
                    .map(|between| {
                        let label = match between {
                            ' ' => words::make_space(EN),
                            '.' => words::make_dot(EN),
                            ',' => words::make_comma(EN),
                            '_' => words::make_underscore(EN),
                            _ => words::make_hyphen(EN),
                        };
                        blocks::option(&between.to_string(), &label, *between == self.words.between)
                    })
                    .collect();
                vec![
                    form::slider(
                        &mut b.sel,
                        "count",
                        &words::make_count(EN),
                        self.words.count,
                        &password::WORDS,
                    )
                    .build(),
                    form::choice(
                        &mut b.sel,
                        "between",
                        &words::make_between(EN),
                        wire::RoomChoiceStyle::Menu,
                        between,
                    )
                    .build(),
                    form::toggle(
                        &mut b.sel,
                        "capitals",
                        &words::make_capitals(EN),
                        self.words.capitals,
                    )
                    .build(),
                    form::toggle(
                        &mut b.sel,
                        "number",
                        &words::make_number(EN),
                        self.words.number,
                    )
                    .build(),
                ]
            }
            Kind::Pin => vec![
                form::slider(
                    &mut b.sel,
                    "digits",
                    &words::make_digits(EN),
                    self.digits,
                    &password::PIN,
                )
                .build(),
            ],
        }
    }
}

impl RoomScreen for Make {
    fn key(&self) -> String {
        MAKE.to_owned()
    }

    fn clear_ephemeral(&mut self) {
        self.made = Zeroizing::default();
    }

    fn build(&mut self, b: &mut Build<'_>) -> wire::Room {
        if self.made.is_empty() {
            self.draw();
        }
        let kinds = Kind::ALL
            .iter()
            .map(|kind| blocks::option(kind.code(), &kind.label(), *kind == self.kind))
            .collect();
        let kind = blocks::choice(
            &mut b.sel,
            "choice/kind",
            "",
            wire::RoomChoiceStyle::Segmented,
            false,
            kinds,
            "kind",
        );
        let again = blocks::action(
            &mut b.sel,
            "again",
            &words::make_again(EN),
            "Refresh",
            Handler::Tag("again".to_owned()),
        );
        let save = Save::Explicit(form::done(
            &mut b.sel,
            Explicit {
                save_label: &words::make_use(EN),
                save: Handler::Tag("use".to_owned()),
                cancel_label: &shared::kit_cancel(EN),
                cancel: Handler::Back,
                save_enabled: true,
                dirty: false,
                drafted: false,
            },
        ));
        let settings = self.settings(b);
        let mut content = vec![
            blocks::choice_block(kind),
            blocks::made(&self.drawn(), self.kind == Kind::Pin, again),
            form::form(settings, Vec::new(), save),
            blocks::footnote(&self.kind.note()),
        ];
        if self.kind == Kind::Words {
            content.push(blocks::footnote(&words::make_words_credit(EN)));
        }
        room(wire::RoomKind::Sheet, MAKE)
            .title(&words::make_title(EN))
            .secure()
            .ready(content)
            .build()
    }

    fn on(&mut self, _: &mut Event<'_>, tag: &str, input: &Input) -> Outcome {
        let within = |range: &std::ops::RangeInclusive<u32>, asked: i64| {
            u32::try_from(asked)
                .ok()
                .filter(|asked| range.contains(asked))
        };
        match (tag, input) {
            ("use", Input::Tap) => {
                return Outcome::answer(&format!("{MADE}{}", self.made.as_str()));
            }
            ("again", Input::Tap) => {}
            ("kind", Input::Option(code)) => {
                let Some(kind) = Kind::ALL.into_iter().find(|kind| kind.code() == code) else {
                    return Outcome::default();
                };
                self.kind = kind;
            }
            ("length", Input::Option(length)) => {
                let Some(length) = length
                    .parse()
                    .ok()
                    .filter(|length| password::LENGTHS.contains(length))
                else {
                    return Outcome::default();
                };
                self.length = length;
            }
            ("symbols", Input::Flag(on)) => self.symbols = *on,
            ("count", Input::Integer(count)) => {
                let Some(count) = within(&password::WORDS, *count) else {
                    return Outcome::default();
                };
                self.words.count = count;
            }
            ("between", Input::Option(between)) => {
                let Some(between) = password::BETWEEN
                    .into_iter()
                    .find(|one| between == one.encode_utf8(&mut [0; 4]))
                else {
                    return Outcome::default();
                };
                self.words.between = between;
            }
            ("capitals", Input::Flag(on)) => self.words.capitals = *on,
            ("number", Input::Flag(on)) => self.words.number = *on,
            ("digits", Input::Integer(digits)) => {
                let Some(digits) = within(&password::PIN, *digits) else {
                    return Outcome::default();
                };
                self.digits = digits;
            }
            _ => return Outcome::default(),
        }
        self.draw();
        Outcome::default()
    }
}
