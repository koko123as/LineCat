//! The page streams and the ticker, paused on the shell's `pause` and resumed on `resume`;
//! the shell's own Core session (notification traffic) is not touched.

use crate::bridge::{Bridge, WatchId};
use crate::panics::LockExt;
use crate::{App, AppWindow};
use serde_json::{json, Value};
use slint::ComponentHandle;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The traffic stream sends every second; this long without a sample means it stalled.
const TRAFFIC_STALL: Duration = Duration::from_secs(5);

/// A page an event changed in the background, drawn once on coming back.
#[derive(Clone, Copy)]
pub(crate) enum Stale {
    Groups = 1,
    Delays = 2,
    Profiles = 4,
    Packages = 8,
    OnDemand = 16,
    LocalIp = 32,
    Faults = 64,
    Services = 128,
}

static STALE: AtomicU8 = AtomicU8::new(0);

/// Resumes seen, so a `hello` answered before one does not pause after it.
static RESUMES: AtomicU64 = AtomicU64::new(0);

pub(crate) fn resumes() -> u64 {
    RESUMES.load(Ordering::SeqCst)
}

/// The Core's latest-value streams only the pages read: held with the page streams.
static QUIET: Mutex<Vec<WatchId>> = Mutex::new(Vec::new());

thread_local! {
    static TICKER: slint::Timer = slint::Timer::default();
}

/// A tick skipped while the UI was held runs once as the hold lands.
static TICK_HELD: AtomicBool = AtomicBool::new(false);

fn tick(app: &Arc<App>, ui: &AppWindow) {
    app.tick_requests(ui);
    app.tick_ages(ui);
    app.tick_dashboard(ui);
}

pub(crate) fn start_ticker(app: &Arc<App>, ui: &AppWindow) {
    ui.global::<crate::Away>().set_away(false);
    let a = app.clone();
    let w = slint::ComponentHandle::as_weak(ui);
    TICKER.with(|t| {
        t.start(
            slint::TimerMode::Repeated,
            Duration::from_secs(1),
            move || {
                if crate::ui_held() {
                    if !TICK_HELD.swap(true, Ordering::SeqCst) {
                        let app = a.clone();
                        a.ui(move |ui| {
                            TICK_HELD.store(false, Ordering::SeqCst);
                            tick(&app, &ui);
                        });
                    }
                    return;
                }
                if let Some(ui) = w.upgrade() {
                    let _ = crate::panics::catch(|| tick(&a, &ui));
                }
            },
        )
    });
}

impl App {
    pub(crate) fn open_streams(self: &Arc<Self>, bridge: &Bridge) -> Result<(), String> {
        if self.in_background.load(Ordering::SeqCst) {
            return Ok(());
        }
        let (traffic, logs, ids) = self.stream_ids(bridge)?;
        let stale = {
            let mut streams = self.streams.locked();
            *self.traffic_watch.locked() = traffic;
            *self.log_watch.locked() = logs;
            *self.counters_watch.locked() = None;
            self.counters_wanted.store(false, Ordering::SeqCst);
            *self.traffic_at.locked() = traffic.map(|_| Instant::now());
            std::mem::replace(&mut *streams, ids)
        };
        for id in stale {
            bridge.unwatch(id);
        }
        if self.in_background.load(Ordering::SeqCst) {
            for id in self.away_streams() {
                bridge.pause(id);
            }
        }
        Ok(())
    }

    fn watch_traffic(self: &Arc<Self>, bridge: &Bridge) -> Result<WatchId, String> {
        let traffic = Arc::downgrade(self);
        let only_proxy = self
            .store
            .locked()
            .state
            .settings
            .general
            .only_statistics_proxy;
        bridge.watch(
            "traffic.watch",
            json!({"intervalMs": 1000, "onlyProxy": only_proxy, "maxBatchMs": 0}),
            Box::new(move |t| {
                let Some(app) = traffic.upgrade() else { return };
                let get = |k: &str| t.get(k).and_then(Value::as_i64).unwrap_or(0);
                app.on_traffic(get("up"), get("down"), get("totalUp"), get("totalDown"));
            }),
        )
    }

