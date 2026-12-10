//! Freed heap pages back to the system. With the Core in a process of its own (`:core`, the
//! default), a purge here hands back only this library's heap: the window's in the UI's
//! process, the agent's in the Core's. The Core releases its own after an apply (concord's
//! `release_free_memory`), and the agent asks it again 15 s after a background apply
//! (`core.releaseMemory`). The late purge below only still covers the Core when everything runs
//! in one process (`-Psplit-process=false`).

use crate::App;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

const AFTER_APPLY: Duration = Duration::from_secs(3);
const AFTER_OLD_CONNECTIONS: Duration = Duration::from_secs(15);

pub fn purge() {
    #[cfg(target_os = "android")]
    {
        // The libc stub of API 24 and 25 has no `mallopt`, and a direct reference would fail to load there.
        type Mallopt = unsafe extern "C" fn(libc::c_int, libc::c_int) -> libc::c_int;
        const M_PURGE: libc::c_int = -101;
        const M_PURGE_ALL: libc::c_int = -104;
        // SAFETY: `dlsym` is given a NUL-terminated name; `mallopt` takes plain integers.
        unsafe {
            let symbol = libc::dlsym(libc::RTLD_DEFAULT, c"mallopt".as_ptr());
            if symbol.is_null() {
                return;
            }
            let mallopt = std::mem::transmute::<*mut libc::c_void, Mallopt>(symbol);
            if mallopt(M_PURGE_ALL, 0) == 0 {
                mallopt(M_PURGE, 0);
            }
        }
    }
}

/// `profile.inspect` parses the file's bytes alone, so these name its answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InspectKey {
    path: PathBuf,
    len: u64,
    modified: SystemTime,
}

impl InspectKey {
    pub fn of(path: &Path) -> Option<Self> {
        let md = std::fs::metadata(path).ok()?;
        Some(Self {
            path: path.to_path_buf(),
            len: md.len(),
            modified: md.modified().ok()?,
        })
    }
}

impl App {
    pub(crate) fn purge_heap_soon(self: &Arc<Self>) {
        crate::core_feeds_app::debounce(self, "purge-heap", AFTER_APPLY, |_| purge());
        crate::core_feeds_app::debounce(self, "purge-heap-late", AFTER_OLD_CONNECTIONS, |_| {
            purge()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rewritten_file_has_a_new_key() {
        let dir = std::env::temp_dir().join(format!("seasoncat-heap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("profile.yaml");
        std::fs::write(&path, "mode: rule\n").unwrap();
        let first = InspectKey::of(&path).unwrap();
        assert_eq!(InspectKey::of(&path), Some(first.clone()));
        std::fs::write(&path, "mode: global\nproxies: []\n").unwrap();
        assert_ne!(InspectKey::of(&path), Some(first));
        std::fs::remove_file(&path).unwrap();
        assert_eq!(InspectKey::of(&path), None);
        let _ = std::fs::remove_dir(&dir);
    }
}
