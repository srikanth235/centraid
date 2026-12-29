//! The part of a video that is kept.

use serde_json::{Value, json};

/// The shortest video a trim leaves. The handles move by a second for a keyboard and a screen reader,
/// and the times beside them are whole seconds, so nothing shorter could be set or read there.
pub(in crate::room::photos) const SHORTEST_MS: u64 = 1000;
pub(in crate::room::photos) const STEP_MS: i64 = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(in crate::room::photos) struct Cut {
    start: u64,
    /// `None` is the end of the video, whatever its length turns out to be.
    end: Option<u64>,
    pub muted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::room::photos) enum Handle {
    Start,
    End,
}

impl Cut {
    /// Where the kept part starts and ends in a video of this length.
    pub fn span(self, length: u64) -> (u64, u64) {
        let end = self
            .end
            .unwrap_or(length)
            .clamp(SHORTEST_MS.min(length), length);
        (self.start.min(end.saturating_sub(SHORTEST_MS)), end)
    }

    pub fn shortens(self, length: u64) -> bool {
        self.span(length) != (0, length)
    }

    /// Moves one handle and leaves the other where it is.
    pub fn put(&mut self, handle: Handle, to: u64, length: u64) {
        let (start, end) = self.span(length);
        match handle {
            Handle::Start => self.start = to.min(end.saturating_sub(SHORTEST_MS)),
            Handle::End => {
                let end = to.max(start + SHORTEST_MS).min(length);
                self.end = (end < length).then_some(end);
            }
        }
    }

    pub fn drag(&mut self, start: u64, end: u64, length: u64) {
        let was = self.span(length);
        if start != was.0 {
            self.put(Handle::Start, start, length);
        }
        if end != was.1 {
            self.put(Handle::End, end, length);
        }
    }

    pub fn step(&mut self, handle: Handle, by: i64, length: u64) {
        let (start, end) = self.span(length);
        let from = if handle == Handle::Start { start } else { end };
        self.put(handle, from.saturating_add_signed(by), length);
    }

    pub fn can_step(self, handle: Handle, by: i64, length: u64) -> bool {
        let mut moved = self;
        moved.step(handle, by, length);
        moved.span(length) != self.span(length)
    }

    pub fn kept(self) -> Value {
        json!({ "start": self.start, "end": self.end, "muted": self.muted })
    }

    pub fn of(kept: &Value) -> Option<Self> {
        Some(Self {
            start: kept["start"].as_u64()?,
            end: kept["end"].as_u64(),
            muted: kept["muted"].as_bool()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: u64 = 60_000;

    #[test]
    fn a_handle_stops_at_the_ends_and_a_second_from_the_other() {
        let mut cut = Cut::default();
        cut.drag(11_000, 43_000, MINUTE);
        assert_eq!(cut.span(MINUTE), (11_000, 43_000));
        cut.drag(50_000, 43_000, MINUTE);
        assert_eq!(cut.span(MINUTE), (42_000, 43_000));
        cut.drag(42_000, 3, MINUTE);
        assert_eq!(cut.span(MINUTE), (42_000, 43_000));
        cut.drag(42_000, u64::MAX, MINUTE);
        assert_eq!(cut.span(MINUTE), (42_000, MINUTE));
        cut.drag(0, MINUTE, MINUTE);
        assert_eq!(cut, Cut::default());
    }

    #[test]
    fn steps_of_a_second_reach_every_place_and_stop() {
        let mut cut = Cut::default();
        assert!(!cut.can_step(Handle::Start, -STEP_MS, MINUTE));
        assert!(!cut.can_step(Handle::End, STEP_MS, MINUTE));
        for _ in 0..100 {
            cut.step(Handle::Start, STEP_MS, MINUTE);
        }
        assert_eq!(cut.span(MINUTE), (59_000, MINUTE));
        assert!(!cut.can_step(Handle::Start, STEP_MS, MINUTE));
        for _ in 0..100 {
            cut.step(Handle::Start, -STEP_MS, MINUTE);
        }
        cut.step(Handle::End, -STEP_MS, MINUTE);
        assert_eq!(cut.span(MINUTE), (0, 59_000));
    }

    #[test]
    fn a_video_shorter_than_the_shortest_is_kept_whole() {
        for length in [0, 1, 700, 1000] {
            let mut cut = Cut::default();
            cut.drag(300, 500, length);
            cut.step(Handle::End, -STEP_MS, length);
            assert_eq!(cut.span(length), (0, length), "{length}");
            assert!(!cut.shortens(length));
        }
    }

    #[test]
    fn a_kept_cut_reads_back() {
        let mut cut = Cut::default();
        cut.drag(5_000, 9_000, MINUTE);
        cut.muted = true;
        assert_eq!(Cut::of(&cut.kept()), Some(cut));
        assert_eq!(Cut::of(&Cut::default().kept()), Some(Cut::default()));
        assert_eq!(Cut::of(&json!({})), None);
    }
}