    fn stream_ids(
        self: &Arc<Self>,
        bridge: &Bridge,
    ) -> Result<(Option<WatchId>, Option<WatchId>, Vec<WatchId>), String> {
        let traffic = if self.traffic_wanted() {
            Some(self.watch_traffic(bridge)?)
        } else {
            None
        };
        let mut ids: Vec<WatchId> = traffic.into_iter().collect();
        let logs = if self.store.locked().state.settings.general.open_logs {
            let id = self.watch_logs(bridge)?;
            ids.push(id);
            Some(id)
        } else {
            None
        };
        ids.extend(self.watch_requests(bridge)?);
        ids.extend(self.watch_route(bridge));
        Ok((traffic, logs, ids))
    }

    fn watch_logs(self: &Arc<Self>, bridge: &Bridge) -> Result<WatchId, String> {
        let logs = Arc::downgrade(self);
        bridge.watch(
            "log.watch",
            json!({"level": "debug"}),
            Box::new(move |entry| {
                // The opening snapshot is an empty object, not an entry.
                if entry.get("text").is_none() {
                    return;
                }
                if let Some(app) = logs.upgrade() {
                    app.push_log(&entry);
                    app.announce_error(&entry);
                }
            }),
        )
    }

    /// `_onLog`: a Core error shows as a banner, at most every 3 s.
    fn announce_error(self: &Arc<Self>, entry: &Value) {
        if entry.get("level").and_then(Value::as_str) != Some("error")
            || !self.throttle("core-error", Duration::from_secs(3))
        {
            return;
        }
        let text = entry.get("text").and_then(Value::as_str).unwrap_or("");
        self.toast(text.to_string());
    }

    /// `_syncLogFeed`: the log stream is open only while 日志捕获 is on.
    pub(crate) fn sync_log_feed(self: &Arc<Self>) {
        self.spawn(|app| {
            let Ok(bridge) = app.bridge() else { return };
            let on = app.store.locked().state.settings.general.open_logs;
            let open = app.log_watch.locked().is_some();
            if on == open {
                return;
            }
            if !on {
                let id = {
                    let mut streams = app.streams.locked();
                    let id = app.log_watch.locked().take();
                    streams.retain(|s| Some(*s) != id);
                    id
                };
                if let Some(id) = id {
                    bridge.unwatch(id);
                }
                return;
            }
            let Ok(id) = app.watch_logs(&bridge) else {
                return;
            };
            let kept = {
                let mut streams = app.streams.locked();
                let mut current = app.log_watch.locked();
                let live = !streams.is_empty();
                if live && current.is_none() && !app.in_background.load(Ordering::SeqCst) {
                    *current = Some(id);
                    streams.push(id);
                    true
                } else {
                    false
                }
            };
            if !kept {
                bridge.unwatch(id);
            }
        });
    }

    /// 请求捕获: the connection and DNS streams open while it is on; turned off, they and
    /// the records they left go at once.
    pub(crate) fn sync_request_feed(self: &Arc<Self>) {
        self.spawn(|app| {
            let on = app.requests_on();
            if !on {
                let ids = {
                    let mut streams = app.streams.locked();
                    let ids = std::mem::take(&mut *app.request_watch.locked());
                    streams.retain(|s| !ids.contains(s));
                    ids
                };
                if let Ok(bridge) = app.bridge() {
                    for id in ids {
                        bridge.unwatch(id);
                    }
                }
                app.counters_wanted.store(false, Ordering::SeqCst);
                app.apply_counters_demand();
                app.req.locked().forget_feeds();
                app.publish_stats();
                app.republish();
                return;
            }
            let Ok(bridge) = app.bridge() else { return };
            if !app.request_watch.locked().is_empty() {
                return;
            }
            let Ok(ids) = app.watch_request_feeds(&bridge) else {
                return;
            };
            let kept = {
                let mut streams = app.streams.locked();
                let mut current = app.request_watch.locked();
                let live = !streams.is_empty();
                if live && current.is_empty() && !app.in_background.load(Ordering::SeqCst) {
                    *current = ids.clone();
                    streams.extend(ids.iter().copied());
                    true
                } else {
                    false
                }
            };
            if !kept {
                for id in ids {
                    bridge.unwatch(id);
                }
            }
        });
    }

