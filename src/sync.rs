//! Poison-safe mutex locking helper.
//!
//! `Mutex::lock()` returns `Err` once a thread has panicked while holding the lock. Code that
//! writes `lock().unwrap()` then panics again; code that writes `lock().ok()` / `if let Ok(..)`
//! silently skips work (for example the audio track). In the release build `panic = "abort"`
//! means poisoning cannot normally happen there, but in tests and debug builds it does, and a
//! poisoned lock must not silently drop audio or data. [`lock`] recovers the guard with
//! `into_inner()` and reports the poison to the diagnostic log once per mutex.
use std::sync::{Mutex, MutexGuard};

/// Lock `mutex`, recovering the guard if the mutex was poisoned by a panicking thread.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            eprintln!("trace: report_poison");
            crate::log::report_poison(
                mutex as *const Mutex<T> as usize,
                std::any::type_name::<T>(),
            );
            eprintln!("trace: after report");
            poisoned.into_inner()
        }
    }
}

/// Like [`lock`] but names the protected state in the poison report (e.g. "audio capture state").
pub fn lock_named<'a, T>(mutex: &'a Mutex<T>, what: &str) -> MutexGuard<'a, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            crate::log::report_poison(mutex as *const Mutex<T> as usize, what);
            poisoned.into_inner()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn lock_recovers_from_a_poisoned_mutex() {
        let m = Arc::new(Mutex::new(41u32));
        let m2 = m.clone();
        let _ = std::thread::spawn(move || {
            let _guard = m2.lock().unwrap();
            panic!("poison on purpose");
        })
        .join();
        assert!(
            m.lock().is_err(),
            "mutex should be poisoned after the panicking thread"
        );
        {
            let mut guard = lock(&m);
            *guard += 1;
            assert_eq!(*guard, 42);
        }
        // Subsequent locks recover again (the poison flag remains set on std mutexes).
        assert_eq!(*lock(&m), 42);
    }
}
