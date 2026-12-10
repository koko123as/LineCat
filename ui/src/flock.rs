//! Advisory locks on files, which hold between the UI and the agent as they do between two
//! threads: `flock` is held by the open file, not the process.

use std::fs::File;
use std::path::Path;

/// Held until dropped.
pub struct FileLock {
    file: File,
}

impl FileLock {
    /// Waits for the lock on `path`, created with its directory if missing.
    pub fn exclusive(path: &Path) -> std::io::Result<FileLock> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)?;
        lock(&file, libc::LOCK_EX)?;
        Ok(FileLock { file })
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = lock(&self.file, libc::LOCK_UN);
    }
}

pub(crate) fn lock(file: &File, op: libc::c_int) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    loop {
        // SAFETY: the descriptor belongs to `file`, which outlives the call.
        if unsafe { libc::flock(file.as_raw_fd(), op) } == 0 {
            return Ok(());
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// A file named for `key` under `dir`, safe as one path component.
pub fn lock_path(dir: &Path, kind: &str, key: &str) -> std::path::PathBuf {
    let safe: String = key
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    dir.join("locks").join(format!("{kind}-{safe}.lock"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    #[test]
    fn a_second_holder_waits_for_the_first() {
        let dir = std::env::temp_dir().join(format!("sc-flock-{}", std::process::id()));
        let path = lock_path(&dir, "test", "a/b");
        assert!(path.ends_with("locks/test-a_b.lock"));
        let first = FileLock::exclusive(&path).unwrap();
        let entered = Arc::new(AtomicBool::new(false));
        let (p, e) = (path.clone(), entered.clone());
        let waiter = std::thread::spawn(move || {
            let _held = FileLock::exclusive(&p).unwrap();
            e.store(true, Ordering::SeqCst);
        });
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!entered.load(Ordering::SeqCst));
        drop(first);
        waiter.join().unwrap();
        assert!(entered.load(Ordering::SeqCst));
        let _ = std::fs::remove_dir_all(dir);
    }
}
