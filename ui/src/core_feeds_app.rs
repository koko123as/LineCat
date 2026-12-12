//! FlClash rs `CoreManager._openFeeds`: the feeds that last the whole connection.

use crate::bridge::{Bridge, WatchId};
use crate::panics::LockExt;
use crate::state_sync::{self, StateEvent, Write};
use crate::streams_app::Stale;
use crate::{App, CALL};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

const DEBOUNCE: Duration = Duration::from_millis(600);
const WARNINGS_DEBOUNCE: Duration = Duration::from_secs(2);
const RENDER_THROTTLE: Duration = Duration::from_millis(300);
pub(crate) const SEARCH_DEBOUNCE: Duration = Duration::from_millis(150);

/// One key's pending run: Dart's restarted `Timer`, kept by a single worker per key.
pub(crate) struct Debounce {
    deadline: Instant,
    job: Option<Job>,
    worker: bool,
}

type Job = Box<dyn FnOnce(Arc<App>) + Send>;

/// `core.lastWarnings` again once proxy providers have settled.
pub(crate) fn warnings_soon(app: &Arc<App>) {
    debounce(app, "warnings", WARNINGS_DEBOUNCE, |app| {
        app.load_warnings()
    });
}

pub(crate) fn debounce(
    app: &Arc<App>,
    key: &'static str,
    wait: Duration,
    f: impl FnOnce(Arc<App>) + Send + 'static,
) {
    {
        let mut all = app.debounces.locked();
        let slot = all.entry(key).or_insert_with(|| Debounce {
            deadline: Instant::now(),
            job: None,
            worker: false,
        });
        slot.deadline = Instant::now() + wait;
        slot.job = Some(Box::new(f));
        if slot.worker {
            return;
        }
        slot.worker = true;
    }
    let worker = app.clone();
    let spawned = std::thread::Builder::new()
        .name("ui-debounce".into())
        .spawn(move || worker.debounce_worker(key));
    if let Err(e) = spawned {
        if let Some(slot) = app.debounces.locked().get_mut(key) {
            slot.worker = false;
        }
        app.app_log(
            "warning",
            format!("Debounce {key} waits for the next event: {e}"),
        );
    }
}

/// One `config.patch` run, marked done however it ends, panics and early returns included.
pub(crate) struct PatchRun {
    app: Arc<App>,
    token: u64,
    finished: bool,
}

impl PatchRun {
    pub(crate) fn start(app: &Arc<App>) -> Self {
        let token = app.state_sync.locked().patch_started();
        PatchRun {
            app: app.clone(),
            token,
            finished: false,
        }
    }

    pub(crate) fn finish(mut self, seq: Option<u64>, sent: &Value) {
        self.finished = true;
        let keys = match (seq, sent.as_object()) {
            (Some(_), Some(fields)) => fields.keys().cloned().collect(),
            _ => Vec::new(),
        };
        let held = self
            .app
            .state_sync
            .locked()
            .patched(self.token, seq.unwrap_or(0), keys);
        self.app.write_released(held);
    }
}

impl Drop for PatchRun {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let held = self
            .app
            .state_sync
            .locked()
            .patched(self.token, 0, Vec::new());
        if held.is_empty() {
            return;
        }
        let app = self.app.clone();
        let spawned = std::thread::Builder::new()
            .name("ui-task".into())
            .spawn(move || crate::panics::catch(|| app.write_released(held)));
        if spawned.is_err() {
            self.app.state_sync.locked().drain_stopped();
        }
    }
}

impl App {
    fn debounce_worker(self: &Arc<Self>, key: &'static str) {
        loop {
            let job = {
                let mut slots = self.debounces.locked();
                let Some(slot) = slots.get_mut(key) else {
                    return;
                };
                let left = slot.deadline.saturating_duration_since(Instant::now());
                if !left.is_zero() {
                    drop(slots);
                    std::thread::sleep(left);
                    continue;
                }
                match slot.job.take() {
                    Some(job) => job,
                    None => {
                        slot.worker = false;
                        return;
                    }
                }
            };
            if let Err(e) = crate::panics::catch(|| job(self.clone())) {
                self.toast_error(format!("操作失败: {e}"));
            }
        }
    }

    pub(crate) fn update_groups_debounce(self: &Arc<Self>) {
        if self.defer_while_away(Stale::Groups) {
            return;
        }
        debounce(self, "groups", DEBOUNCE, |app| app.refresh_groups());
    }

    pub(crate) fn watch_proxies(self: &Arc<Self>, bridge: &Bridge) -> Result<WatchId, String> {
        let weak = Arc::downgrade(self);
        bridge.watch(
            "proxy.watch",
            json!({}),
            Box::new(move |_| {
                if let Some(app) = weak.upgrade() {
                    app.update_groups_debounce();
                    // Proxy providers load and update after the config: the warnings of
                    // their nodes come then, so they are read again (FlClash 6c5cbda).
                    warnings_soon(&app);
                }
            }),
        )
    }
}