    /// `SetupAction`'s run-time ticker and `MemoryInfo.poll` off the traffic stream's beat.
    fn tick_dashboard(self: &Arc<Self>, ui: &AppWindow) {
        let started = *self.started_at.locked();
        if let Some(t) = started {
            let secs = (crate::now_ms() - t).max(0) / 1000;
            ui.set_dash_run_time(crate::dashboard::run_time(secs as u64).into());
        }
        if ui.get_tab() != 0 {
            return;
        }
        self.publish_memory();
        let stalled = {
            let mut at = self.traffic_at.locked();
            let stalled = at.is_some_and(|t| t.elapsed() > TRAFFIC_STALL);
            if stalled {
                *at = Some(Instant::now());
            }
            stalled
        };
        if stalled && !self.in_background.load(Ordering::SeqCst) {
            self.spawn(|app| {
                if let Ok(bridge) = app.bridge() {
                    app.reopen_traffic(&bridge);
                }
            });
        }
    }

    /// `_syncTrafficFeed` on `onlyStatisticsProxy`: the open feed is replaced by one that
    /// counts as the setting now says.
    pub(crate) fn resubscribe_traffic(self: &Arc<Self>) {
        self.spawn(|app| {
            if let Ok(bridge) = app.bridge() {
                app.reopen_traffic(&bridge);
            }
        });
    }

    fn reopen_traffic(self: &Arc<Self>, bridge: &Bridge) {
        let Ok(id) = self.watch_traffic(bridge) else {
            return;
        };
        let old = {
            let mut streams = self.streams.locked();
            let mut current = self.traffic_watch.locked();
            if self.in_background.load(Ordering::SeqCst) || current.is_none() {
                None
            } else {
                let old = current.replace(id);
                streams.retain(|s| Some(*s) != old);
                streams.push(id);
                Some(old)
            }
        };
        match old {
            None => bridge.unwatch(id),
            Some(Some(old)) => bridge.unwatch(old),
            Some(None) => {}
        }
    }

    /// `_trafficFeed`: samples only while the service runs, so a stopped one costs nothing.
    fn traffic_wanted(&self) -> bool {
        self.started_at.locked().is_some()
    }

    /// `setTrafficFeed` on a run state change.
    pub(crate) fn sync_traffic_feed(self: &Arc<Self>) {
        self.spawn(|app| {
            let Ok(bridge) = app.bridge() else { return };
            let wanted = app.traffic_wanted();
            if !wanted {
                let old = {
                    let mut streams = app.streams.locked();
                    let old = app.traffic_watch.locked().take();
                    streams.retain(|s| Some(*s) != old);
                    old
                };
                *app.traffic_at.locked() = None;
                if let Some(id) = old {
                    bridge.unwatch(id);
                }
                return;
            }
            if app.traffic_watch.locked().is_some() {
                return;
            }
            let Ok(id) = app.watch_traffic(&bridge) else {
                return;
            };
            let kept = {
                let mut streams = app.streams.locked();
                let mut current = app.traffic_watch.locked();
                let open = !streams.is_empty() && !app.in_background.load(Ordering::SeqCst);
                if open && current.is_none() && app.traffic_wanted() {
                    *current = Some(id);
                    streams.push(id);
                    *app.traffic_at.locked() = Some(Instant::now());
                    true
                } else {
                    false
                }
            };
            if !kept {
                bridge.unwatch(id);
            }
        });
    }

    /// A resume the shell sent while no connection was open, from `hello`'s `foreground`.
    pub(crate) fn sync_foreground(self: &Arc<Self>, hello: &Value) {
        if hello.get("foreground").and_then(Value::as_bool) != Some(true)
            || !self.in_background.swap(false, Ordering::SeqCst)
        {
            return;
        }
        let app = self.clone();
        self.ui(move |ui| start_ticker(&app, &ui));
        self.catch_up();
    }

    /// A pause the shell sent while no connection was open: the streams just opened pause,
    /// unless a resume came after `hello` was asked (`resumes_before`).
    pub(crate) fn pause_if_away(self: &Arc<Self>, hello: &Value, resumes_before: u64) {
        if hello.get("foreground").and_then(Value::as_bool) == Some(false)
            && resumes() == resumes_before
        {
            self.on_pause();
        }
    }

    /// In the background a page skips its redraw and is drawn on coming back.
    pub(crate) fn defer_while_away(&self, stale: Stale) -> bool {
        if !self.in_background.load(Ordering::SeqCst) {
            return false;
        }
        STALE.fetch_or(stale as u8, Ordering::SeqCst);
        true
    }

