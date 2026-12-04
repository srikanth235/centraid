use centraid_api_proto::core_v1 as wire;

use crate::stage::Planned;

const CHUNK: u64 = centraid_media::sealed::CHUNK_BYTES as u64;
const QUANTA: [i64; 2] = [64 * 1024 * 1024, 16 * 1024 * 1024];

#[derive(Clone)]
pub(crate) struct Work {
    pub need: wire::NeedBytes,
    pub plan: Planned,
    priority: u8,
    pub age: i64,
    session: Option<String>,
    paused: bool,
}

impl Work {
    pub fn new(need: wire::NeedBytes, plan: Planned, priority: u8, age: i64) -> Self {
        Self {
            need,
            plan,
            priority,
            age,
            session: None,
            paused: false,
        }
    }
    fn same(&self, other: &Self) -> bool {
        self.need.os_ref == other.need.os_ref
            && self.need.source_key == other.need.source_key
            && self.need.version_token == other.need.version_token
            && self.need.paired_role == other.need.paired_role
            && self.need.content_hash == other.need.content_hash
    }
    fn matches(&self, begin: &wire::StageBegin) -> bool {
        self.need.os_ref == begin.os_ref
            && self.need.source_key == begin.source_key
            && self.need.version_token == begin.version_token
            && self.need.paired_role == begin.paired_role
    }
}

pub(crate) struct Drr {
    work: [Option<Work>; 3],
    turn: usize,
    credit: [i64; 2],
    spent: [u64; 2],
    fresh_in_oldest: bool,
}

impl Default for Drr {
    fn default() -> Self {
        Self {
            work: [None, None, None],
            turn: 0,
            credit: QUANTA,
            spent: [0; 2],
            fresh_in_oldest: false,
        }
    }
}

