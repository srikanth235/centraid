use super::super::form;
use super::super::screen::Input;
use super::super::selector::Sel;
use super::{AmountEdit, fmt_minor};
use centraid_domain::money as fmt_money;

/// An amount kept as it was typed, so an empty box and a typed zero stay different and a change
/// of currency reads the same digits again.
#[derive(Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(in super::super) struct TypedMoney(String);

impl TypedMoney {
    pub(in super::super) fn of(minor: i64, currency: &str) -> Self {
        let exponent = u32::from(fmt_money::minor_units(currency));
        let text = fmt_money::amount_text(minor, exponent);
        Self(match text.split_once('.') {
            Some((whole, fraction)) if fraction.bytes().all(|b| b == b'0') => whole.to_owned(),
            _ => text,
        })
    }

    pub(in super::super) fn typed(text: &str) -> Self {
        Self(text.to_owned())
    }

    pub(in super::super) fn text(&self) -> &str {
        &self.0
    }

    pub(in super::super) fn take(&mut self, input: &Input, currency: &str) {
        match input {
            Input::Text(text) => text.clone_into(&mut self.0),
            Input::Integer(minor) => *self = Self::of(*minor, currency),
            _ => {}
        }
    }

    pub(in super::super) fn empty(&self) -> bool {
        self.0.trim().is_empty()
    }

    fn read(&self, currency: &str) -> (AmountEdit, Option<i64>) {
        let mut edit = AmountEdit::default();
        if self.empty() {
            return (edit, None);
        }
        let minor = edit.read(&Input::Text(self.0.clone()), currency);
        (edit, minor)
    }

    pub(in super::super) fn minor(&self, currency: &str) -> Option<i64> {
        self.read(currency).1
    }

    /// Whether what is typed is an amount, or nothing is typed.
    pub(in super::super) fn valid(&self, currency: &str) -> bool {
        self.empty() || self.minor(currency).is_some()
    }

    pub(in super::super) fn field(
        &self,
        sel: &mut Sel,
        name: &str,
        label: &str,
        currency: &str,
    ) -> form::Field {
        let (edit, minor) = self.read(currency);
        let minor = minor.unwrap_or_default();
        edit.field(
            sel,
            name,
            label,
            minor,
            currency,
            &fmt_minor(minor, currency),
        )
        .money_entry(&self.0)
    }
}

fn whole(minor: i64, currency: &str, up: bool) -> String {
    let unit = 10_i64.pow(u32::from(fmt_money::minor_units(currency)));
    let over = minor.rem_euclid(unit);
    let whole = if over == 0 || minor.abs() < unit {
        minor
    } else if up || over * 2 >= unit {
        minor.saturating_add(unit - over)
    } else {
        minor - over
    };
    fmt_minor(whole, currency)
}

/// A figure worked out here, to the nearest whole unit of its money.
pub(in super::super) fn about_minor(minor: i64, currency: &str) -> String {
    whole(minor, currency, false)
}

/// A figure that has to be enough, so never rounded down.
pub(in super::super) fn up_minor(minor: i64, currency: &str) -> String {
    whole(minor, currency, true)
}
