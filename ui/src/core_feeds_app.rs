//! FlClash rs `CoreManager._openFeeds`: the feeds that last the whole connection.

use crate::bridge::Bridge;
use crate::panics::LockExt;
use crate::App;
use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const DEBOUNCE: Duration = Duration::from_millis(600);

pub(crate) fn debounce(
    app: &Arc<App>,
    seq: &'static str,
    wait: Duration,
    f: impl FnOnce(Arc<App>) + Send + 'static,
) {
    let counter = app.debounce_seq(seq);
    let mine = counter.fetch_add(1, Ordering::SeqCst) + 1;
    app.spawn(move |app| {
        std::thread::sleep(wait);
        if app.debounce_seq(seq).load(Ordering::SeqCst) == mine {
            f(app);
        }
    });
}

impl App {
    fn debounce_seq(&self, tag: &'static str) -> Arc<AtomicU64> {
        self.debounces
            .locked()
            .entry(tag)
            .or_insert_with(|| Arc::new(AtomicU64::new(0)))
            .clone()
    }

    pub(crate) fn update_groups_debounce(self: &Arc<Self>) {
        debounce(self, "groups", DEBOUNCE, |app| app.refresh_groups());
    }

    pub(crate) fn watch_proxies(self: &Arc<Self>, bridge: &Bridge) -> Result<(), String> {
        let weak = Arc::downgrade(self);
        bridge
            .watch(
                "proxy.watch",
                json!({}),
                Box::new(move |_| {
                    if let Some(app) = weak.upgrade() {
                        app.update_groups_debounce();
                    }
                }),
            )
            .map(|_| ())
    }
}