impl Drr {
    pub fn schedule(&mut self, schedule: centraid_vault::backup::state::LibrarySchedule) {
        if !schedule.oldest {
            self.fresh_in_oldest = false;
        }
        self.turn = usize::from(schedule.oldest);
        self.credit = [schedule.newest_credit, schedule.oldest_credit];
    }
    pub fn charges(&mut self) -> [u64; 2] {
        std::mem::take(&mut self.spent)
    }
    pub fn started(&mut self, begin: &wire::StageBegin, session: &str) {
        if let Some(work) = self
            .work
            .iter_mut()
            .flatten()
            .find(|work| work.matches(begin))
        {
            work.session = Some(session.to_owned());
            work.paused = false;
        }
    }
    pub fn progress(&mut self, session: &str, bytes: u64) {
        if let Some(at) = self.work.iter().position(|work| {
            work.as_ref()
                .is_some_and(|work| work.session.as_deref() == Some(session))
        }) {
            let lane = usize::from(
                self.work[at]
                    .as_ref()
                    .expect("selected work")
                    .need
                    .stream_lane
                    == 2,
            );
            if self.work[at].as_ref().expect("selected work").priority == 2 {
                self.spent[lane] = self.spent[lane].saturating_add(bytes);
                self.credit[lane] =
                    self.credit[lane].saturating_sub(i64::try_from(bytes).unwrap_or(i64::MAX));
            }
            self.work[at].as_mut().expect("selected work").paused = false;
        }
    }
    fn advance(&mut self, lane: usize) {
        if self.credit[lane] <= 0 {
            self.turn = 1 - lane;
        }
    }
    pub fn pause(&mut self, session: &str) {
        if let Some(at) = self.work.iter().position(|work| {
            work.as_ref()
                .is_some_and(|work| work.session.as_deref() == Some(session))
        }) {
            self.work[at].as_mut().expect("selected work").paused = true;
            self.advance(usize::from(
                self.work[at]
                    .as_ref()
                    .expect("selected work")
                    .need
                    .stream_lane
                    == 2,
            ));
        }
    }
    pub fn finish(&mut self, session: &str) {
        if let Some(at) = self.work.iter().position(|work| {
            work.as_ref()
                .is_some_and(|work| work.session.as_deref() == Some(session))
        }) {
            let lane = usize::from(
                self.work[at]
                    .as_ref()
                    .expect("selected work")
                    .need
                    .stream_lane
                    == 2,
            );
            self.work[at] = None;
            self.advance(lane);
        }
    }
    pub fn failed(&mut self, failure: &wire::StageFailure) {
        for work in &mut self.work {
            if work.as_ref().is_some_and(|work| {
                if failure.source_key.is_empty() {
                    !failure.content_hash.is_empty()
                        && work.need.content_hash == failure.content_hash
                } else {
                    work.need.source_key == failure.source_key
                        && work.need.version_token == failure.version_token
                }
            }) {
                *work = None;
            }
        }
    }
    pub fn cancel_source(&mut self, source: &str) {
        for work in &mut self.work {
            if work
                .as_ref()
                .is_some_and(|work| work.need.source_key == source)
            {
                *work = None;
            }
        }
    }
    pub fn retained(&self) -> Vec<wire::NeedBytes> {
        self.work
            .iter()
            .flatten()
            .map(|work| work.need.clone())
            .collect()
    }
    pub fn discard(&mut self, need: &wire::NeedBytes) -> Vec<String> {
        let mut sessions = Vec::new();
        for work in &mut self.work {
            if work.as_ref().is_some_and(|work| {
                work.need.os_ref == need.os_ref
                    && work.need.source_key == need.source_key
                    && work.need.version_token == need.version_token
                    && work.need.paired_role == need.paired_role
            }) && let Some(held) = work.take()
                && let Some(session) = held.session
            {
                sessions.push(session);
            }
        }
        sessions
    }
    fn contains(&self, work: &Work) -> bool {
        self.work.iter().flatten().any(|held| held.same(work))
    }
    pub fn select(&mut self, newest: &[Work], oldest: &[Work]) -> Option<Work> {
        if let Some(priority) = newest
            .iter()
            .filter(|work| work.priority < 2)
            .min_by_key(|work| (work.priority, work.need.size > CHUNK))
        {
            let existing = self
                .work
                .iter()
                .position(|work| work.as_ref().is_some_and(|work| work.same(priority)));
            if let Some(at) = existing.or_else(|| self.work.iter().position(Option::is_none)) {
                if existing.is_none() {
                    self.work[at] = Some(priority.clone());
                }
                self.work[at].as_mut().expect("priority work").priority = priority.priority;
                let mut work = self.work[at].as_ref().expect("priority work").clone();
                work.need.stream_lane = 0;
                work.need.quantum_bytes = CHUNK;
                return Some(work);
            }
        }
        let mut fresh = false;
        if self.work[1].is_none()
            && self.work[0].as_ref().is_some_and(|held| {
                held.paused && oldest.first().is_some_and(|first| first.same(held))
            })
        {
            fresh = newest
                .first()
                .is_some_and(|first| !first.same(self.work[0].as_ref().expect("held work")));
            self.work[1] = self.work[0].take();
        }
        if self.work[0].is_none() {
            self.work[0] = newest.iter().find(|work| !self.contains(work)).cloned();
        }
        if self.work[1].is_none() {
            self.work[1] = oldest.iter().find(|work| !self.contains(work)).cloned();
        }
        if self.work[2].is_none()
            && self.work[0].as_ref().is_some_and(|held| {
                held.paused && newest.first().is_some_and(|first| !first.same(held))
            })
        {
            self.work[2] = newest
                .iter()
                .find(|work| {
                    !self.contains(work)
                        && (!work.need.media_type.starts_with("video/") || work.need.size <= CHUNK)
                })
                .cloned();
            fresh |= self.work[2].is_some();
        }
        let boost = fresh && self.turn != 0 && !self.fresh_in_oldest;
        if boost {
            self.fresh_in_oldest = true;
            self.turn = 0;
        }
        let preferred = if self.turn == 0 && self.work[2].is_some() {
            2
        } else {
            self.turn
        };
        let at = if self.work[preferred].is_some() {
            Some(preferred)
        } else {
            self.work
                .iter()
                .enumerate()
                .filter_map(|(at, work)| work.as_ref().map(|work| (at, work.age)))
                .min_by_key(|(_, age)| {
                    if self.turn == 1 {
                        *age as i128
                    } else {
                        -(*age as i128)
                    }
                })
                .map(|(at, _)| at)
        }?;
        if let Some(work) = self.work[at].as_mut() {
            if self.credit[self.turn] <= 0 && !boost {
                self.credit[self.turn] = self.credit[self.turn].saturating_add(QUANTA[self.turn]);
            }
            work.need.stream_lane = (self.turn + 1) as u32;
            work.need.quantum_bytes = if boost {
                CHUNK
            } else {
                u64::try_from(self.credit[self.turn].max(1))
                    .unwrap_or(CHUNK)
                    .div_ceil(CHUNK)
                    * CHUNK
            };
            return Some(work.clone());
        }
        None
    }
}
