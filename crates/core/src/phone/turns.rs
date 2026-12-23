use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

/// A backup pass and the member's check take turns on the one gateway. The check goes first: a pass
/// that is running stops at its next step, and none starts until the check is over.
#[derive(Debug, Default)]
pub(crate) struct Turns {
    held: Mutex<Held>,
    pass_over: Condvar,
}

#[derive(Debug, Default)]
struct Held {
    pass: bool,
    check: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Taken {
    ByPass,
    ByCheck,
}

/// The turn, given back when it goes out of scope.
pub(crate) struct Turn<'a> {
    turns: &'a Turns,
    check: bool,
}

impl Turns {
    fn lock(&self) -> MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn pass(&self) -> Result<Turn<'_>, Taken> {
        let mut held = self.lock();
        if held.check {
            return Err(Taken::ByCheck);
        }
        if held.pass {
            return Err(Taken::ByPass);
        }
        held.pass = true;
        Ok(Turn {
            turns: self,
            check: false,
        })
    }

    /// Take the turn for a check, waiting for a running pass to stop. `None` while another check has it.
    pub(crate) fn check(&self) -> Option<Turn<'_>> {
        let mut held = self.lock();
        if held.check {
            return None;
        }
        held.check = true;
        while held.pass {
            held = self
                .pass_over
                .wait(held)
                .unwrap_or_else(PoisonError::into_inner);
        }
        Some(Turn {
            turns: self,
            check: true,
        })
    }

    pub(crate) fn pass_running(&self) -> bool {
        self.lock().pass
    }

    pub(crate) fn check_asked(&self) -> bool {
        self.lock().check
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut held = self.turns.lock();
        if self.check {
            held.check = false;
        } else {
            held.pass = false;
            self.turns.pass_over.notify_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_waits_for_the_pass_it_stopped_and_no_pass_starts_until_it_is_over() {
        let turns = Turns::default();
        let pass = turns.pass().unwrap_or_else(|_| panic!("the turn is free"));
        assert!(matches!(turns.pass(), Err(Taken::ByPass)));
        std::thread::scope(|scope| {
            let checking = scope.spawn(|| {
                let turn = turns.check();
                assert!(turn.is_some() && !turns.pass_running());
                assert!(matches!(turns.pass(), Err(Taken::ByCheck)));
                assert!(turns.check().is_none(), "one check at a time");
            });
            while !turns.check_asked() {
                std::thread::yield_now();
            }
            assert!(turns.pass_running(), "the pass gives the turn back itself");
            drop(pass);
            checking
                .join()
                .unwrap_or_else(|_| panic!("the check has its turn"));
        });
        assert!(turns.pass().is_ok(), "and then passes run again");
    }
}
