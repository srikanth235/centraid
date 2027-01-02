//! The two alerts of Health that are no row of the vault: the cycle's, worked out from the member's
//! own periods, and the end of a rest between sets.

use centraid_domain::apps::health::{cycle, gym};
use centraid_domain::civil::shift_day;
use centraid_domain::read::Args;
use centraid_vault::time::recurrence::parse_instant_ms;
use centraid_vault::time::zone::{FireZone, parse_wall_iso};

use super::cycle_alert::{self, Setting};
use super::desired::{CYCLE, Extra, Opens, Words};
use super::rest_timer::{self, Rest};
use super::scheduler::Offer;
use crate::handle::HandleState;
use crate::rooms::RoomCtx as _;

const LEAD_DAYS: i64 = 2;
const HOUR: &str = "09:00";

fn today(zone: &FireZone, now_ms: i64) -> String {
    let now = zone.zoned_parts(now_ms);
    format!("{:04}-{:02}-{:02}", now.year, now.month, now.day)
}

impl HandleState {
    fn stored(&self, key: &str) -> Option<String> {
        self.device().ok()?.get(key).ok().flatten()
    }

    fn cycle_setting(&self) -> Setting {
        let key = cycle_alert::key(&self.device_vault_id());
        Setting::read(self.stored(&key).as_deref())
    }

    /// The first day the next period is likely, from the member's own periods.
    fn likely_day(&self, today: &str) -> Option<String> {
        let args = Args::new().day("today", today);
        let periods = self.reader().ok()?.run(&cycle::PERIODS, &args).ok()?.rows;
        cycle::estimate(&periods, today).map(|estimate| estimate.earliest)
    }

    fn cycle_notice(&self, zone: &FireZone, now_ms: i64, words: &dyn Words) -> Option<Extra> {
        let setting = self.cycle_setting();
        if !setting.on {
            return None;
        }
        let likely = self.likely_day(&today(zone, now_ms))?;
        let rings = || {
            let day = shift_day(&likely, -LEAD_DAYS)?;
            let wall = parse_wall_iso(&format!("{day}T{HOUR}"))?;
            parse_instant_ms(&zone.resolve_wall_time_forward(wall).instant)
        };
        let fire_at_ms = match &setting.snoozed {
            Some((day, until)) if *day == likely => *until,
            _ => rings()?,
        };
        let (title, body) = words.private("cycle_day");
        Some(Extra {
            id: format!("{CYCLE}-{fire_at_ms}"),
            backup: false,
            fire_at_ms,
            title,
            body,
            opens: Opens::Cycle,
        })
    }

    /// The end of the rest that is running, while the workout it belongs to is still open.
    fn rest_notice(&self, details: bool, words: &dyn Words) -> Option<Extra> {
        let rest = Rest::read(
            self.stored(&rest_timer::key(&self.device_vault_id()))
                .as_deref(),
        )?;
        let running = self.reader().ok()?.run(&gym::RUNNING, &Args::new()).ok()?;
        if !running.rows.iter().any(|open| open.id == rest.workout_id) {
            return None;
        }
        let (title, body) = if details {
            (words.rest_over(), rest.exercise)
        } else {
            words.private("workout")
        };
        Some(Extra {
            id: format!("rest-{}", rest.ends_ms),
            backup: false,
            fire_at_ms: rest.ends_ms,
            title,
            body,
            opens: Opens::Gym,
        })
    }

    pub(super) fn health_offer(
        &self,
        zone: &str,
        now_ms: i64,
        details: bool,
        words: &dyn Words,
    ) -> Offer {
        let Ok(zone) = FireZone::named(zone).or_else(|_| FireZone::named("UTC")) else {
            return Offer::default();
        };
        let notices: Vec<Extra> = [
            self.rest_notice(details, words),
            self.cycle_notice(&zone, now_ms, words),
        ]
        .into_iter()
        .flatten()
        .collect();
        Offer {
            wanted: notices.iter().map(|notice| notice.id.clone()).collect(),
            notices,
        }
    }

    /// Move the cycle's alert for the period it is about, and no later one.
    pub(super) fn snooze_cycle(
        &self,
        zone: &str,
        now_ms: i64,
        until: i64,
    ) -> crate::error::Result<bool> {
        let setting = self.cycle_setting();
        let zone = FireZone::named(zone)
            .or_else(|_| FireZone::named("UTC"))
            .ok();
        let likely = zone.and_then(|zone| self.likely_day(&today(&zone, now_ms)));
        let Some(likely) = likely.filter(|_| setting.on) else {
            return Ok(false);
        };
        let moved = Setting {
            on: true,
            snoozed: Some((likely, until)),
        };
        let key = cycle_alert::key(&self.device_vault_id());
        self.device()?.put_core_owned(&key, &moved.stored())?;
        Ok(true)
    }
}
