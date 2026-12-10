//! The Core's lifetime as the UI's one-time work counts it. With the Core in a process of its
//! own, the UI's process is ended and made again far more often than the Core's; what used to
//! run once per UI process (auto run, the update check, the launch guard, dropping an
//! untouched new custom profile) runs once per Core process instead. The Core's side names
//! its lifetime in its hello (`coreSession`); the last one claimed is kept in `ui/session.json`.

use crate::App;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

/// An exit older than this was told by an earlier UI, or is not worth telling now.
const RECENT_MS: i64 = 10 * 60 * 1000;

/// True when `session` is new to `path`, which then holds it. A Core that names no session
/// (an older shell) counts as new each time, as a UI process did.
pub fn claim(path: &Path, session: Option<&str>) -> bool {
    let Some(session) = session.filter(|s| !s.is_empty()) else {
        return true;
    };
    let seen = std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| v.get("coreSession")?.as_str().map(str::to_string));
    if seen.as_deref() == Some(session) {
        return false;
    }
    let tmp = path.with_extension("json.tmp");
    let written = std::fs::write(&tmp, json!({"coreSession": session}).to_string())
        .and_then(|_| std::fs::rename(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    true
}

impl App {
    pub(crate) fn claim_core_session(&self, hello: &Value) -> bool {
        let path = self.home.join("ui").join("session.json");
        claim(&path, hello.get("coreSession").and_then(Value::as_str))
    }

    /// A new Core's process after one that crashed: told once, from the exit Android recorded
    /// (recent ones only) or the Java crash the Core's process wrote down.
    pub(crate) fn report_core_exit(self: &Arc<Self>, hello: &Value) {
        let path = self.home.join("core-crash.txt");
        let java = std::fs::read_to_string(&path).ok();
        if java.is_some() {
            let _ = std::fs::remove_file(&path);
        }
        let exit = hello
            .get("lastCoreExit")
            .and_then(crate::boot_guard::ExitInfo::from_json)
            .filter(|e| e.reason.is_crash())
            .filter(|e| crate::now_secs() as i64 * 1000 - e.timestamp < RECENT_MS);
        if java.is_none() && exit.is_none() {
            return;
        }
        let detail = java
            .as_deref()
            .and_then(|t| t.lines().nth(1).or_else(|| t.lines().next()))
            .map(str::to_string)
            .or_else(|| exit.and_then(|e| e.description))
            .unwrap_or_default();
        let text = if detail.is_empty() {
            "内核进程异常退出，已重新连接".to_string()
        } else {
            format!("内核进程异常退出，已重新连接：{detail}")
        };
        self.app_log("error", &text);
        self.toast(text);
    }

    /// `discard_new_custom`, once per Core's life rather than at every open of the store.
    pub(crate) fn discard_drafts(self: &Arc<Self>) {
        let had = {
            let mut store = self.store.locked();
            let had = store.state.new_custom.is_some();
            store.discard_new_custom();
            had
        };
        if had {
            self.refresh_profiles();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_is_claimed_once_and_a_missing_one_always() {
        let dir = std::env::temp_dir().join(format!("seasoncat-session-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("session.json");
        let _ = std::fs::remove_file(&path);
        assert!(claim(&path, Some("a")));
        assert!(!claim(&path, Some("a")));
        assert!(claim(&path, Some("b")));
        assert!(!claim(&path, Some("b")));
        assert!(claim(&path, None));
        assert!(claim(&path, Some("")));
        assert!(!claim(&path, Some("b")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
