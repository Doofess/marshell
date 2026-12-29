//! Locks for what all terminals share: no panic poisons them (#748).
//!
//! With std's own locks one panic under the registry's lock made every later use of it panic too: each key, mark and new tab of
//! every terminal. Here the next one takes what is there. A change that was cut short can have left one row half done, which its
//! next report puts right; the panic itself is in a log already (`crash.rs`).
//!
//! They answer as std's do, so that one can take the other's place, but never with an error: `unwrap` on one can't panic.

use std::sync::{LockResult, MutexGuard, PoisonError, RwLockReadGuard, RwLockWriteGuard};

#[derive(Default)]
pub struct Mutex<T>(std::sync::Mutex<T>);

impl<T> Mutex<T> {
    pub const fn new(value: T) -> Self {
        Self(std::sync::Mutex::new(value))
    }

    pub fn lock(&self) -> LockResult<MutexGuard<'_, T>> {
        Ok(self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// For the tests that check that a lock isn't held.
    #[cfg(test)]
    pub fn try_lock(&self) -> std::sync::TryLockResult<MutexGuard<'_, T>> {
        self.0.try_lock()
    }
}

#[derive(Default)]
pub struct RwLock<T>(std::sync::RwLock<T>);

impl<T> RwLock<T> {
    pub const fn new(value: T) -> Self {
        Self(std::sync::RwLock::new(value))
    }

    pub fn read(&self) -> LockResult<RwLockReadGuard<'_, T>> {
        Ok(self.0.read().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn write(&self) -> LockResult<RwLockWriteGuard<'_, T>> {
        Ok(self.0.write().unwrap_or_else(PoisonError::into_inner))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_under_a_lock_leaves_it_for_the_next() {
        let (one, two) = (Mutex::new(1), RwLock::new(1));
        std::thread::scope(|s| {
            let under = s.spawn(|| {
                let (mut one, mut two) = (one.lock().unwrap(), two.write().unwrap());
                (*one, *two) = (2, 2);
                panic!("a fault of this test's own");
            });
            assert!(under.join().is_err());
        });
        assert_eq!(*one.lock().unwrap(), 2);
        assert_eq!(*two.read().unwrap(), 2);
        *two.write().unwrap() = 3;
        assert_eq!(*two.read().unwrap(), 3);
    }
}
