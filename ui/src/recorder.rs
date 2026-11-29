//! Records every disconnect into `files/disconnects` for the crash log page. It lives for the
//! process from the first time the UI starts, on a bridge connection of its own, so it keeps
//! following the run (the shell's `signal` events) and taking the Core's log after the window
//! is gone. The log is kept on disk every few seconds and `run.json` marks the run, so a run
//! whose process is killed is recorded on the next start with the system's exit record.

use crate::bridge::{self, Bridge, WatchId};
use crate::disconnects::{self, Ended, Exit, LogLine, Record, Ring, Signal, Step, Tracker};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const FLUSH: Duration = Duration::from_secs(3);
const CALL: Duration = Duration::from_secs(10);

struct Recorder {
    dir: PathBuf,
    state: Mutex<State>,
}

struct State {
    tracker: Tracker,
    ring: Ring,
    ring_dirty: bool,
    bridge: Option<Bridge>,
    tap: Option<WatchId>,
    /// When the current tap opened; a run's log starts there.
    tapped_at: i64,
    /// The log is still taken until then, for the lines after a disconnect.
    after_until: i64,
    /// Signals that arrived while the shell's list of earlier ones was being read.
    held: Option<Vec<Signal>>,
    /// When the running run's log began, 0 while none was taken.
    run_logs_from: i64,
    foreground: bool,
    /// 后台记录断连日志, as the settings hold it.
    background: bool,
    /// Taking stopped because the switch is off, so the next start of it is marked.
    gap_open: bool,
}

impl Default for State {
    fn default() -> Self {
        State {
            tracker: Tracker::default(),
            ring: Ring::default(),
            ring_dirty: false,
            bridge: None,
            tap: None,
            tapped_at: 0,
            after_until: 0,
            held: None,
            run_logs_from: 0,
            foreground: true,
            background: true,
            gap_open: false,
        }
    }
}

impl State {
    fn mark_gap(&mut self, level: &str) {
        self.ring.push(LogLine {
            time: now_ms(),
            level: level.into(),
            text: String::new(),
        });
        self.ring_dirty = true;
    }
}

fn recorder() -> &'static OnceLock<Arc<Recorder>> {
    static R: OnceLock<Arc<Recorder>> = OnceLock::new();
    &R
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn dir_of(files: &Path) -> PathBuf {
    files.join("disconnects")
}

/// Starts the recorder once per process; later calls, from a recreated window, do nothing.
pub fn start(files: PathBuf) {
    let rec = Arc::new(Recorder {
        dir: dir_of(&files),
        state: Mutex::new(State::default()),
    });
    if recorder().set(rec.clone()).is_err() {
        return;
    }
    let _ = std::fs::create_dir_all(&rec.dir);
    let name = bridge::socket_name(&files.to_string_lossy());
    let _ = std::thread::Builder::new()
        .name("disconnect-recorder".into())
        .spawn(move || rec.run(&name));
}

/// 后台记录断连日志; it takes effect at once, a run going on included.
pub fn set_background(on: bool) {
    if let Some(rec) = recorder().get() {
        rec.state.lock().unwrap().background = on;
        rec.update_tap();
    }
}

/// A stop the UI asked for itself (`app`, `suspend`), marked before it asks.
pub fn mark(cause: &str) {
    if let Some(rec) = recorder().get() {
        rec.state.lock().unwrap().tracker.mark(cause, "", now_ms());
    }
}

impl Recorder {
    fn run(self: Arc<Self>, name: &str) {
        let mut recovered = false;
        loop {
            let Ok(bridge) = Bridge::connect(name) else {
                std::thread::sleep(Duration::from_secs(1));
                continue;
            };
            self.state.lock().unwrap().held = Some(Vec::new());
            let me = Arc::downgrade(&self);
            bridge.set_shell_listener(Box::new(move |event| {
                let Some(rec) = me.upgrade() else { return };
                match event.get("ev").and_then(Value::as_str) {
                    Some("signal") => {
                        if let Some(s) = Signal::parse(&event) {
                            rec.signal(s);
                        }
                    }
                    Some(ev @ ("pause" | "resume")) => {
                        rec.state.lock().unwrap().foreground = ev == "resume";
                        rec.update_tap();
                    }
                    _ => {}
                }
            }));
            self.state.lock().unwrap().bridge = Some(bridge.clone());
            if !recovered {
                recovered = true;
                self.recover(&bridge);
            }
            let earlier = bridge
                .shell("signals", json!({}), CALL)
                .ok()
                .and_then(|r| r.get("signals").and_then(Value::as_array).cloned())
                .unwrap_or_default();
            let held = self.state.lock().unwrap().held.take().unwrap_or_default();
            let mut all: Vec<Signal> = earlier.iter().filter_map(Signal::parse).collect();
            all.extend(held);
            all.sort_by_key(|s| s.seq);
            for s in all {
                self.signal(s);
            }
            while !bridge.is_closed() {
                std::thread::sleep(FLUSH);
                self.flush();
                self.update_tap();
            }
            let mut st = self.state.lock().unwrap();
            st.bridge = None;
            st.tap = None;
        }
    }

    fn signal(self: &Arc<Self>, s: Signal) {
        let step = {
            let mut st = self.state.lock().unwrap();
            if let Some(held) = st.held.as_mut() {
                held.push(s);
                return;
            }
            st.tracker.feed(&s)
        };
        match step {
            Step::Nothing => {}
            Step::Started(run) => {
                self.update_tap();
                let logs_from = {
                    let mut st = self.state.lock().unwrap();
                    st.run_logs_from = if st.tap.is_some() {
                        st.tapped_at.max(run.started_at)
                    } else {
                        0
                    };
                    st.run_logs_from
                };
                let marker = json!({
                    "startedAt": run.started_at,
                    "vpn": run.vpn,
                    "pid": std::process::id(),
                    "logsFrom": logs_from,
                });
                write_atomically(&self.dir.join("run.json"), &marker.to_string());
            }
            Step::Ended(ended) => self.ended(ended),
        }
        self.update_tap();
    }

