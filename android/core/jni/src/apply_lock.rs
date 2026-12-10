//! The agent's `config.apply` lock (`ui/src/flock.rs`), for the native quick start's apply.

use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind};
use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd};
use std::path::Path;
use std::time::{Duration, Instant};

const LOCK_EX: i32 = 2;
const LOCK_NB: i32 = 4;
const LOCK_UN: i32 = 8;
const EWOULDBLOCK: i32 = 11;
/// An apply of the agent's can hold it for minutes; a quick start goes on without it after this.
const WAIT: Duration = Duration::from_secs(30);

unsafe extern "C" {
    fn flock(fd: i32, operation: i32) -> i32;
}

/// `<home>/ui/locks/apply-config.lock` taken: the descriptor that holds it, or -1.
pub fn take(home: &Path) -> i32 {
    let dir = home.join("ui").join("locks");
    let file = std::fs::create_dir_all(&dir).and_then(|_| {
        OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("apply-config.lock"))
    });
    let file = match file {
        Ok(file) => file,
        Err(e) => {
            crate::logcat::warn(&format!("apply lock: {e}"));
            return -1;
        }
    };
    let until = Instant::now() + WAIT;
    loop {
        if unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) } == 0 {
            return file.into_raw_fd();
        }
        let error = Error::last_os_error();
        if error.kind() != ErrorKind::Interrupted && error.raw_os_error() != Some(EWOULDBLOCK) {
            crate::logcat::warn(&format!("apply lock: {error}"));
            return -1;
        }
        if Instant::now() >= until {
            crate::logcat::warn("apply lock: still held, applying without it");
            return -1;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub fn release(fd: i32) {
    if fd < 0 {
        return;
    }
    let file = unsafe { File::from_raw_fd(fd) };
    unsafe { flock(file.as_raw_fd(), LOCK_UN) };
    drop(file);
}
