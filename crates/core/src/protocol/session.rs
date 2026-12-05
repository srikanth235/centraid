use std::collections::BTreeMap;

use super::error::{ProtocolError, Result};

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum RequestKind {
    // Cancellation must not interrupt a bounded SQLite read transaction (#1020).
    Bounded,
    Unbounded,
}

#[derive(Debug, Default)]
pub struct Session {
    next: u64,
    in_flight: BTreeMap<u64, RequestKind>,
    highest_minted: u64,
}

impl Session {
    pub fn new() -> Self {
        Self {
            next: 1,
            in_flight: BTreeMap::new(),
            highest_minted: 0,
        }
    }

    pub fn begin(&mut self, kind: RequestKind) -> u64 {
        let id = self.next;
        self.next = self
            .next
            .checked_add(1)
            .expect("a connection that issued 2^64 requests has other problems");
        self.highest_minted = id;
        self.in_flight.insert(id, kind);
        id
    }

    pub fn accept(&mut self, id: u64, kind: RequestKind) -> Result<()> {
        if id == 0 {
            return Err(ProtocolError::BadRequestId(id));
        }
        if self.in_flight.contains_key(&id) {
            return Err(ProtocolError::BadRequestId(id));
        }
        self.in_flight.insert(id, kind);
        Ok(())
    }

    pub fn settle(&mut self, id: u64) -> bool {
        self.in_flight.remove(&id).is_some()
    }

    pub fn cancel(&mut self, id: u64) -> Result<bool> {
        match self.in_flight.get(&id) {
            None => Ok(false),
            Some(RequestKind::Bounded) => Err(ProtocolError::NotCancellable(id)),
            Some(RequestKind::Unbounded) => {
                self.in_flight.remove(&id);
                Ok(true)
            }
        }
    }

    pub fn is_in_flight(&self, id: u64) -> bool {
        self.in_flight.contains_key(&id)
    }

    pub fn in_flight_count(&self) -> usize {
        self.in_flight.len()
    }

    pub fn highest_minted(&self) -> u64 {
        self.highest_minted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_monotonic_never_zero_and_never_reused() {
        let mut session = Session::new();
        let mut seen = Vec::new();
        for _ in 0..100 {
            let id = session.begin(RequestKind::Bounded);
            assert_ne!(id, 0, "zero is the handshake");
            if let Some(previous) = seen.last() {
                assert!(id > *previous, "{id} after {previous}");
            }
            seen.push(id);
            session.settle(id);
        }
        let next = session.begin(RequestKind::Bounded);
        assert!(!seen.contains(&next));
        assert!(next > *seen.last().expect("some ids"));
    }

    #[test]
    fn an_unbounded_request_cancels_and_a_bounded_one_refuses() {
        let mut session = Session::new();
        let bounded = session.begin(RequestKind::Bounded);
        let unbounded = session.begin(RequestKind::Unbounded);

        assert!(session.cancel(unbounded).expect("cancellable"));
        assert!(!session.is_in_flight(unbounded));

        let error = session
            .cancel(bounded)
            .expect_err("bounded reads are bounded");
        assert!(
            matches!(error, ProtocolError::NotCancellable(id) if id == bounded),
            "{error:?}"
        );
        assert!(
            session.is_in_flight(bounded),
            "a refused cancel must not settle the request"
        );
    }

    #[test]
    fn a_cancel_that_raced_the_answer_is_a_no_op() {
        let mut session = Session::new();
        let id = session.begin(RequestKind::Unbounded);
        assert!(session.settle(id));
        assert!(!session.cancel(id).expect("a late cancel is not an error"));

        let next = session.begin(RequestKind::Unbounded);
        assert_ne!(next, id, "the id was reused and the late cancel would bite");
    }

    #[test]
    fn an_answer_to_an_unknown_id_is_reported_not_fatal() {
        let mut session = Session::new();
        assert!(!session.settle(404));
    }

    #[test]
    fn a_peer_minted_id_is_accepted_once_and_never_zero() {
        let mut session = Session::new();
        session.accept(9, RequestKind::Unbounded).expect("accepted");
        assert!(session.is_in_flight(9));
        assert!(session.accept(9, RequestKind::Unbounded).is_err());
        assert!(session.accept(0, RequestKind::Bounded).is_err());
    }

    #[test]
    fn the_registry_counts_only_what_is_in_flight() {
        let mut session = Session::new();
        let ids: Vec<u64> = (0..5)
            .map(|_| session.begin(RequestKind::Bounded))
            .collect();
        assert_eq!(session.in_flight_count(), 5);
        for id in ids {
            session.settle(id);
        }
        assert_eq!(session.in_flight_count(), 0);
    }
}