impl App {
    pub(crate) fn publish_groups_soon(self: &Arc<Self>) {
        if self.groups_flush.swap(true, Ordering::SeqCst) {
            return;
        }
        self.spawn(|app| {
            std::thread::sleep(RENDER_THROTTLE);
            app.groups_flush.store(false, Ordering::SeqCst);
            app.publish_groups();
        });
    }

    pub(crate) fn state_event(self: &Arc<Self>, event: &Value) -> bool {
        if event.get("type").and_then(Value::as_str) == Some("delay") {
            let name = event.get("name").and_then(Value::as_str).unwrap_or("");
            let url = event.get("url").and_then(Value::as_str).unwrap_or("");
            let value = event.get("value").and_then(Value::as_i64).unwrap_or(0) as i32;
            if !name.is_empty() {
                self.delays
                    .locked()
                    .insert(crate::proxies::delay_key(url, name), value);
                if !self.defer_while_away(Stale::Delays) {
                    self.publish_groups_soon();
                    self.resort_delays_soon();
                }
            }
            return true;
        }
        let Some(change) = StateEvent::parse(event) else {
            return false;
        };
        let writes = self.state_sync.locked().take(change);
        self.write_state(writes);
        true
    }

    pub(crate) fn events_resynced(self: &Arc<Self>) {
        self.update_groups_debounce();
        self.resync_state();
    }

    /// `_resyncState`: `config.general` as the baseline the events continue from. Before
    /// the first apply the Core has none, and the baseline after that apply follows.
    pub(crate) fn resync_state(self: &Arc<Self>) {
        let Some(generation) = self.state_sync.locked().resync() else {
            return;
        };
        self.spawn(move |app| {
            let Ok(state) = app
                .bridge()
                .and_then(|b| b.call("config.general", json!({}), CALL))
            else {
                return;
            };
            let writes = app.state_sync.locked().settle(generation, &state);
            app.write_state(writes);
        });
    }

    /// Writes what a patch let go, then what came meanwhile, so older never lands last.
    pub(crate) fn write_released(self: &Arc<Self>, mut writes: Vec<Write>) {
        struct Draining<'a>(&'a App);
        impl Drop for Draining<'_> {
            fn drop(&mut self) {
                if std::thread::panicking() {
                    self.0.state_sync.locked().drain_stopped();
                }
            }
        }
        let _draining = Draining(self);
        while !writes.is_empty() {
            self.write_state(writes);
            writes = self.state_sync.locked().drained();
        }
    }

    pub(crate) fn write_state(self: &Arc<Self>, writes: Vec<Write>) {
        for write in writes {
            match write {
                Write::Selection { group, proxy } => self.adopt_selection(&group, &proxy),
                Write::General(change) => self.adopt_core_general(&change),
            }
        }
    }

    fn adopt_selection(self: &Arc<Self>, group: &str, proxy: &str) {
        let applied = self.state_sync.locked().profile_id();
        let mut store = self.store.locked();
        let Some(id) = applied.or_else(|| store.state.active.clone()) else {
            return;
        };
        let active = store.state.active.as_deref() == Some(id.as_str());
        let Some(p) = store.profile_mut(&id) else {
            return;
        };
        if p.selection.get(group).map_or("", String::as_str) == proxy {
            return;
        }
        if proxy.is_empty() {
            p.selection.remove(group);
        } else {
            p.selection.insert(group.to_string(), proxy.to_string());
        }
        let write = store.save_outside();
        drop(store);
        if let Some(write) = write {
            write.write();
        }
        if active {
            if let Some(params) = self.last_apply.locked().as_mut() {
                if !proxy.is_empty() {
                    params["selection"][group] = proxy.into();
                } else if let Some(m) = params["selection"].as_object_mut() {
                    m.remove(group);
                }
            }
            self.sync_shared_state_soon();
        }
    }

    /// `adoptCoreGeneral`: kept so the next apply does not undo it.
    fn adopt_core_general(self: &Arc<Self>, change: &Value) {
        let (adopted, write) = {
            let mut store = self.store.locked();
            let adopted = state_sync::adopt_general(&mut store.state.settings, change);
            let write = adopted.changed.then(|| store.save_outside()).flatten();
            (adopted, write)
        };
        if let Some(write) = write {
            write.write();
        }
        if let Some(value) = &adopted.refused_port {
            let port = self.store.locked().state.settings.general.mixed_port;
            self.app_log("warning", format!("mixed-port {value} reset to {port}"));
            self.toast(format!("混合端口不能是 {value}，已恢复为 {port}"));
            self.reapply_forced();
        }
        if !adopted.changed {
            return;
        }
        if let Some(params) = self.last_apply.locked().as_mut() {
            for (key, value) in &adopted.overlay {
                params["overlay"][key.as_str()] = value.clone();
            }
        }
        if let Some(mode) = adopted.mode {
            self.show_mode(mode, true);
        }
        self.publish_settings();
    }
}
