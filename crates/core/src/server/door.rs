//! A door that work comes in by, and that the core's shutdown waits at and closes. The one for a terminal's start (`starts`, #764)
//! closes as the shutdown begins. The one for a write of a person's text (`save`, `screenshots` and `drafts`, #777) closes only once
//! the shutdown has waited for the writes: until then the core can still finish one. Another core has doors of its own.

use crate::lock::Mutex;
use std::sync::{Arc, Condvar, MutexGuard};
use std::time::Duration;

#[derive(Default)]
struct State {
    closed: bool,
    under_way: usize,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    /// Told when a piece of work is no longer under way.
    over: Condvar,
}

#[derive(Clone, Default)]
pub(super) struct Door(Arc<Shared>);

impl Door {
    /// From here on `enter` lets nothing in.
    pub(super) fn close(&self) {
        self.0.state.lock().unwrap().closed = true;
    }

    /// Lets work in, or None once the door is closed.
    pub(super) fn enter(&self) -> Option<Inside> {
        let mut state = self.0.state.lock().unwrap();
        if state.closed {
            return None;
        }
        state.under_way += 1;
        Some(Inside(self.clone()))
    }

    /// Lets work in that is never refused, closed or not. `wait` waits for it all the same.
    pub(super) fn enter_always(&self) -> Inside {
        self.0.state.lock().unwrap().under_way += 1;
        Inside(self.clone())
    }

    /// Runs `act` when the door isn't closed, and says whether it did. `close` waits for it, so `act` never takes the door's lock.
    pub(super) fn while_open(&self, act: impl FnOnce()) -> bool {
        let state = self.0.state.lock().unwrap();
        if !state.closed {
            act();
        }
        !state.closed
    }

    pub(super) fn is_closed(&self) -> bool {
        self.0.state.lock().unwrap().closed
    }

    /// Waits until no work is under way, for `at_most`. Returns how much still was then.
    pub(super) fn wait(&self, at_most: Duration) -> usize {
        self.waited(at_most).under_way
    }

    /// `wait`, and closes the door as the wait ends, under the one lock: nothing comes in between. Work that comes in during the
    /// wait is let in and waited for too, within the same `at_most`.
    pub(super) fn wait_then_close(&self, at_most: Duration) -> usize {
        let mut state = self.waited(at_most);
        state.closed = true;
        state.under_way
    }

    fn waited(&self, at_most: Duration) -> MutexGuard<'_, State> {
        let state = self.0.state.lock().unwrap();
        let (state, _) = self
            .0
            .over
            .wait_timeout_while(state, at_most, |state| state.under_way > 0)
            .unwrap_or_else(|e| e.into_inner());
        state
    }

    #[cfg(test)]
    pub(super) fn under_way(&self) -> usize {
        self.0.state.lock().unwrap().under_way
    }
}

/// Work the door let in, under way until this is dropped. It is taken and dropped on the one blocking thread that does the work: the
/// shutdown may be holding up the async ones.
#[must_use]
pub(super) struct Inside(Door);

impl Drop for Inside {
    fn drop(&mut self) {
        self.0.0.state.lock().unwrap().under_way -= 1;
        self.0.0.over.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_that_comes_in_during_the_wait_is_let_in_and_waited_for_before_the_door_closes() {
        let door = Door::default();
        let first = door.enter().unwrap();
        std::thread::scope(|s| {
            let closing = s.spawn(|| door.wait_then_close(Duration::from_secs(60)));
            // However far the wait is: the first is under way, so the door can't have closed.
            let second = door.enter().expect("let in while the first is under way");
            drop(first);
            assert!(!door.is_closed(), "closed with work under way");
            drop(second);
            assert_eq!(closing.join().unwrap(), 0);
        });
        assert!(door.enter().is_none());
    }

    #[test]
    fn a_wait_that_reaches_its_limit_closes_the_door_too() {
        let door = Door::default();
        let _never_over = door.enter();
        assert_eq!(door.wait_then_close(Duration::from_millis(20)), 1);
        assert!(door.enter().is_none());
    }
}
