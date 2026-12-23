use centraid_api_proto::core_v1 as wire;

use crate::stage::Planned;

const CHUNK: u64 = centraid_media::sealed::CHUNK_BYTES as u64;
const WHOLE_BYTES: u64 = 16 * 1024 * 1024;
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
    fn in_session(&self, session: &str) -> bool {
        self.session.as_deref() == Some(session)
    }
    fn lane(&self) -> usize {
        usize::from(self.need.stream_lane == 2)
    }
    fn joins(&self) -> bool {
        self.priority == 2
            && self.plan.unknown
            && !self.need.source_key.is_empty()
            && (!self.need.media_type.starts_with("video/") || self.need.paired_role == "motion")
    }
    fn expected_bytes(&self) -> i64 {
        i64::try_from(if self.need.size == 0 {
            CHUNK
        } else {
            self.need.size
        })
        .unwrap_or(i64::MAX)
    }
    /// A photograph is read to its end even when that overdraws the lane: the debt is carried,
    /// and a reader is not parked in the middle of a few megabytes.
    fn reading(mut self, quantum: u64) -> Self {
        self.need.quantum_bytes = quantum;
        if self.joins() && self.need.size <= WHOLE_BYTES {
            let size = match self.need.size {
                0 => WHOLE_BYTES,
                size => size,
            };
            self.need.quantum_bytes = quantum.max((size / CHUNK + 1) * CHUNK);
        }
        self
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
    batch: Vec<Work>,
    turn: usize,
    credit: [i64; 2],
    spent: [u64; 2],
    fresh_in_oldest: bool,
    displaced: Option<String>,
}

impl Default for Drr {
    fn default() -> Self {
        Self {
            work: [None, None, None],
            batch: Vec::new(),
            turn: 0,
            credit: QUANTA,
            spent: [0; 2],
            fresh_in_oldest: false,
            displaced: None,
        }
    }
}

