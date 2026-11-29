//! The one policy for a lock a panicking thread poisoned: the node takes it all the same, with the
//! value the thread left, since every lock here guards state a panic leaves whole. A change of the
//! policy, such as logging a poisoned lock, is made here. A wait on a `Condvar` hands back a guard
//! these helpers do not take; it keeps `unwrap_or_else(PoisonError::into_inner)` itself.

use std::sync::{Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

/// The guard of `mutex`, poisoned or not.
pub fn lock<T: ?Sized>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The read guard of `lock`, poisoned or not.
pub fn read<T: ?Sized>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(PoisonError::into_inner)
}

/// The write guard of `lock`, poisoned or not.
pub fn write<T: ?Sized>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::{lock, read, write};
    use std::sync::{Mutex, RwLock};
    use std::thread;

    // The design revision of 2026-11-28, ticket 01: a poisoned lock is still taken, with the value
    // the panicking thread left.
    #[test]
    fn a_poisoned_mutex_hands_back_the_value_the_thread_left() {
        let mutex = Mutex::new(1);
        let poisoned = thread::scope(|s| {
            s.spawn(|| {
                let mut guard = mutex.lock().unwrap();
                *guard = 2;
                panic!("poisons the mutex");
            })
            .join()
        });
        assert!(poisoned.is_err());
        assert!(mutex.is_poisoned());
        assert_eq!(*lock(&mutex), 2);
    }

    #[test]
    fn a_poisoned_rwlock_hands_back_the_value_the_thread_left() {
        let rwlock = RwLock::new(1);
        let poisoned = thread::scope(|s| {
            s.spawn(|| {
                let mut guard = rwlock.write().unwrap();
                *guard = 2;
                panic!("poisons the lock");
            })
            .join()
        });
        assert!(poisoned.is_err());
        assert!(rwlock.is_poisoned());
        assert_eq!(*read(&rwlock), 2);
        *write(&rwlock) = 3;
        assert_eq!(*read(&rwlock), 3);
    }
}
