//! A door that work comes in by, and that the core's shutdown closes and waits at: a terminal's start (`starts`, #764), and a write
//! of a person's text (`save`, `screenshots` and `drafts`, #777). Another core has doors of its own.

use crate::lock::Mutex;
use std::sync::{Arc, Condvar};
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

    /// Waits until no work is under way, for `at_most`. Returns how much still was then.
    pub(super) fn wait(&self, at_most: Duration) -> usize {
        let state = self.0.state.lock().unwrap();
        let (state, _) = self
            .0
            .over
            .wait_timeout_while(state, at_most, |state| state.under_way > 0)
            .unwrap_or_else(|e| e.into_inner());
        state.under_way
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