impl Drr {
    pub fn take_displaced(&mut self) -> Option<String> {
        self.displaced.take()
    }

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
    fn held(&self) -> impl Iterator<Item = &Work> {
        self.work.iter().flatten().chain(&self.batch)
    }
    fn held_mut(&mut self) -> impl Iterator<Item = &mut Work> {
        self.work.iter_mut().flatten().chain(&mut self.batch)
    }
    fn drop_where(&mut self, gone: impl Fn(&Work) -> bool) -> Vec<Work> {
        let mut dropped = Vec::new();
        for work in &mut self.work {
            dropped.extend(work.take_if(|work| gone(work)));
        }
        dropped.extend(self.batch.extract_if(.., |work| gone(work)));
        dropped
    }
    pub fn started(&mut self, begin: &wire::StageBegin, session: &str) {
        if let Some(work) = self.held_mut().find(|work| work.matches(begin)) {
            work.session = Some(session.to_owned());
            work.paused = false;
        }
    }
    pub fn progress(&mut self, session: &str, bytes: u64) {
        let Some(work) = self.held_mut().find(|work| work.in_session(session)) else {
            return;
        };
        work.paused = false;
        let (lane, charged) = (work.lane(), work.priority == 2);
        if charged {
            self.spent[lane] = self.spent[lane].saturating_add(bytes);
            self.credit[lane] =
                self.credit[lane].saturating_sub(i64::try_from(bytes).unwrap_or(i64::MAX));
        }
    }
    fn advance(&mut self, lane: usize) {
        if self.credit[lane] <= 0 {
            self.turn = 1 - lane;
        }
    }
    pub fn pause(&mut self, session: &str) {
        let Some(work) = self.held_mut().find(|work| work.in_session(session)) else {
            return;
        };
        work.paused = true;
        let lane = work.lane();
        self.advance(lane);
    }
    pub fn finish(&mut self, session: &str) {
        for work in self.drop_where(|work| work.in_session(session)) {
            self.advance(work.lane());
        }
    }
    pub fn failed(&mut self, failure: &wire::StageFailure) {
        self.drop_where(|work| {
            if failure.source_key.is_empty() {
                !failure.content_hash.is_empty() && work.need.content_hash == failure.content_hash
            } else {
                work.need.source_key == failure.source_key
                    && work.need.version_token == failure.version_token
            }
        });
    }
    pub fn cancel_source(&mut self, source: &str) {
        self.drop_where(|work| work.need.source_key == source);
    }
    pub fn retained(&self) -> Vec<wire::NeedBytes> {
        self.held().map(|work| work.need.clone()).collect()
    }
    pub fn discard(&mut self, need: &wire::NeedBytes) -> Vec<String> {
        self.drop_where(|work| {
            work.need.os_ref == need.os_ref
                && work.need.source_key == need.source_key
                && work.need.version_token == need.version_token
                && work.need.paired_role == need.paired_role
        })
        .into_iter()
        .filter_map(|work| work.session)
        .collect()
    }
    fn contains(&self, work: &Work) -> bool {
        self.held().any(|held| held.same(work))
    }
    pub fn select_batch(&mut self, newest: &[Work], oldest: &[Work], most: usize) -> Vec<Work> {
        for open in std::mem::take(&mut self.batch) {
            if open.session.is_none() {
                continue;
            }
            match self.work.iter_mut().find(|slot| slot.is_none()) {
                Some(slot) => *slot = Some(open),
                None => self.displaced = open.session,
            }
        }
        let Some(first) = self.select(newest, oldest) else {
            return Vec::new();
        };
        let quantum = first.need.quantum_bytes;
        let mut picked = vec![first.reading(quantum)];
        let first = &picked[0];
        if !first.joins() || first.session.is_some() || first.need.stream_lane == 0 {
            return picked;
        }
        let lane = first.lane();
        let mut left = i64::try_from(quantum).unwrap_or(i64::MAX) - first.expected_bytes();
        for next in if lane == 0 { newest } else { oldest } {
            if picked.len() >= most || !next.joins() || next.expected_bytes() > left {
                break;
            }
            if self.contains(next) {
                continue;
            }
            left -= next.expected_bytes();
            let mut next = next.clone();
            next.need.stream_lane = (lane + 1) as u32;
            let next = next.reading(quantum);
            self.batch.push(next.clone());
            picked.push(next);
        }
        picked
    }
    fn select(&mut self, newest: &[Work], oldest: &[Work]) -> Option<Work> {
        if let Some(priority) = newest
            .iter()
            .filter(|work| work.priority < 2)
            .min_by_key(|work| (work.priority, work.need.size > CHUNK))
        {
            let existing = self
                .work
                .iter()
                .position(|work| work.as_ref().is_some_and(|work| work.same(priority)));
            let replace = if existing.is_none() && self.work.iter().all(Option::is_some) {
                self.work
                    .iter()
                    .enumerate()
                    .filter_map(|(at, held)| {
                        held.as_ref()
                            .filter(|held| held.paused && held.priority > priority.priority)
                            .map(|held| (at, held.priority))
                    })
                    .max_by_key(|(at, priority)| (*priority, *at))
                    .map(|(at, _)| at)
            } else {
                None
            };
            if let Some(at) = existing
                .or_else(|| self.work.iter().position(Option::is_none))
                .or(replace)
            {
                if replace == Some(at) {
                    self.displaced = self.work[at].take().and_then(|work| work.session);
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn work(id: &str, priority: u8) -> Work {
        let mut work = Work::new(
            wire::NeedBytes {
                os_ref: id.to_owned(),
                size: CHUNK,
                ..Default::default()
            },
            Planned {
                h: centraid_media::sealed::PlaintextHash::of(id.as_bytes()),
                len: CHUNK,
                owed: None,
                unknown: false,
                asked: false,
            },
            priority,
            0,
        );
        work.session = Some(format!("session-{id}"));
        work.paused = true;
        work
    }

    fn photo(id: usize, size: u64) -> Work {
        let mut work = work(&format!("photo-{id:02}"), 2);
        work.need.source_key = format!("camera:{id:02}");
        work.need.size = size;
        work.plan.unknown = true;
        work.session = None;
        work.paused = false;
        work.age = -i64::try_from(id).unwrap();
        work
    }

    fn names(picked: &[Work]) -> Vec<&str> {
        picked
            .iter()
            .map(|work| work.need.os_ref.as_str())
            .collect()
    }

    fn land(drr: &mut Drr, work: &Work, bytes: u64) {
        let begin = wire::StageBegin {
            os_ref: work.need.os_ref.clone(),
            source_key: work.need.source_key.clone(),
            ..Default::default()
        };
        drr.started(&begin, &work.need.os_ref);
        drr.progress(&work.need.os_ref, bytes);
        drr.finish(&work.need.os_ref);
    }

    #[test]
    fn a_batch_follows_its_lane_and_never_outspends_it() {
        let size = 5 * 1024 * 1024;
        let newest: Vec<Work> = (0..20).map(|id| photo(id, size)).collect();
        let oldest: Vec<Work> = newest.iter().rev().cloned().collect();
        let mut drr = Drr::default();
        let first = drr.select_batch(&newest, &oldest, 8);
        assert_eq!(names(&first)[..3], ["photo-00", "photo-01", "photo-02"]);
        assert_eq!(first.len(), 8);
        for work in &first {
            assert_eq!(work.need.stream_lane, 1);
            land(&mut drr, work, size);
        }
        let second = drr.select_batch(&newest[8..], &oldest[..12], 8);
        assert_eq!(
            names(&second),
            ["photo-08", "photo-09", "photo-10", "photo-11"]
        );
        for work in &second {
            land(&mut drr, work, size);
        }
        let third = drr.select_batch(&newest[12..], &oldest[..8], 8);
        assert_eq!(names(&third)[..1], ["photo-12"]);
        for work in &third {
            land(&mut drr, work, size);
        }
        let fourth = drr.select_batch(&newest[13..], &oldest[..7], 8);
        assert_eq!(names(&fourth), ["photo-19", "photo-18", "photo-17"]);
        assert!(fourth.iter().all(|work| work.need.stream_lane == 2));
    }

    #[test]
    fn a_video_goes_alone_and_an_open_member_keeps_its_reader() {
        let mut video = photo(0, 5 * 1024 * 1024);
        video.need.media_type = "video/mp4".to_owned();
        let photos = [photo(1, 0), photo(2, 0), photo(3, 0)];
        let mut drr = Drr::default();
        let alone = drr.select_batch(&[video.clone(), photos[0].clone()], &[], 8);
        assert_eq!(names(&alone), ["photo-00"]);
        land(&mut drr, &video, 1);
        let batch = drr.select_batch(&photos, &[], 8);
        assert_eq!(batch.len(), 3);
        land(&mut drr, &batch[0], 1);
        let begin = wire::StageBegin {
            os_ref: "photo-02".to_owned(),
            source_key: "camera:02".to_owned(),
            ..Default::default()
        };
        drr.started(&begin, "open");
        drr.pause("open");
        drr.select_batch(&photos[1..], &[], 8);
        assert!(drr.held().any(|work| work.in_session("open")));
        assert!(drr.take_displaced().is_none());
    }

    #[test]
    fn priority_work_replaces_one_paused_lower_priority_reader() {
        let mut drr = Drr {
            work: [
                Some(work("newest", 2)),
                Some(work("oldest", 2)),
                Some(work("boost", 2)),
            ],
            ..Default::default()
        };
        let priority = work("required-document", 1);
        let selected = drr.select(std::slice::from_ref(&priority), &[]).unwrap();
        assert_eq!(selected.need.os_ref, "required-document");
        assert_eq!(selected.need.stream_lane, 0);
        assert_eq!(selected.need.quantum_bytes, CHUNK);
        assert_eq!(drr.take_displaced().as_deref(), Some("session-boost"));
        assert!(drr.take_displaced().is_none());
        assert_eq!(drr.work.iter().flatten().count(), 3);
        assert!(drr.work[0].as_ref().unwrap().paused);
        assert!(drr.work[1].as_ref().unwrap().paused);
    }
}
