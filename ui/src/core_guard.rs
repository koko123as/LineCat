//! The Core's apply guard. The agent is the one `config.apply` caller; before it applies a
//! profile it notes it in `ui/core-boot.json`, and clears the note once the Core answered.
//! A note still there when the agent starts again means the Core's process died mid-apply;
//! after the second such crash in a row on the same profile it is deselected, so a bad
//! config cannot keep taking the Core down again and again (`boot_guard`'s rule, Core side).

use crate::boot_guard::ExitInfo;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Crashes in a row, while applying the same profile, that deselect it.
pub const LIMIT: u32 = 2;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    #[serde(default)]
    pub profile: Option<String>,
    /// `applying` between the call and its answer; `done` otherwise.
    #[serde(default)]
    pub stage: String,
    #[serde(default)]
    pub crashes: u32,
}

pub fn read(path: &Path) -> Record {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn write(path: &Path, record: &Record) {
    let Ok(text) = serde_json::to_vec(record) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, text)
        .and_then(|_| std::fs::rename(&tmp, path))
        .is_err()
    {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Before `config.apply` of `profile`: the crashes counted against it carry over.
pub fn begin(path: &Path, profile: &str) {
    let old = read(path);
    let crashes = if old.profile.as_deref() == Some(profile) {
        old.crashes
    } else {
        0
    };
    write(
        path,
        &Record {
            profile: Some(profile.to_string()),
            stage: "applying".into(),
            crashes,
        },
    );
}

/// The Core answered, whatever it said: the process lived through the apply.
pub fn end(path: &Path) {
    let old = read(path);
    write(
        path,
        &Record {
            profile: old.profile,
            stage: "done".into(),
            crashes: 0,
        },
    );
}

/// At the agent's start, given how the Core's process ended last (None when Android does not
/// say, before 11): the profile to deselect once [LIMIT] crashes in a row hit it mid-apply.
pub fn after_restart(path: &Path, last_exit: Option<&ExitInfo>) -> Option<String> {
    let old = read(path);
    if old.stage != "applying" {
        return None;
    }
    let crashed = last_exit.is_none_or(|e| e.reason.is_crash());
    if !crashed {
        end(path);
        return None;
    }
    let crashes = old.crashes + 1;
    if crashes >= LIMIT {
        write(path, &Record::default());
        return old.profile;
    }
    write(
        path,
        &Record {
            profile: old.profile,
            stage: "crashed".into(),
            crashes,
        },
    );
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boot_guard::ExitReason;

    fn exit(code: i64) -> ExitInfo {
        ExitInfo {
            reason: ExitReason::from_code(code),
            timestamp: 1,
            description: None,
        }
    }

    #[test]
    fn two_crashes_in_a_row_mid_apply_deselect_the_profile() {
        let dir = std::env::temp_dir().join(format!("seasoncat-guard-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("core-boot.json");
        let _ = std::fs::remove_file(&path);
        let native = exit(5);
        // An apply answered leaves nothing to count.
        begin(&path, "a");
        end(&path);
        assert_eq!(after_restart(&path, Some(&native)), None);
        // One crash mid-apply is counted, the second deselects.
        begin(&path, "a");
        assert_eq!(after_restart(&path, Some(&native)), None);
        begin(&path, "a");
        assert_eq!(after_restart(&path, Some(&native)), Some("a".to_string()));
        assert_eq!(read(&path), Record::default());
        // An unknown exit (before Android 11) counts; another profile or a kill that is no crash
        // starts the count over.
        begin(&path, "a");
        assert_eq!(after_restart(&path, None), None);
        begin(&path, "b");
        assert_eq!(after_restart(&path, Some(&native)), None);
        begin(&path, "b");
        assert_eq!(after_restart(&path, Some(&exit(10))), None);
        begin(&path, "b");
        assert_eq!(after_restart(&path, Some(&native)), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
