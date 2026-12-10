//! The background agent: an [Engine] with no window, started in the Core's process by
//! `libseasoncat_agent.so`. It talks to the Core as one more client of the shell's socket
//! (`hello {"role": "agent"}`), keeps the profiles and resources up to date on its own, and
//! serves the window on `<applicationId>.agent` (see `agent_link`).

#[path = "agent_park.rs"]
mod park;

use crate::agent_link::{self, Clients};
use crate::bridge::{self, Bridge};
use crate::engine::{Applied, Engine, EngineHost};
use crate::mitm::MitmModule;
use crate::on_demand::Park;
use crate::panics::LockExt;
use crate::store::Store;
use crate::{heap, profile, CALL};
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// `_autoUpdateProfilesTask`'s gap between rounds.
const ROUND_GAP: Duration = Duration::from_secs(20 * 60);
/// The ring kept in `ui/agent-log.jsonl`, for a window that was not there to hear.
const LOG_LINES: usize = 500;
/// After a background apply, the Core hands what the old config held back to the system.
const RELEASE_AFTER_APPLY: Duration = Duration::from_secs(15);
/// How long `pause` waits for a download or an apply under way to end.
const PAUSE_SETTLE: Duration = Duration::from_secs(60);
/// A pause the window never lifted lifts by itself.
const PAUSE_LIMIT: Duration = Duration::from_secs(10 * 60);

pub struct Agent {
    engine: Arc<Engine>,
    clients: Arc<Clients>,
    nudge: (Mutex<()>, Condvar),
    log_lines: Mutex<Option<usize>>,
    round_running: AtomicBool,
    park: Mutex<Park>,
    guarded: AtomicBool,
}

/// Clears its flag however the scope ends, a panic included.
struct Cleared<'a>(&'a AtomicBool);

impl Drop for Cleared<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

static STARTED: AtomicBool = AtomicBool::new(false);
/// Each `pause`, so only the newest one's time limit lifts it.
static PAUSES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Starts the agent over the app's files at `home`, once per process: 0 when it runs.
pub fn start(home: PathBuf) -> i32 {
    if STARTED.swap(true, Ordering::SeqCst) {
        return 0;
    }
    let store = Store::open_headless(&home);
    profile::load_host_credential(&store.dir);
    let engine = Engine::new(home.clone(), store);
    engine.only_when_configured.store(true, Ordering::SeqCst);
    let agent = Arc::new(Agent {
        engine: engine.clone(),
        clients: Arc::new(Clients::default()),
        nudge: (Mutex::new(()), Condvar::new()),
        log_lines: Mutex::new(None),
        round_running: AtomicBool::new(false),
        park: Mutex::new(Park {
            service: "OFFLINE".into(),
            ..Default::default()
        }),
        guarded: AtomicBool::new(false),
    });
    engine.set_host(agent.clone());
    agent.restore_park();
    let files = home.to_string_lossy().into_owned();
    let served = agent
        .clients
        .serve(&agent_link::socket_name(&files), agent.clone().handler());
    if let Err(e) = served {
        agent.write_log("error", &format!("agent socket: {e}"));
        STARTED.store(false, Ordering::SeqCst);
        return 3;
    }
    let a = agent.clone();
    let name = bridge::socket_name(&files);
    let _ = std::thread::Builder::new()
        .name("agent-core".into())
        .spawn(move || crate::panics::keep_running(|| true, || a.clone().core_loop(&name)));
    let a = agent.clone();
    let _ = std::thread::Builder::new()
        .name("agent-update".into())
        .spawn(move || crate::panics::keep_running(|| true, || a.clone().update_loop()));
    0
}

impl Agent {
    fn event(&self, event: Value) {
        self.clients.broadcast(&event);
    }

