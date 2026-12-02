//! The page streams and the ticker, paused on the shell's `pause` and resumed on `resume`;
//! the shell's own Core session (notification traffic) is not touched.

use crate::bridge::{Bridge, WatchId};
use crate::panics::LockExt;
use crate::{App, AppWindow};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The traffic stream sends every second; this long without a sample means it stalled.
const TRAFFIC_STALL: Duration = Duration::from_secs(5);

thread_local! {
    static TICKER: slint::Timer = slint::Timer::default();
}

pub(crate) fn start_ticker(app: &Arc<App>, ui: &AppWindow) {
    let a = app.clone();
    let w = slint::ComponentHandle::as_weak(ui);
    TICKER.with(|t| {
        t.start(
            slint::TimerMode::Repeated,
            Duration::from_secs(1),
            move || {
                if let Some(ui) = w.upgrade() {
                    let _ = crate::panics::catch(|| {
                        a.tick_requests(&ui);
                        a.tick_ages(&ui);
                        a.tick_dashboard(&ui);
                    });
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

    /// `SetupAction`'s run-time ticker and `MemoryInfo.poll` off the traffic stream's beat.
    fn tick_dashboard(self: &Arc<Self>, ui: &AppWindow) {
        let started = *self.started_at.locked();
        if let Some(t) = started {
            let secs = (crate::requests_app::now_ms() - t).max(0) / 1000;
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
    }

    pub(crate) fn on_pause(self: &Arc<Self>) {
        if self.in_background.swap(true, Ordering::SeqCst) {
            return;
        }
        match self.bridge() {
            Ok(bridge) => {
                for id in self.away_streams() {
                    bridge.pause(id);
                }
            }
            Err(_) => self.streams.locked().clear(),
        }
        self.ui(|_| TICKER.with(|t| t.stop()));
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
        if !self.in_background.swap(false, Ordering::SeqCst) {
            return;
        }
        let app = self.clone();
        self.ui(move |ui| {
            start_ticker(&app, &ui);
            app.tick_requests(&ui);
        });
        self.spawn(|app| {
            let Ok(bridge) = app.bridge() else { return };
            app.forget_geo_updates();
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
