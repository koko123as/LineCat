//! The route tracker behind the dashboard's outbound IP and services, see `route_probe`.

use crate::bridge::{Bridge, WatchId};
use crate::panics::LockExt;
use crate::route_probe::{self, Change, Stamp, Verdict};
use crate::App;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

pub(crate) const IP: &str = "\u{0}ip";

#[derive(Default)]
pub(crate) struct RouteProbes {
    pub route: route_probe::Route,
    pub stamps: std::collections::HashMap<String, Stamp>,
    pub failures: route_probe::Failures,
    retries: std::collections::HashMap<String, u64>,
    settle: u64,
    settle_len: Option<Duration>,
    moved: bool,
    dirty: bool,
}

impl App {
    pub(crate) fn watch_route(self: &Arc<Self>, bridge: &Bridge) -> Result<WatchId, String> {
        let app = Arc::downgrade(self);
        bridge.watch(
            "route.watch",
            json!({}),
            Box::new(move |stamp| {
                if let Some(app) = app.upgrade() {
                    app.on_route(&stamp);
                }
            }),
        )
    }

    fn on_route(self: &Arc<Self>, stamp: &Value) {
        let moved = {
            let mut p = self.routes.locked();
            let next = p.route.apply(stamp);
            let change = p.route.change(&next);
            let first = !p.route.synced;
            p.route = next;
            if !matches!(change, Change::Moved | Change::Versioned) {
                return;
            }
            if first {
                p.moved = false;
                return;
            }
            change == Change::Moved
        };
        self.settle_route(moved);
    }

    /// `bumpHostEpoch`: the device switched networks under the same VPN state.
    pub(crate) fn bump_host_epoch(self: &Arc<Self>) {
        let synced = {
            let mut p = self.routes.locked();
            p.route.host_epoch += 1;
            p.route.synced
        };
        if synced {
            self.settle_route(true);
        }
    }

    fn settle_route(self: &Arc<Self>, moved: bool) {
        let delay = if moved {
            route_probe::MOVE_SETTLE
        } else {
            route_probe::SETTLE
        };
        let settle = {
            let mut p = self.routes.locked();
            p.moved |= moved;
            // `_settleWithin`: an open window no longer than this one is not restarted.
            if p.settle_len.is_some_and(|len| len <= delay) {
                return;
            }
            p.settle += 1;
            p.settle_len = Some(delay);
            p.settle
        };
        self.after(delay, move |app| {
            let moved = {
                let mut p = app.routes.locked();
                if p.settle != settle {
                    return;
                }
                p.settle_len = None;
                std::mem::take(&mut p.moved)
            };
            if moved {
                app.reprobe_routed();
            } else {
                app.verify_routes();
            }
        });
    }

    fn after(self: &Arc<Self>, delay: Duration, f: impl FnOnce(Arc<App>) + Send + 'static) {
        self.spawn(move |app| {
            std::thread::sleep(delay);
            f(app);
        });
    }

    /// `_invalidate` for every target: nothing made before a move stands.
    fn reprobe_routed(self: &Arc<Self>) {
        if self.in_background.load(Ordering::SeqCst) {
            self.routes.locked().dirty = true;
            self.clear_outbound_ip();
            return;
        }
        {
            let mut p = self.routes.locked();
            p.stamps.clear();
            p.failures = Default::default();
            p.retries.clear();
        }
        self.probe_ip();
        // A failure waiting for its second attempt and a check still out are asked again.
        let names = self.watched_services();
        self.check_services(names, true);
    }