    /// Appends to the ring the window reads when it comes back, trimmed to [LOG_LINES].
    fn write_log(&self, level: &str, text: &str) {
        let path = self.engine.home.join("ui").join("agent-log.jsonl");
        let line = json!({"level": level, "time": crate::now_secs() as i64 * 1000, "text": text});
        let mut count = self.log_lines.locked();
        let lines = count.get_or_insert_with(|| {
            std::fs::read_to_string(&path)
                .map(|t| t.lines().count())
                .unwrap_or(0)
        });
        if *lines >= LOG_LINES {
            let kept: Vec<String> = std::fs::read_to_string(&path)
                .unwrap_or_default()
                .lines()
                .rev()
                .take(LOG_LINES / 2)
                .map(str::to_string)
                .collect();
            let text: String = kept.into_iter().rev().map(|l| l + "\n").collect();
            let _ = std::fs::write(&path, text);
            *lines = LOG_LINES / 2;
        }
        let appended = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut f| writeln!(f, "{line}"));
        if appended.is_ok() {
            *lines += 1;
        }
    }

    fn doze(&self, limit: Duration) {
        let (lock, cv) = &self.nudge;
        drop(cv.wait_timeout(lock.locked(), limit));
    }

    fn wake(&self) {
        let (lock, cv) = &self.nudge;
        let _guard = lock.locked();
        cv.notify_all();
    }

    // ------------------------------------------------------------ the Core

    fn core_loop(self: Arc<Self>, name: &str) {
        loop {
            match Bridge::connect(name) {
                Ok(link) => {
                    let set_up = self.setup(&link);
                    if let Err(e) = &set_up {
                        self.write_log("warning", &format!("Core link: {e}"));
                        link.close();
                    }
                    while !link.wait_closed(Duration::from_secs(30)) {}
                    link.close();
                    *self.engine.bridge.locked() = None;
                    self.engine.configured.store(false, Ordering::SeqCst);
                    self.engine.set_service_state("OFFLINE");
                    if set_up.is_err() {
                        std::thread::sleep(Duration::from_secs(1));
                    }
                }
                Err(_) => std::thread::sleep(Duration::from_millis(500)),
            }
        }
    }

    fn setup(self: &Arc<Self>, link: &Bridge) -> Result<(), String> {
        let weak = Arc::downgrade(self);
        link.set_shell_listener(Box::new(move |event| {
            let Some(agent) = weak.upgrade() else { return };
            agent.shell_event(&event);
        }));
        let hello = link.shell("hello", json!({"role": "agent"}), Duration::from_secs(90))?;
        // Before anything here can apply: a note left by a Core that died mid-apply is read
        // first, once per agent (the agent and the Core share their process).
        if !self.guarded.swap(true, Ordering::SeqCst) {
            self.guard_after_restart(&hello, link);
        }
        let home = hello
            .get("home")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .unwrap_or_else(|| self.engine.home.clone());
        *self.engine.core_home.locked() = home.clone();
        let greeting = link.call(
            "core.hello",
            json!({"protocol": {"min": 1, "max": 1}, "client": {"name": "seasoncat-agent", "version": env!("CARGO_PKG_VERSION")}}),
            CALL,
        )?;
        let engine_state = greeting
            .pointer("/engine/state")
            .and_then(Value::as_str)
            .unwrap_or("created")
            .to_string();
        *self.engine.synced_state.locked() = None;
        *self.engine.bridge.locked() = Some(link.clone());
        let configured = engine_state == "configured" || engine_state == "running";
        self.engine.configured.store(configured, Ordering::SeqCst);
        // A quick start or the window may set the Core up after this link opened.
        let weak = Arc::downgrade(self);
        link.watch(
            "engine.state",
            json!({}),
            Box::new(move |status| {
                let Some(agent) = weak.upgrade() else { return };
                let state = status.get("state").and_then(Value::as_str).unwrap_or("");
                let configured = state == "configured" || state == "running";
                agent.engine.configured.store(configured, Ordering::SeqCst);
            }),
        )?;
        if let Some(state) = hello.get("state").and_then(Value::as_str) {
            self.engine.set_service_state(state);
            self.park.locked().service = state.to_string();
        }
        self.after_connect(&hello);
        self.wake();
        Ok(())
    }

    fn shell_event(self: &Arc<Self>, event: &Value) {
        match event.get("ev").and_then(Value::as_str) {
            Some("state") => {
                if let Some(state) = event.get("state").and_then(Value::as_str) {
                    self.engine.set_service_state(state);
                    self.park_service(state);
                }
            }
            Some("network") => self.park_network(event),
            // The paused notification's 停止.
            Some("parkStop") => {
                let _ = self.park_stop();
            }
            _ => {}
        }
    }

    /// What runs once the Core link is up: the suspend reads where it is.
    fn after_connect(self: &Arc<Self>, hello: &Value) {
        self.park_connected(hello);
    }

    fn guard_path(&self) -> PathBuf {
        self.engine.boot_guard_path()
    }

    /// The Core's process died twice in a row applying the same profile: it is deselected,
    /// and the quick start state that would apply it again natively is dropped.
    fn guard_after_restart(self: &Arc<Self>, hello: &Value, link: &Bridge) {
        let exit = hello
            .get("lastCoreExit")
            .and_then(crate::boot_guard::ExitInfo::from_json);
        let Some(id) = crate::core_guard::after_restart(&self.guard_path(), exit.as_ref()) else {
            return;
        };
        let label = {
            let mut store = self.engine.store.locked();
            let label = store
                .state
                .profiles
                .iter()
                .find(|p| p.id == id)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| id.clone());
            if store.state.active.as_deref() == Some(id.as_str()) {
                store.state.active = None;
                store.save();
            }
            label
        };
        let _ = link.shell("app.clearPreferences", json!({}), CALL);
        let text = format!("配置「{label}」连续两次在应用时导致内核进程崩溃，已取消选中");
        self.write_log("error", &text);
        self.event(json!({"ev": "toast", "text": text}));
        self.event(json!({"ev": "profiles", "updating": self.busy_ids()}));
    }

    // ------------------------------------------------------------ updates

    fn update_loop(self: Arc<Self>) {
        loop {
            while self.engine.bridge().is_err() {
                self.doze(Duration::from_secs(30));
            }
            self.keep_park_fresh();
            self.run_round();
            let next = Instant::now() + ROUND_GAP;
            while let Some(left) = next.checked_duration_since(Instant::now()) {
                self.doze(left);
            }
        }
    }

    fn run_round(&self) {
        if self.round_running.swap(true, Ordering::SeqCst) {
            return;
        }
        let _running = Cleared(&self.round_running);
        self.engine.auto_update_round();
        heap::purge();
    }

    /// `pause`: answered once nothing is downloading or applying. A window that went away
    /// without `resume` does not hold it for ever.
    fn pause(self: &Arc<Self>) -> Result<Value, String> {
        self.engine.paused.store(true, Ordering::SeqCst);
        let until = Instant::now() + PAUSE_SETTLE;
        while (self.round_running.load(Ordering::SeqCst)
            || self.engine.resources_running.load(Ordering::SeqCst) > 0
            || !self.engine.busy.locked().is_empty())
            && Instant::now() < until
        {
            std::thread::sleep(Duration::from_millis(100));
        }
        // An apply under way holds this lock to its end.
        drop(self.engine.file_lock("apply", "config"));
        let generation = PAUSES.fetch_add(1, Ordering::SeqCst) + 1;
        let agent = Arc::downgrade(self);
        let _ = std::thread::Builder::new()
            .name("agent-pause".into())
            .spawn(move || {
                std::thread::sleep(PAUSE_LIMIT);
                if let Some(agent) = agent.upgrade() {
                    let latest = PAUSES.load(Ordering::SeqCst) == generation;
                    if latest && agent.engine.paused.load(Ordering::SeqCst) {
                        agent.engine.resume();
                        agent.write_log("warning", "后台服务暂停超时，已继续");
                    }
                }
            });
        self.write_log("info", "后台服务暂停（恢复或清除数据）");
        Ok(json!({}))
    }

    fn busy_ids(&self) -> Vec<String> {
        self.engine.busy.locked().iter().cloned().collect()
    }

    // ------------------------------------------------------------ the window's requests

    fn handler(self: Arc<Self>) -> agent_link::Handler {
        Arc::new(move |op, request| self.request(op, request))
    }

    fn request(self: &Arc<Self>, op: &str, request: &Value) -> Result<Value, String> {
        let text = |k: &str| request.get(k).and_then(Value::as_str).unwrap_or("");
        let force = request.get("force").and_then(Value::as_bool) == Some(true);
        match op {
            "state" => Ok(json!({
                "updating": self.busy_ids(),
                "configured": self.engine.configured.load(Ordering::SeqCst),
                "lastApply": self.engine.last_apply.locked().clone(),
                "park": self.park_json(),
            })),
            "pause" => self.pause(),
            "resume" => {
                self.engine.resume();
                self.write_log("info", "后台服务继续");
                Ok(json!({}))
            }
            // The window cleared the data: this process's copies are gone with it. The Core's
            // process ends (the VPN was stopped first) and comes back over the empty files.
            "exit" => {
                self.engine.paused.store(true, Ordering::SeqCst);
                let _ = std::thread::Builder::new()
                    .name("agent-exit".into())
                    .spawn(|| {
                        std::thread::sleep(Duration::from_millis(200));
                        std::process::exit(0);
                    });
                Ok(json!({}))
            }
            "park.start" => self.park_start(),
            "park.stop" => self.park_stop(),
            // The excluded list or the location permission changed in the window.
            "park.sync" => {
                self.update_ssid();
                Ok(json!({}))
            }
            "update.profile" => self.engine.update_one(text("id")).map(|_| json!({})),
            "update.all" => {
                let failures: Vec<Value> = self
                    .engine
                    .update_all()
                    .into_iter()
                    .map(|(label, e)| json!([label, e]))
                    .collect();
                Ok(json!({"failures": failures}))
            }
            "update.resource" => self.engine.update_resource(text("key")).map(|_| json!({})),
            "update.round" => {
                let a = self.clone();
                std::thread::spawn(move || a.run_round());
                Ok(json!({}))
            }
            "apply" => {
                let applied = if force {
                    self.engine.apply_forced()
                } else {
                    self.engine.apply_active()
                };
                self.engine
                    .hold_if_halted(force, applied)
                    .map(|_| json!({}))
            }
            "replay" => self.engine.replay_active().map(|_| json!({})),
            "applyLater" => {
                if force {
                    self.engine.apply_debounce_forced();
                } else {
                    self.engine.apply_debounce();
                }
                Ok(json!({}))
            }
            "preview" => {
                let link = self.engine.bridge()?;
                let params = self.engine.build_params(&link, text("id"))?;
                let built = link.call("profile.build", params, CALL)?;
                Ok(json!({"text": built.get("text").and_then(Value::as_str).unwrap_or("")}))
            }
            "sync" => {
                self.engine.sync_shared_state_soon();
                Ok(json!({}))
            }
            _ => Err(format!("unknown op {op}")),
        }
    }
}

