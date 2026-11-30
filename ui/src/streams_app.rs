//! The page streams and the ticker, closed on the shell's `pause` and reopened on `resume`;
//! the shell's own Core session (notification traffic) is not touched.

use crate::bridge::{Bridge, WatchId};
use crate::panics::LockExt;
use crate::{App, AppWindow};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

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
        let ids = self.stream_ids(bridge)?;
        let stale = std::mem::replace(&mut *self.streams.locked(), ids);
        for id in stale {
            bridge.unwatch(id);
        }
        if self.in_background.load(Ordering::SeqCst) {
            self.close_streams(bridge);
        }
        Ok(())
    }

    fn close_streams(&self, bridge: &Bridge) {
        let ids = std::mem::take(&mut *self.streams.locked());
        for id in ids {
            bridge.unwatch(id);
        }
    }

    fn stream_ids(self: &Arc<Self>, bridge: &Bridge) -> Result<Vec<WatchId>, String> {
        let traffic = Arc::downgrade(self);
        let mut ids = vec![bridge.watch(
            "traffic.watch",
            json!({"intervalMs": 1000, "onlyProxy": false}),
            Box::new(move |t| {
                let Some(app) = traffic.upgrade() else { return };
                let get = |k: &str| t.get(k).and_then(Value::as_i64).unwrap_or(0);
                app.on_traffic(get("up"), get("down"), get("totalUp"), get("totalDown"));
            }),
        )?];
        let logs = Arc::downgrade(self);
        ids.push(bridge.watch(
            "log.watch",
            json!({"level": "debug"}),
            Box::new(move |entry| {
                // The opening snapshot is an empty object, not an entry.
                if entry.get("text").is_none() {
                    return;
                }
                if let Some(app) = logs.upgrade() {
                    app.push_log(&entry);
                }
            }),
        )?);
        ids.extend(self.watch_requests(bridge)?);
        Ok(ids)
    }

    pub(crate) fn on_pause(self: &Arc<Self>) {
        if self.in_background.swap(true, Ordering::SeqCst) {
            return;
        }
        match self.bridge() {
            Ok(bridge) => self.close_streams(&bridge),
            Err(_) => self.streams.locked().clear(),
        }
        self.ui(|_| TICKER.with(|t| t.stop()));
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
            let _ = app.open_streams(&bridge);
        });
    }
}
