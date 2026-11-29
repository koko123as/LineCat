//! Files the crash log page and the disconnect recorder of v0.9.5-rs.5 and rs.6 left in the
//! app's files directory (`disconnects/` held `ring.json`, `run.json` and the records).

use std::path::{Path, PathBuf};

const DIRS: &[&str] = &["disconnects"];
const FILES: &[&str] = &["crash-last.txt", "crash-export.txt"];

/// Removes the leftovers, and once with them a `crash.txt` still lying there, which the shell's
/// crash screen otherwise takes on the next start. Returns what it removed.
pub fn remove(files: &Path) -> Vec<PathBuf> {
    let mut removed = Vec::new();
    for name in DIRS {
        let path = files.join(name);
        if path.is_dir() && std::fs::remove_dir_all(&path).is_ok() {
            removed.push(path);
        }
    }
    for name in FILES {
        let path = files.join(name);
        if std::fs::remove_file(&path).is_ok() {
            removed.push(path);
        }
    }
    if !removed.is_empty() {
        let crash = files.join("crash.txt");
        if std::fs::remove_file(&crash).is_ok() {
            removed.push(crash);
        }
    }
    removed
}

pub fn remove_later(files: PathBuf) {
    let _ = std::thread::Builder::new()
        .name("ui-leftovers".into())
        .spawn(move || {
            remove(&files);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("seasoncat-leftovers-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_crash_log_files_go_and_the_rest_stays() {
        let dir = scratch("all");
        std::fs::create_dir_all(dir.join("disconnects")).unwrap();
        for name in [
            "disconnects/ring.json",
            "disconnects/run.json",
            "disconnects/1.json",
        ] {
            std::fs::write(dir.join(name), "{}").unwrap();
        }
        for name in ["crash-last.txt", "crash.txt", "state.json"] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        assert_eq!(remove(&dir).len(), 3);
        assert!(!dir.join("disconnects").exists());
        assert!(!dir.join("crash-last.txt").exists() && !dir.join("crash.txt").exists());
        assert!(dir.join("state.json").exists());
        assert!(remove(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_crash_report_alone_is_left_for_the_crash_screen() {
        let dir = scratch("crash");
        std::fs::write(dir.join("crash.txt"), "native panic").unwrap();
        assert!(remove(&dir).is_empty());
        assert!(dir.join("crash.txt").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
