//! The suspend on the agent's side (`syncSuspend`): it follows the Wi-Fi in use and the run
//! the service reports, parks a run while the Wi-Fi is one the user excluded, and starts it
//! again natively once they leave, with or without a window. While parked, the Core's
//! process keeps a notification of its own (`park.enter`), so the system leaves it running.

use super::Agent;
use crate::on_demand::{self, ParkStep};
use crate::panics::LockExt;
use crate::CALL;
use serde_json::{json, Value};
use std::sync::Arc;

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
        on_demand::set_parked(event["parked"].as_bool() == Some(true));
        event["ev"] = json!("park");
        self.event(event);
    }

    pub(super) fn park_connected(self: &Arc<Self>, hello: &Value) {
        self.park.locked().on_wifi = hello.get("wifi").and_then(Value::as_bool) == Some(true);
        self.update_ssid();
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
        let parked = self.park.locked().start(&excluded);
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
