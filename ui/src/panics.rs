//! The Core and the VPN service share this process, so a panic that ends it drops the tunnel.

use std::any::Any;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};

pub(crate) trait LockExt<T> {
    fn locked(&self) -> MutexGuard<'_, T>;
}

impl<T> LockExt<T> for Mutex<T> {
    fn locked(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

static CRASH_FILE: OnceLock<PathBuf> = OnceLock::new();

pub fn set_crash_file(path: PathBuf) {
    let _ = CRASH_FILE.set(path);
}

/// A caught panic drops the crash file the hook wrote, which the shell would show on next start.
pub(crate) fn catch<R>(f: impl FnOnce() -> R) -> Result<R, String> {
    catch_unwind(AssertUnwindSafe(f)).map_err(|payload| {
        if let Some(path) = CRASH_FILE.get() {
            let _ = std::fs::remove_file(path);
        }
        message(payload.as_ref())
    })
}

/// `_saving`: holds `flag` while a save runs, cleared on drop even when the save panics, so a
/// second tap meanwhile is ignored.
pub(crate) struct Busy(&'static AtomicBool);

impl Busy {
    pub(crate) fn take(flag: &'static AtomicBool) -> Option<Busy> {
        (!flag.swap(true, Ordering::SeqCst)).then_some(Busy(flag))
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

pub(crate) fn keep_running(mut alive: impl FnMut() -> bool, mut body: impl FnMut()) {
    while catch(&mut body).is_err() && alive() {
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

pub fn message(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "未知错误".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_poisoned_lock_is_still_taken() {
        let m = Mutex::new(1);
        let _ = catch(|| {
            let _g = m.locked();
            panic!("poison");
        });
        assert!(m.is_poisoned());
        *m.locked() += 1;
        assert_eq!(*m.locked(), 2);
    }

    #[test]
    fn a_caught_panic_returns_its_message() {
        assert_eq!(catch(|| panic!("boom")).unwrap_err(), "boom");
        assert_eq!(catch(|| 3).unwrap(), 3);
    }

    #[test]
    fn a_loop_restarts_until_it_returns() {
        let mut runs = 0;
        keep_running(
            || true,
            || {
                runs += 1;
                if runs < 3 {
                    panic!("again");
                }
            },
        );
        assert_eq!(runs, 3);
    }
}
