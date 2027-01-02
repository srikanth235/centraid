//! One tool's part of the plan and the steps back from it.

/// The most steps one tool can take back; the oldest is forgotten first.
pub(in crate::room::photos) const MOST_STEPS: usize = 50;

#[derive(Debug, Clone, Default)]
pub(in crate::room::photos) struct Steps<T> {
    now: T,
    past: Vec<T>,
    next: Vec<T>,
    /// What is being changed bit by bit (a drag, typing): its changes are one step.
    open: Option<String>,
}

impl<T: Clone + PartialEq> Steps<T> {
    pub fn now(&self) -> &T {
        &self.now
    }

    /// One step.
    pub fn change(&mut self, change: impl FnOnce(&mut T)) {
        self.settle();
        self.take(change);
    }

    /// A step that goes on while `what` does, until [`Self::settle`].
    pub fn moving(&mut self, what: &str, change: impl FnOnce(&mut T)) {
        if self.open.as_deref() == Some(what) {
            change(&mut self.now);
            return;
        }
        self.settle();
        if self.take(change) {
            self.open = Some(what.to_owned());
        }
    }

    fn take(&mut self, change: impl FnOnce(&mut T)) -> bool {
        let before = self.now.clone();
        change(&mut self.now);
        if self.now == before {
            return false;
        }
        if self.past.len() == MOST_STEPS {
            self.past.remove(0);
        }
        self.past.push(before);
        self.next.clear();
        true
    }

    /// The drag or the typing ended. One that came back to where it began is no step.
    pub fn settle(&mut self) {
        if self.open.take().is_some() && self.past.last() == Some(&self.now) {
            self.past.pop();
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.next.is_empty()
    }

    pub fn undo(&mut self) {
        self.settle();
        if let Some(before) = self.past.pop() {
            self.next.push(std::mem::replace(&mut self.now, before));
        }
    }

    pub fn redo(&mut self) {
        self.settle();
        if let Some(after) = self.next.pop() {
            self.past.push(std::mem::replace(&mut self.now, after));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_go_back_and_forward_and_a_new_one_forgets_what_was_undone() {
        let mut steps = Steps::<i32>::default();
        steps.change(|now| *now = 1);
        steps.change(|now| *now = 1);
        steps.change(|now| *now = 2);
        steps.undo();
        assert_eq!(*steps.now(), 1);
        steps.redo();
        assert_eq!(*steps.now(), 2);
        steps.undo();
        steps.change(|now| *now = 5);
        assert!(!steps.can_redo());
        steps.undo();
        steps.undo();
        assert_eq!((*steps.now(), steps.can_undo()), (0, false));
        steps.undo();
        assert_eq!(*steps.now(), 0);
    }

    #[test]
    fn a_drag_is_one_step_and_one_that_came_back_is_none() {
        let mut steps = Steps::<i32>::default();
        for value in 1..=40 {
            steps.moving("slide", |now| *now = value);
        }
        steps.settle();
        steps.moving("slide", |now| *now = 60);
        steps.moving("slide", |now| *now = 40);
        steps.settle();
        steps.undo();
        assert_eq!((*steps.now(), steps.can_undo()), (0, false));
    }

    #[test]
    fn only_the_last_steps_are_kept() {
        let mut steps = Steps::<usize>::default();
        for value in 1..=MOST_STEPS + 10 {
            steps.change(|now| *now = value);
        }
        for _ in 0..MOST_STEPS {
            assert!(steps.can_undo());
            steps.undo();
        }
        assert_eq!((*steps.now(), steps.can_undo()), (10, false));
    }
}
