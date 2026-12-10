//! The suspend on the agent's side (`syncSuspend`): it follows the Wi-Fi in use and the run
//! the service reports, parks a run while the Wi-Fi is one the user excluded, and starts it
//! again natively once they leave, with or without a window. While parked, the Core's
//! process keeps a notification of its own (`park.enter`), so the system leaves it running.

use super::Agent;
use crate::on_demand::{self, ParkStep};
use crate::panics::LockExt;
use crate::CALL;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

static SAVED_AT: AtomicU64 = AtomicU64::new(0);

impl Agent {
    fn excluded(&self) -> Vec<String> {
        self.engine
            .store
            .locked()
            .state
            .settings
            .exclude_ssids
            .clone()
    }

    /// What the window lays over the run state it shows.
    pub(super) fn park_json(&self) -> Value {
        let excluded = self.excluded();
        let park = self.park.locked();
        json!({"parked": park.parked, "suspended": park.suspended(&excluded)})
    }

    fn tell_park(&self) {
        let mut event = self.park_json();
        let parked = event["parked"].as_bool() == Some(true);
        on_demand::set_parked(parked);
        self.save_park();
        event["ev"] = json!("park");
        self.event(event);
    }

    fn park_path(&self) -> PathBuf {
        self.engine.home.join("ui").join("park.json")
    }

    /// `ui/park.json` holds while a run is parked, so a Core's process the system ended
    /// comes back paused rather than forgetting the run; its time moves on at most hourly.
    /// Written from the park as it is under its lock, so a write that raced the park being
    /// let go cannot leave the file behind it. A park read back and not yet confirmed by a
    /// Wi-Fi read keeps its old time.
    fn save_park(&self) {
        let park = self.park.locked();
        let path = self.park_path();
        if !park.parked {
            SAVED_AT.store(0, Ordering::SeqCst);
            let _ = std::fs::remove_file(&path);
            return;
        }
        if park.held {
            return;
        }
        let now = crate::now_secs();
        let at = SAVED_AT.load(Ordering::SeqCst);
        if at == 0 || !(at..at + 3600).contains(&now) {
            SAVED_AT.store(now, Ordering::SeqCst);
            let _ = std::fs::write(&path, json!({"at": now}).to_string());
        }
    }

    /// Called every round: a park that still holds moves its saved time on, so the day it is
    /// kept for counts from when this process was last seen holding it, not from when it
    /// began.
    pub(super) fn keep_park_fresh(&self) {
        self.save_park();
    }