impl EngineHost for Agent {
    fn toast(&self, text: String) {
        self.event(json!({"ev": "toast", "text": text}));
    }

    fn log(&self, level: &str, text: String) {
        self.write_log(level, &text);
        self.event(json!({"ev": "log", "level": level, "text": text}));
    }

    fn failures(&self, list: Vec<(String, String)>) {
        for (label, e) in &list {
            self.write_log("warning", &format!("{label}: {e}"));
        }
        let list: Vec<Value> = list.into_iter().map(|(l, e)| json!([l, e])).collect();
        self.event(json!({"ev": "failures", "list": list}));
    }

    fn profiles_changed(&self) {
        self.event(json!({"ev": "profiles", "updating": self.busy_ids()}));
    }

    fn profile_updated(&self, id: &str) {
        self.event(json!({"ev": "profileUpdated", "id": id}));
    }

    fn settings_changed(&self) {
        self.event(json!({"ev": "settings"}));
    }

    fn modules_changed(&self) {
        self.event(json!({"ev": "modules"}));
    }

    fn module_consent(&self, module: &MitmModule) {
        self.event(json!({"ev": "moduleConsent", "id": module.id}));
    }

    fn resource_busy(&self, key: &str, busy: bool) {
        self.event(json!({"ev": "resourceBusy", "key": key, "busy": busy}));
    }

    fn apply_started(&self) {
        self.event(json!({"ev": "applyStarted"}));
    }

    fn apply_begins(&self, id: &str) {
        crate::core_guard::begin(&self.guard_path(), id);
    }

    fn apply_ended(&self, ok: Option<&str>) {
        crate::core_guard::end(&self.guard_path());
        self.event(json!({"ev": "applyEnded", "ok": ok}));
    }

    fn applied(&self, outcome: &Applied) {
        let params = self.engine.last_apply.locked().clone();
        self.event(json!({"ev": "applied", "outcome": outcome.to_json(), "params": params}));
        if matches!(outcome, Applied::Full { .. } | Applied::Empty { ok: true }) {
            let engine = self.engine.clone();
            let _ = std::thread::Builder::new()
                .name("agent-release".into())
                .spawn(move || {
                    std::thread::sleep(RELEASE_AFTER_APPLY);
                    heap::purge();
                    if let Ok(link) = engine.bridge() {
                        let _ = link.call("core.releaseMemory", json!({}), CALL);
                    }
                });
        }
    }

    fn shared_state_due(&self) {
        self.event(json!({"ev": "sharedDue"}));
    }
}