    /// `_verify`: answers made under an older route version are checked in one
    /// `route.check`; those whose exits moved are asked again.
    fn verify_routes(self: &Arc<Self>) {
        if self.in_background.load(Ordering::SeqCst) {
            self.routes.locked().dirty = true;
            return;
        }
        let (version, stale): (u64, Vec<(String, Stamp)>) = {
            let p = self.routes.locked();
            let failing = p.failures.failing();
            (
                p.route.route_version,
                p.stamps
                    .iter()
                    .filter(|(t, s)| {
                        s.route_version != p.route.route_version || failing.iter().any(|f| f == *t)
                    })
                    .map(|(t, s)| (t.clone(), s.clone()))
                    .collect(),
            )
        };
        if stale.is_empty() {
            return;
        }
        let routes: Vec<Value> = stale
            .iter()
            .map(|(_, s)| route_probe::hits_json(&s.hits))
            .collect();
        let check = self
            .bridge()
            .and_then(|b| b.call("route.check", json!({"routes": routes}), crate::CALL))
            .ok();
        let epoch = check.as_ref().and_then(|c| c.get("epoch")?.as_u64());
        let checked = check
            .as_ref()
            .and_then(|c| c.get("version")?.as_u64())
            .unwrap_or(0);
        let held: Vec<bool> = check
            .as_ref()
            .and_then(|c| c.get("held")?.as_array().cloned())
            .unwrap_or_default()
            .iter()
            .map(|h| h.as_bool() == Some(true))
            .collect();
        let mut again = Vec::new();
        {
            let mut p = self.routes.locked();
            let failing = p.failures.failing();
            for (i, (target, stamp)) in stale.into_iter().enumerate() {
                if p.stamps.get(&target) != Some(&stamp) {
                    continue;
                }
                let ok = !failing.contains(&target)
                    && epoch == Some(stamp.core_epoch)
                    && held.get(i) == Some(&true);
                if ok {
                    if let Some(s) = p.stamps.get_mut(&target) {
                        s.route_version = s.route_version.max(checked).max(version);
                    }
                } else {
                    p.stamps.remove(&target);
                    again.push(target);
                }
            }
        }
        self.reprobe(again);
    }

    fn reprobe(self: &Arc<Self>, targets: Vec<String>) {
        let mut services = Vec::new();
        for t in targets {
            if t == IP {
                self.probe_ip();
            } else {
                services.push(t);
            }
        }
        if !services.is_empty() {
            self.check_services(services, false);
        }
    }

    /// `markPicked`: the user's own switch asks the failing, waiting and outstanding
    /// targets again at once, overtaking any answer still out.
    pub(crate) fn route_picked(self: &Arc<Self>) {
        let mut targets = {
            let mut p = self.routes.locked();
            p.route.picks += 1;
            let mut targets = p.failures.failing();
            targets.extend(p.retries.keys().cloned());
            for t in &targets {
                p.failures.forget(t);
                p.retries.remove(t);
            }
            targets
        };
        {
            let s = self.services.locked();
            targets.extend(s.in_flight.keys().cloned());
            targets.extend(s.loading.iter().cloned());
        }
        targets.sort();
        targets.dedup();
        // The caller asks the outbound IP again itself.
        targets.retain(|t| t != IP);
        if !targets.is_empty() {
            self.check_services(targets, true);
        }
    }

    /// `markResumed`: failed answers are asked again, and everything when the route
    /// moved while in the background.
    pub(crate) fn route_resumed(self: &Arc<Self>) {
        let (dirty, failing) = {
            let mut p = self.routes.locked();
            (std::mem::take(&mut p.dirty), p.failures.failing())
        };
        if dirty {
            self.reprobe_routed();
            return;
        }
        if failing.iter().any(|t| t == IP) {
            self.probe_ip();
        }
        let failing: Vec<String> = failing.into_iter().filter(|t| t != IP).collect();
        self.resume_services(&failing);
    }

    /// Records the route an answer was made under and decides whether it shows.
    pub(crate) fn route_answer(
        self: &Arc<Self>,
        target: &str,
        answer: &Value,
        hits_key: &str,
        failed: bool,
        timed_out: bool,
    ) -> Verdict {
        let recheck = target != IP;
        let (verdict, run) = {
            let mut p = self.routes.locked();
            let stamp = p.route.stamp_of(answer, hits_key);
            p.stamps.insert(target.to_string(), stamp.clone());
            let verdict = p
                .failures
                .answer(target, failed, &stamp, timed_out, recheck);
            let run = verdict.retry.map(|_| {
                let n = p.retries.get(target).copied().unwrap_or(0) + 1;
                p.retries.insert(target.to_string(), n);
                n
            });
            if run.is_none() {
                p.retries.remove(target);
            }
            (verdict, run)
        };
        if let (Some(delay), Some(run)) = (verdict.retry, run) {
            let target = target.to_string();
            self.after(delay, move |app| app.route_retry(&target, run));
        }
        verdict
    }

    /// `_retry`: a newer run or a route move took the target over. In the background a
    /// service waits as due; one already out settles on its own.
    fn route_retry(self: &Arc<Self>, target: &str, run: u64) {
        if self.routes.locked().retries.get(target) != Some(&run) {
            return;
        }
        if target == IP {
            if !self.in_background.load(Ordering::SeqCst) {
                self.probe_ip();
            }
            return;
        }
        self.check_services(vec![target.to_string()], false);
    }
}
