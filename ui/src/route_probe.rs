//! FlClash rs `RouteTracker` and `RoutedProbe` (lib/providers/route_state.dart,
//! routed_probe.dart), cut to what the dashboard's outbound IP and services need: an answer
//! carries the route it was made under, a move of the route asks again, a route version
//! bump asks `route.check` which answers still hold, and a failure shows once a second one
//! through the same exits agrees.

use serde_json::Value;
use std::collections::HashMap;
use std::time::Duration;

pub const SETTLE: Duration = Duration::from_millis(1500);
pub const MOVE_SETTLE: Duration = Duration::from_millis(300);
pub const THROTTLE: Duration = Duration::from_secs(5);
pub const CONFIRM: Duration = Duration::from_secs(1);
pub const RECHECK: [Duration; 3] = [
    Duration::from_secs(60),
    Duration::from_secs(120),
    Duration::from_secs(300),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hit {
    pub host: String,
    /// `RouteHitDto.proxy`: the outbound the probe named, which `route.check` resolves from.
    pub proxy: String,
    pub exit: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub core_epoch: u64,
    pub route_version: u64,
    pub host_epoch: u64,
    pub proxied: bool,
    pub hits: Vec<Hit>,
}

impl Stamp {
    /// Left without a proxy, so a network switch moves it; a proxied exit stays put.
    pub fn direct(&self) -> bool {
        !self.proxied || self.hits.is_empty() || self.hits.iter().any(|h| h.exit == "DIRECT")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Route {
    pub core_epoch: u64,
    pub route_version: u64,
    pub host_epoch: u64,
    pub proxied: bool,
    pub synced: bool,
    pub picks: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Change {
    None,
    Moved,
    Picked,
    Versioned,
}

impl Route {
    pub fn has_moved_since(&self, s: &Stamp) -> bool {
        s.core_epoch != self.core_epoch
            || s.host_epoch != self.host_epoch
            || s.proxied != self.proxied
    }

    /// `applySnapshot`: the first stamp after a sync loss counts as a move.
    pub fn apply(&self, stamp: &Value) -> Route {
        let n = |k: &str| stamp.get(k).and_then(Value::as_u64).unwrap_or(0);
        Route {
            core_epoch: n("epoch"),
            route_version: n("version"),
            proxied: stamp.get("running").and_then(Value::as_bool) == Some(true),
            host_epoch: self.host_epoch + u64::from(!self.synced),
            synced: true,
            picks: self.picks,
        }
    }

    pub fn change(&self, next: &Route) -> Change {
        if next.core_epoch != self.core_epoch
            || next.host_epoch != self.host_epoch
            || next.proxied != self.proxied
        {
            Change::Moved
        } else if next.picks != self.picks {
            Change::Picked
        } else if next.route_version != self.route_version {
            Change::Versioned
        } else {
            Change::None
        }
    }

    /// `_stampOf`: the Core's counters from the answer, the host's from now.
    pub fn stamp_of(&self, answer: &Value, hits_key: &str) -> Stamp {
        let n = |k: &str, d: u64| answer.get(k).and_then(Value::as_u64).unwrap_or(d);
        Stamp {
            core_epoch: n("epoch", self.core_epoch),
            route_version: n("version", self.route_version),
            host_epoch: self.host_epoch,
            proxied: self.proxied,
            hits: hits(answer.get(hits_key)),
        }
    }
}

pub fn hits(v: Option<&Value>) -> Vec<Hit> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|h| Hit {
            host: h.get("host").and_then(Value::as_str).unwrap_or("").into(),
            proxy: h.get("proxy").and_then(Value::as_str).unwrap_or("").into(),
            exit: h.get("exit").and_then(Value::as_str).unwrap_or("").into(),
        })
        .collect()
}

pub fn hits_json(hits: &[Hit]) -> Value {
    hits.iter()
        .map(|h| {
            let mut v = serde_json::json!({"host": h.host, "exit": h.exit});
            if !h.proxy.is_empty() {
                v["proxy"] = h.proxy.clone().into();
            }
            v
        })
        .collect()
}

fn same_exits(previous: &[Hit], hits: &[Hit]) -> bool {
    let exits: HashMap<&str, &str> = previous
        .iter()
        .map(|h| (h.host.as_str(), h.exit.as_str()))
        .collect();
    hits.iter()
        .all(|h| exits.get(h.host.as_str()).is_none_or(|e| *e == h.exit))
}

/// What to do with an answer: show it or hold the last one, and when to ask again.
#[derive(Debug, PartialEq, Eq)]
pub struct Verdict {
    pub show: bool,
    pub retry: Option<Duration>,
}

/// `_show`'s failure steps, per target.
#[derive(Default)]
pub struct Failures(HashMap<String, (Stamp, usize)>);

impl Failures {
    /// Step zero waits a second for confirmation; a shown failure moves on to the
    /// 1, 2 and 5 minute checks when `recheck`.
    pub fn answer(
        &mut self,
        target: &str,
        failed: bool,
        stamp: &Stamp,
        timed_out: bool,
        recheck: bool,
    ) -> Verdict {
        if !failed {
            self.0.remove(target);
            return Verdict {
                show: true,
                retry: None,
            };
        }
        let agrees = self.0.get(target).filter(|(prev, _)| {
            prev.route_version == stamp.route_version && same_exits(&prev.hits, &stamp.hits)
        });
        let show = timed_out || agrees.is_some();
        let step = match agrees {
            Some((_, s)) => (s + 1).min(RECHECK.len()),
            None if show => 1,
            None => 0,
        };
        self.0.insert(target.to_string(), (stamp.clone(), step));
        let retry = match step {
            0 => Some(CONFIRM),
            s if recheck => Some(RECHECK[s - 1]),
            _ => None,
        };
        Verdict { show, retry }
    }

    pub fn forget(&mut self, target: &str) {
        self.0.remove(target);
    }

    pub fn failing(&self) -> Vec<String> {
        self.0.keys().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn stamp(version: u64, exit: &str) -> Stamp {
        Stamp {
            core_epoch: 1,
            route_version: version,
            host_epoch: 1,
            proxied: true,
            hits: vec![Hit {
                host: "a.test".into(),
                proxy: String::new(),
                exit: exit.into(),
            }],
        }
    }

    #[test]
    fn route_changes_are_told_apart() {
        let r = Route::default().apply(&json!({"epoch": 1, "version": 3, "running": true}));
        assert!(r.synced);
        assert_eq!(r.host_epoch, 1);
        assert_eq!(Route::default().change(&r), Change::Moved);
        let v = r.apply(&json!({"epoch": 1, "version": 4, "running": true}));
        assert_eq!(v.host_epoch, 1);
        assert_eq!(r.change(&v), Change::Versioned);
        let p = Route {
            picks: 1,
            ..v.clone()
        };
        assert_eq!(v.change(&p), Change::Picked);
        let stopped = v.apply(&json!({"epoch": 1, "version": 4, "running": false}));
        assert_eq!(v.change(&stopped), Change::Moved);
        assert_eq!(v.change(&v.clone()), Change::None);
        let s = v.stamp_of(
            &json!({"epoch": 1, "hits": [{"host": "h", "exit": "n"}]}),
            "hits",
        );
        assert_eq!(s.route_version, 4);
        assert_eq!(s.hits[0].exit, "n");
        assert!(!v.has_moved_since(&s));
        assert!(stopped.has_moved_since(&s));
    }

    #[test]
    fn a_hit_keeps_its_proxy_and_only_a_direct_exit_follows_the_network() {
        let r = Route::default().apply(&json!({"epoch": 1, "running": true}));
        let s = r.stamp_of(
            &json!({"hits": [{"host": "h", "proxy": "DIRECT", "exit": "DIRECT"}]}),
            "hits",
        );
        assert_eq!(hits_json(&s.hits)[0]["proxy"], "DIRECT");
        assert!(s.direct());
        assert!(!stamp(1, "n").direct());
        assert_eq!(hits_json(&stamp(1, "n").hits)[0].get("proxy"), None);
    }

    #[test]
    fn a_failure_shows_once_confirmed_and_rechecks_later_each_time() {
        let mut f = Failures::default();
        let first = f.answer("x", true, &stamp(1, "n"), false, true);
        assert_eq!(
            first,
            Verdict {
                show: false,
                retry: Some(CONFIRM)
            }
        );
        let v = |f: &mut Failures| f.answer("x", true, &stamp(1, "n"), false, true);
        assert_eq!(v(&mut f).retry, Some(RECHECK[0]));
        assert_eq!(v(&mut f).retry, Some(RECHECK[1]));
        assert_eq!(v(&mut f).retry, Some(RECHECK[2]));
        assert_eq!(v(&mut f).retry, Some(RECHECK[2]));
        assert!(f.answer("x", false, &stamp(1, "n"), false, true).show);
        assert!(f.failing().is_empty());
    }

    #[test]
    fn a_failure_through_other_exits_waits_again() {
        let mut f = Failures::default();
        f.answer("x", true, &stamp(1, "n"), false, true);
        assert!(!f.answer("x", true, &stamp(1, "m"), false, true).show);
        assert!(!f.answer("x", true, &stamp(2, "m"), false, true).show);
        let t = f.answer("y", true, &stamp(1, "n"), true, false);
        assert_eq!(
            t,
            Verdict {
                show: true,
                retry: None
            }
        );
    }
}