    /// Written once the lines after the disconnect are in, or at once for a run that ended
    /// before this process's recorder heard of it.
    fn ended(self: &Arc<Self>, ended: Ended) {
        let ready = ended.at + disconnects::AFTER_MS;
        let (logs_from, background_off) = {
            let mut st = self.state.lock().unwrap();
            st.after_until = st.after_until.max(ready);
            st.gap_open = false;
            let from = std::mem::take(&mut st.run_logs_from);
            let from = if from > 0 && from <= ended.at {
                from
            } else {
                0
            };
            (from, !st.foreground && !st.background)
        };
        let rec = self.clone();
        let _ = std::thread::Builder::new()
            .name("disconnect-record".into())
            .spawn(move || {
                let wait = ready - now_ms();
                if wait > 0 {
                    std::thread::sleep(Duration::from_millis(wait as u64));
                }
                let (logs, running) = {
                    let st = rec.state.lock().unwrap();
                    let logs = if logs_from > 0 {
                        st.ring.since(ended.run.started_at)
                    } else {
                        Vec::new()
                    };
                    (logs, st.tracker.running())
                };
                let record = Record {
                    at: ended.at,
                    started_at: ended.run.started_at,
                    cause: ended.cause,
                    detail: ended.detail,
                    vpn: Some(ended.run.vpn),
                    approx: false,
                    logs_from,
                    background_off,
                    exit: None,
                    logs,
                };
                rec.save(&record);
                if !running {
                    let _ = std::fs::remove_file(rec.dir.join("run.json"));
                }
                rec.update_tap();
            });
    }

    fn update_tap(self: &Arc<Self>) {
        let mut st = self.state.lock().unwrap();
        let running = st.tracker.running();
        let wanted = disconnects::capturing(
            running || now_ms() < st.after_until,
            st.foreground,
            st.background,
        );
        if running && !wanted && !st.gap_open {
            st.gap_open = true;
            st.mark_gap(disconnects::GAP_OFF);
        }
        let Some(bridge) = st.bridge.clone() else {
            return;
        };
        match (wanted, st.tap) {
            (true, None) => {
                let me = Arc::downgrade(self);
                let watched = bridge.watch(
                    "log.watch",
                    json!({"level": "debug"}),
                    Box::new(move |entry| {
                        let (Some(rec), Some(line)) = (me.upgrade(), LogLine::parse(&entry)) else {
                            return;
                        };
                        let mut st = rec.state.lock().unwrap();
                        st.ring.push(line);
                        st.ring_dirty = true;
                    }),
                );
                if let Ok(id) = watched {
                    st.tap = Some(id);
                    st.tapped_at = now_ms();
                    if running && st.run_logs_from == 0 {
                        st.run_logs_from = st.tapped_at;
                    }
                    if std::mem::take(&mut st.gap_open) && running {
                        st.mark_gap(disconnects::GAP_ON);
                    }
                }
            }
            (false, Some(id)) => {
                st.tap = None;
                st.tapped_at = 0;
                drop(st);
                bridge.unwatch(id);
            }
            _ => {}
        }
    }

    fn flush(&self) {
        let ring = {
            let mut st = self.state.lock().unwrap();
            if !st.ring_dirty {
                return;
            }
            st.ring_dirty = false;
            st.ring.to_json()
        };
        write_atomically(&self.dir.join("ring.json"), &ring.to_string());
    }

    /// A marker left by another process is a run that process died in.
    fn recover(&self, bridge: &Bridge) {
        let marker_path = self.dir.join("run.json");
        let Some(marker) = read_json(&marker_path) else {
            return;
        };
        let pid = marker.get("pid").and_then(Value::as_u64).unwrap_or(0);
        if pid == u64::from(std::process::id()) {
            return;
        }
        let ring_path = self.dir.join("ring.json");
        let ring = read_json(&ring_path)
            .map(|v| Ring::from_json(&v))
            .unwrap_or_default();
        let exit = bridge
            .shell("app.exitInfo", json!({"pid": pid}), CALL)
            .ok()
            .and_then(|r| r.get("exit").and_then(Exit::parse));
        let fallback = std::fs::metadata(&marker_path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or_else(now_ms);
        self.save(&disconnects::recovered(&marker, &ring, exit, fallback));
        let _ = std::fs::remove_file(&marker_path);
        let _ = std::fs::remove_file(&ring_path);
    }

    fn save(&self, record: &Record) {
        write_atomically(
            &self.dir.join(format!("{}.json", record.at)),
            &record.to_json().to_string(),
        );
        let names: Vec<String> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        for name in disconnects::to_prune(&names) {
            let _ = std::fs::remove_file(self.dir.join(name));
        }
    }
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn write_atomically(path: &Path, text: &str) {
    let temp = path.with_extension("tmp");
    if std::fs::write(&temp, text).is_ok() {
        let _ = std::fs::rename(&temp, path);
    }
}

/// The records on disk, newest first.
pub fn records(files: &Path) -> Vec<Record> {
    let dir = dir_of(files);
    let mut records: Vec<Record> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| disconnects::stamp_of(&e.file_name().to_string_lossy()).is_some())
        .filter_map(|e| read_json(&e.path()))
        .filter_map(|v| Record::parse(&v))
        .collect();
    records.sort_by(|a, b| b.at.cmp(&a.at));
    records.truncate(disconnects::KEEP);
    records
}
