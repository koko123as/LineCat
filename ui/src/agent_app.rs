//! The window's side of the background agent: the line to it and what its events change.

use crate::agent_link::AgentLink;
use crate::engine::Applied;
use crate::panics::LockExt;
use crate::App;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

/// `[[label, error], …]` as the agent lists failed updates.
pub(crate) fn agent_failures(list: &Value) -> Vec<(String, String)> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|pair| {
            let text = |i: usize| pair.get(i).and_then(Value::as_str).map(str::to_string);
            Some((text(0)?, text(1)?))
        })
        .collect()
}

/// How long a window that just connected waits for the agent before it applies itself.
const AGENT_WAIT: Duration = Duration::from_secs(3);

impl App {
    pub(crate) fn agent(&self) -> Option<Arc<AgentLink>> {
        self.agent.locked().clone().filter(|a| !a.is_closed())
    }

    /// The agent, once its line is up: it comes up with the Core, a moment after the shell's.
    pub(crate) fn wait_agent(&self) -> Option<Arc<AgentLink>> {
        let until = std::time::Instant::now() + AGENT_WAIT;
        loop {
            if let Some(agent) = self.agent() {
                return Some(agent);
            }
            if std::time::Instant::now() >= until || !self.alive.load(Ordering::SeqCst) {
                return None;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The agent is the one `config.apply` caller; these stand in for the engine's own. With
    /// no agent to reach (its library failed to load) this window applies itself.
    pub(crate) fn apply_active(self: &Arc<Self>) -> Result<(), String> {
        self.agent_apply("apply", false)
    }

    pub(crate) fn apply_forced(self: &Arc<Self>) -> Result<(), String> {
        self.agent_apply("apply", true)
    }

    pub(crate) fn replay_active(self: &Arc<Self>) -> Result<(), String> {
        self.agent_apply("replay", false)
    }

    pub(crate) fn apply_debounce(self: &Arc<Self>) {
        self.apply_later(false);
    }

    pub(crate) fn apply_debounce_forced(self: &Arc<Self>) {
        self.apply_later(true);
    }

    fn agent_apply(self: &Arc<Self>, op: &str, force: bool) -> Result<(), String> {
        match self.wait_agent() {
            Some(agent) => agent
                .call(op, json!({"force": force}), crate::APPLY + crate::CALL)
                .map(|_| ()),
            None => {
                self.app_log("warning", "agent unreachable, applying from the window");
                match (op, force) {
                    ("replay", _) => self.engine.replay_active(),
                    (_, true) => self.engine.apply_forced(),
                    _ => self.engine.apply_active(),
                }
            }
        }
    }

    fn apply_later(self: &Arc<Self>, force: bool) {
        if self.agent().is_none() && self.engine.is_applier() {
            return if force {
                self.engine.apply_debounce_forced()
            } else {
                self.engine.apply_debounce()
            };
        }
        self.ask_agent_later("applyLater", json!({"force": force}));
    }

    /// A request the agent answers at once and works on after, sent off this thread.
    pub(crate) fn ask_agent_later(self: &Arc<Self>, op: &'static str, args: Value) {
        self.spawn(move |app| match app.wait_agent() {
            Some(agent) => {
                if let Err(e) = agent.call(op, args, crate::CALL) {
                    app.app_log("warning", format!("agent {op}: {e}"));
                }
            }
            None => {
                app.engine.set_applier(true);
                if op == "sync" {
                    app.engine.sync_shared_state_soon();
                } else if args["force"].as_bool() == Some(true) {
                    app.engine.apply_debounce_forced();
                } else {
                    app.engine.apply_debounce();
                }
            }
        });
    }

    /// Runs `f` with the agent paused (no downloads, applies or writes of its own), so it
    /// cannot write a stale copy back over a restore. Unpaused after, unless `f` says the
    /// data is gone (true): then the Core's process is ended to start again over empty files.
    pub(crate) fn with_agent_paused<T>(self: &Arc<Self>, f: impl FnOnce() -> (T, bool)) -> T {
        let agent = self.wait_agent();
        if let Some(agent) = &agent {
            if let Err(e) = agent.call("pause", json!({}), Duration::from_secs(90)) {
                self.app_log("warning", format!("agent pause: {e}"));
            }
        }
        let (out, cleared) = f();
        if let Some(agent) = agent {
            let op = if cleared { "exit" } else { "resume" };
            if let Err(e) = agent.call(op, json!({}), crate::CALL) {
                self.app_log("warning", format!("agent {op}: {e}"));
            }
        }
        out
    }

    /// Keeps a line to the agent, which runs beside the Core and comes back with it.
    pub(crate) fn agent_loop(self: Arc<Self>) {
        let name = crate::agent_link::socket_name(&self.home.to_string_lossy());
        while self.alive.load(Ordering::SeqCst) {
            let weak = Arc::downgrade(&self);
            let connected = AgentLink::connect(
                &name,
                Box::new(move |event| {
                    if let Some(app) = weak.upgrade() {
                        app.on_agent_event(event);
                    }
                }),
            );
            let Ok(link) = connected else {
                std::thread::sleep(Duration::from_millis(300));
                continue;
            };
            *self.agent.locked() = Some(link.clone());
            self.agent_connected(&link);
            while self.alive.load(Ordering::SeqCst) && !link.is_closed() {
                std::thread::sleep(Duration::from_millis(500));
            }
            link.close();
            *self.agent.locked() = None;
            self.agent_disconnected();
        }
    }

    fn agent_connected(self: &Arc<Self>, link: &AgentLink) {
        self.engine.set_applier(false);
        if let Ok(state) = link.call("state", json!({}), crate::CALL) {
            if state["configured"].as_bool() == Some(true) {
                self.configured.store(true, Ordering::SeqCst);
            }
            if !state["lastApply"].is_null() {
                *self.last_apply.locked() = Some(state["lastApply"].clone());
            }
            self.take_updating(&state["updating"]);
            self.refresh_profiles();
            self.took_park(&state["park"]);
        }
        self.show_agent_log();
    }

    fn agent_disconnected(self: &Arc<Self>) {
        self.busy.locked().clear();
        // The park went with the agent; it reads it again when it comes back.
        self.took_park(&json!({}));
        self.refresh_profiles();
    }

    /// The agent's log lines this window has not shown, from its ring file.
    fn show_agent_log(self: &Arc<Self>) {
        let path = self.home.join("ui").join("agent-log.jsonl");
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        let mark = self.agent_log_mark.load(Ordering::SeqCst);
        let mut newest = mark;
        for line in text.lines() {
            let Ok(entry) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let time = entry.get("time").and_then(Value::as_u64).unwrap_or(0);
            if time <= mark {
                continue;
            }
            newest = newest.max(time);
            self.push_log(&agent_line(&entry));
        }
        self.agent_log_mark.fetch_max(newest, Ordering::SeqCst);
    }

    fn take_updating(&self, updating: &Value) {
        let ids = updating
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_string));
        *self.busy.locked() = ids.collect();
    }

    pub(crate) fn on_agent_event(self: &Arc<Self>, event: Value) {
        let text = |k: &str| {
            event
                .get(k)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        match event.get("ev").and_then(Value::as_str).unwrap_or("") {
            "toast" => self.toast(text("text")),
            "log" => {
                let now = crate::now_secs() * 1000;
                self.agent_log_mark.fetch_max(now, Ordering::SeqCst);
                self.push_log(&agent_line(&json!({
                    "level": text("level"),
                    "time": now,
                    "text": text("text"),
                })));
            }
            "failures" => self.show_failures(agent_failures(&event["list"])),
            "profiles" => {
                self.take_updating(&event["updating"]);
                self.refresh_profiles();
            }
            "profileUpdated" => {
                let app = self.clone();
                self.ui(move |ui| {
                    if ui.get_profile_sheet_open() {
                        app.load_profile_detail();
                    }
                });
            }
            "settings" => self.publish_settings(),
            "modules" => {
                self.ui(|ui| ui.set_meta_rev(ui.get_meta_rev() + 1));
                self.publish_mitm_consent();
                self.mitm_publish();
            }
            "moduleConsent" => {
                let id = text("id");
                let module = self
                    .store
                    .locked()
                    .state
                    .settings
                    .mitm_modules
                    .iter()
                    .find(|m| m.id == id)
                    .cloned();
                if let Some(m) = module {
                    self.offer_module(&m);
                }
            }
            "resourceBusy" => {
                let busy = event.get("busy").and_then(Value::as_bool) == Some(true);
                self.mark_resource_busy(&text("key"), busy);
            }
            "applyStarted" => self.state_sync.locked().apply_started(),
            "applyEnded" => {
                let ok = event.get("ok").and_then(Value::as_str).map(str::to_string);
                if self.state_sync.locked().apply_ended(ok) {
                    self.resync_state();
                }
            }
            "applied" => {
                let Some(outcome) = Applied::from_json(&event["outcome"]) else {
                    return;
                };
                self.took_agent_apply(&outcome, &event["params"]);
                self.on_applied(&outcome);
            }
            "sharedDue" => self.check_vpn_restart(),
            "park" => self.took_park(&event),
            _ => {}
        }
    }

    /// What the Core holds after the agent applied, as this window's own apply would leave it.
    fn took_agent_apply(&self, outcome: &Applied, params: &Value) {
        let params = (!params.is_null()).then(|| params.clone());
        match outcome {
            Applied::Empty { ok: false } => *self.last_apply.locked() = None,
            Applied::Rejected => {
                *self.last_apply.locked() = None;
                self.configured.store(true, Ordering::SeqCst);
            }
            _ => {
                *self.last_apply.locked() = params;
                self.configured.store(true, Ordering::SeqCst);
            }
        }
    }
}

fn agent_line(entry: &Value) -> Value {
    let text = entry.get("text").and_then(Value::as_str).unwrap_or("");
    json!({
        "level": entry.get("level").and_then(Value::as_str).unwrap_or("info"),
        "time": entry.get("time").cloned().unwrap_or(json!(0)),
        "text": format!("[AGENT] {text}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_read_as_pairs() {
        let list = json!([["a", "timed out"], ["b"], 3, ["c", "404"]]);
        assert_eq!(
            agent_failures(&list),
            vec![
                ("a".to_string(), "timed out".to_string()),
                ("c".to_string(), "404".to_string())
            ]
        );
    }
}