    fn catch_up(self: &Arc<Self>) {
        let stale = STALE.swap(0, Ordering::SeqCst);
        let has = |s: Stale| stale & s as u8 != 0;
        if has(Stale::Groups) {
            self.update_groups_debounce();
        }
        if has(Stale::Delays) {
            self.resort_delays_soon();
        }
        if has(Stale::Profiles) {
            self.refresh_profiles();
        }
        if has(Stale::Packages) {
            self.packages_changed();
        }
        if has(Stale::OnDemand) {
            self.publish_on_demand();
        }
        if has(Stale::LocalIp) {
            self.publish_local_ip();
        }
        if has(Stale::Faults) {
            self.publish_faults();
        }
        if has(Stale::Services) {
            self.publish_services();
            self.probe_node_ips();
        }
    }

    /// `proxy.watch` and `engine.state`, paused with the page streams.
    pub(crate) fn keep_quiet(&self, bridge: &Bridge, ids: Vec<WatchId>) {
        if self.in_background.load(Ordering::SeqCst) {
            for id in &ids {
                bridge.pause(*id);
            }
        }
        *QUIET.locked() = ids;
    }

    pub(crate) fn on_pause(self: &Arc<Self>) {
        if self.in_background.swap(true, Ordering::SeqCst) {
            return;
        }
        match self.bridge() {
            Ok(bridge) => {
                // The page streams are dropped, not paused: a paused push subscription (the
                // connections, DNS queries, logs and the per-second counters) still has the Core
                // build and queue every event for nobody. The next resume opens them again from
                // fresh snapshots (`open_streams`, as `away_streams` is empty then).
                let away = self.away_streams();
                {
                    let mut streams = self.streams.locked();
                    streams.retain(|id| !away.contains(id));
                    *self.counters_watch.locked() = None;
                    self.counters_wanted.store(false, Ordering::SeqCst);
                    *self.log_watch.locked() = None;
                    *self.traffic_watch.locked() = None;
                }
                for id in away {
                    bridge.unwatch(id);
                }
                for id in QUIET.locked().clone() {
                    bridge.pause(id);
                }
                self.tailnet_away(&bridge, true);
            }
            Err(_) => self.streams.locked().clear(),
        }
        self.ui(|ui| {
            TICKER.with(|t| t.stop());
            // Slint wakes every frame while any animation runs, drawn or not: a spinner left
            // turning would keep the CPU up all night.
            ui.global::<crate::Away>().set_away(true);
        });
        self.drop_hidden_rows();
        self.purge_heap_soon();
    }

    /// What only a hidden page reads goes, so less of it sits in memory (or swap) all
    /// night: each is built again from the records held when its page shows.
    fn drop_hidden_rows(self: &Arc<Self>) {
        self.forget_inspected();
        let logs_hidden = {
            let mut logs = self.logs.locked();
            if !logs.shown {
                logs.stale = true;
            }
            !logs.shown
        };
        self.ui(move |ui| {
            if !ui.get_req_visible() {
                ui.set_req_rows(slint::ModelRc::default());
            }
            if logs_hidden {
                ui.set_logs(slint::ModelRc::default());
            }
            Self::drop_app_icons(&ui);
        });
    }

    fn away_streams(&self) -> Vec<WatchId> {
        let events = *self.events_watch.locked();
        let streams = self.streams.locked();
        streams
            .iter()
            .copied()
            .filter(|id| Some(*id) != events)
            .collect()
    }

    /// A geo update that ended in the background would never clear, as after a resync.
    pub(crate) fn on_foreground(self: &Arc<Self>) {
        RESUMES.fetch_add(1, Ordering::SeqCst);
        if !self.in_background.swap(false, Ordering::SeqCst) {
            return;
        }
        let app = self.clone();
        self.ui(move |ui| {
            start_ticker(&app, &ui);
            app.tick_requests(&ui);
        });
        self.spawn(|app| {
            app.catch_up();
            let Ok(bridge) = app.bridge() else { return };
            app.forget_geo_updates();
            let quiet = QUIET.locked().clone();
            for id in quiet {
                bridge.resume(id);
            }
            app.tailnet_away(&bridge, false);
            let away = app.away_streams();
            if away.is_empty() {
                let _ = app.open_streams(&bridge);
            } else {
                *app.traffic_at.locked() = Some(Instant::now());
                for id in away {
                    bridge.resume(id);
                }
            }
            app.retry_ip_probe();
            app.route_resumed();
        });
    }
}