    pub(super) fn restore_park(&self) {
        let path = self.park_path();
        let Ok(text) = std::fs::read_to_string(&path) else {
            return;
        };
        let at = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v["at"].as_u64());
        match at {
            Some(at) if on_demand::park_kept(at, crate::now_secs()) => {
                SAVED_AT.store(at, Ordering::SeqCst);
                self.park.locked().restore();
                on_demand::set_parked(true);
                self.write_log("info", "已恢复暂停状态（排除的 Wi-Fi）");
            }
            _ => {
                let _ = std::fs::remove_file(&path);
            }
        }
    }

    pub(super) fn park_connected(self: &Arc<Self>, hello: &Value) {
        let held = {
            let mut park = self.park.locked();
            park.on_wifi = hello.get("wifi").and_then(Value::as_bool) == Some(true);
            park.held
        };
        if held {
            self.hold_restored_park(hello);
        }
        self.update_ssid();
    }

    /// A park read back is let go when the user or an update ended the process.
    fn hold_restored_park(self: &Arc<Self>, hello: &Value) {
        use crate::boot_guard::{ExitInfo, ExitReason};
        let ended_by_user = hello
            .get("lastCoreExit")
            .and_then(ExitInfo::from_json)
            .is_some_and(|e| {
                matches!(
                    e.reason,
                    ExitReason::UserRequested
                        | ExitReason::UserStopped
                        | ExitReason::PackageStateChange
                        | ExitReason::PackageUpdated
                )
            });
        if ended_by_user {
            self.park.locked().resumed();
            self.tell_park();
            return;
        }
        self.in_background("agent-park", |agent| {
            if let Ok(link) = agent.engine.bridge() {
                if let Err(e) = link.shell("park.enter", json!({"stop": false}), CALL) {
                    agent.write_log("warning", &format!("暂停通知：{e}"));
                }
            }
        });
    }

    pub(super) fn park_network(self: &Arc<Self>, event: &Value) {
        self.park.locked().on_wifi = event.get("wifi").and_then(Value::as_bool) == Some(true);
        self.update_ssid();
    }

    pub(super) fn park_service(self: &Arc<Self>, state: &str) {
        self.park.locked().service = state.to_string();
        self.sync_suspend();
    }

    /// `ConnectivityManager._updateSsid`: the newest read wins.
    pub(super) fn update_ssid(self: &Arc<Self>) {
        let excluded = self.excluded();
        let (seq, reads) = {
            let mut park = self.park.locked();
            park.ssid_seq += 1;
            (
                park.ssid_seq,
                on_demand::reads_ssid(park.on_wifi, &excluded),
            )
        };
        if !reads {
            return self.publish_ssid(seq, None);
        }
        let agent = self.clone();
        let _ = std::thread::Builder::new()
            .name("agent-ssid".into())
            .spawn(move || {
                let ssid = agent
                    .engine
                    .bridge()
                    .and_then(|b| b.shell("wifi.ssid", json!({}), CALL))
                    .ok()
                    .and_then(|a| a["ssid"].as_str().map(str::to_string));
                agent.publish_ssid(seq, ssid);
            });
    }

    fn publish_ssid(self: &Arc<Self>, seq: u64, ssid: Option<String>) {
        {
            let mut park = self.park.locked();
            if park.ssid_seq != seq {
                return;
            }
            park.ssid = ssid;
            park.network_read();
        }
        self.sync_suspend();
    }

    fn sync_suspend(self: &Arc<Self>) {
        let excluded = self.excluded();
        let step = self.park.locked().step(&excluded);
        self.tell_park();
        match step {
            ParkStep::Nothing => {}
            ParkStep::Park => self.in_background("agent-park", |agent| {
                // The notification first, while the VPN's own still keeps the process up.
                let stopped = agent
                    .engine
                    .bridge()
                    .and_then(|b| b.shell("park.enter", json!({"stop": true}), CALL));
                match stopped {
                    Ok(_) => agent.write_log("info", "排除的 Wi-Fi：已暂停"),
                    Err(e) => {
                        agent.park.locked().parked = false;
                        agent.tell_park();
                        agent.write_log("warning", &format!("暂停失败：{e}"));
                    }
                }
            }),
            ParkStep::Resume => self.in_background("agent-resume", |agent| {
                let resumed = agent
                    .engine
                    .bridge()
                    .and_then(|b| b.shell("park.leave", json!({"resume": true}), CALL));
                agent.park.locked().resumed();
                agent.tell_park();
                match resumed {
                    Ok(_) => agent.write_log("info", "离开排除的 Wi-Fi：已恢复"),
                    Err(e) => agent.write_log("warning", &format!("恢复失败：{e}")),
                }
            }),
        }
    }

    fn in_background(self: &Arc<Self>, name: &str, f: impl FnOnce(Arc<Agent>) + Send + 'static) {
        let agent = self.clone();
        let _ = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let _ = crate::panics::catch(|| f(agent));
            });
    }

    /// `park.start`: true when the start parked instead, its notification put up.
    pub(super) fn park_start(self: &Arc<Self>) -> Result<Value, String> {
        let excluded = self.excluded();
        let (was, parked) = {
            let mut park = self.park.locked();
            (park.parked, park.start(&excluded))
        };
        if was && !parked {
            self.tell_park();
        }
        if parked {
            self.tell_park();
            let link = self.engine.bridge()?;
            if let Err(e) = link.shell("park.enter", json!({"stop": false}), CALL) {
                self.write_log("warning", &format!("暂停通知：{e}"));
            }
        }
        Ok(json!({"parked": parked}))
    }

    /// `park.stop`: a stop while parked lets the park go; `done` when nothing is left to stop.
    pub(super) fn park_stop(self: &Arc<Self>) -> Result<Value, String> {
        let (was, done) = {
            let mut park = self.park.locked();
            let was = park.parked;
            (was, park.stop())
        };
        if was {
            self.tell_park();
            if let Ok(link) = self.engine.bridge() {
                let _ = link.shell("park.leave", json!({"resume": false}), CALL);
            }
        }
        Ok(json!({"parked": was, "done": done}))
    }
}
