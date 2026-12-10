//! On-demand rules and the suspend they drive (`suspendProvider`, `syncSuspend`).
//! FlClash: lib/views/config/on_demand.dart.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};

/// A run parked by an excluded SSID, in this library's copy: the agent sets it as it parks,
/// the window as the agent tells it. Downloads go direct while it holds (`findProxy`).
static PARKED: AtomicBool = AtomicBool::new(false);

pub fn parked() -> bool {
    PARKED.load(Ordering::SeqCst)
}

pub fn set_parked(parked: bool) {
    PARKED.store(parked, Ordering::SeqCst);
}

/// What `syncSuspend` asks of the service after a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParkStep {
    Nothing,
    /// Stop the service and hold the run as parked.
    Park,
    /// Start the service again: the Wi-Fi in use is no longer excluded.
    Resume,
}

/// The suspend's state machine, which the agent runs beside the Core: the Wi-Fi in use, the
/// run the service reports, and whether a run the user started is parked.
#[derive(Debug, Default)]
pub struct Park {
    pub on_wifi: bool,
    pub ssid: Option<String>,
    pub ssid_seq: u64,
    pub service: String,
    pub parked: bool,
    pub resuming: bool,
    /// A park read back after the Core's process ended resumes only after a fresh Wi-Fi read.
    pub held: bool,
}

pub const PARK_KEPT_SECS: u64 = 24 * 60 * 60;

pub fn park_kept(at: u64, now: u64) -> bool {
    now >= at && now - at < PARK_KEPT_SECS
}

impl Park {
    pub fn suspended(&self, excluded: &[String]) -> bool {
        suspended(self.ssid.as_deref(), excluded)
    }

    /// `syncSuspend`: a run on an excluded Wi-Fi is parked (also one started again while
    /// parked, from the tile), and leaving it resumes a parked run once.
    pub fn step(&mut self, excluded: &[String]) -> ParkStep {
        let suspend = self.suspended(excluded);
        if suspend && self.service == "STARTED" && !self.resuming {
            self.parked = true;
            ParkStep::Park
        } else if !suspend && self.parked && !self.resuming && !self.held {
            self.resuming = true;
            ParkStep::Resume
        } else {
            ParkStep::Nothing
        }
    }

    /// A start on an excluded Wi-Fi parks at once instead of starting the service.
    pub fn start(&mut self, excluded: &[String]) -> bool {
        let park = self.suspended(excluded);
        if park {
            self.parked = true;
        } else if self.held {
            self.parked = false;
            self.held = false;
        }
        park
    }

    pub fn restore(&mut self) {
        self.parked = true;
        self.held = true;
    }

    pub fn network_read(&mut self) {
        self.held = false;
    }

    /// A stop while parked only lets the park go: true when the service is already stopped.
    pub fn stop(&mut self) -> bool {
        if !self.parked {
            return false;
        }
        self.parked = false;
        self.resuming = false;
        self.held = false;
        self.service != "STARTED"
    }

    /// The resume went out, started or not.
    pub fn resumed(&mut self) {
        self.resuming = false;
        self.parked = false;
        self.held = false;
    }
}

pub const SSID_MAX: usize = 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Permission {
    Granted,
    #[default]
    Denied,
    PermanentlyDenied,
}

impl Permission {
    pub fn decode(value: i64) -> Self {
        match value {
            0 => Permission::Granted,
            2 => Permission::PermanentlyDenied,
            _ => Permission::Denied,
        }
    }

    /// `LocationPermissions.refresh`: a check keeps a permanent denial until the grant.
    pub fn after_check(self, checked: Permission) -> Permission {
        if checked == Permission::Granted || self != Permission::PermanentlyDenied {
            checked
        } else {
            self
        }
    }
}

pub fn suspended(ssid: Option<&str>, excluded: &[String]) -> bool {
    ssid.is_some_and(|s| excluded.iter().any(|e| e == s))
}

/// `_updateSsid`: read only on Wi-Fi once a network is excluded.
pub fn reads_ssid(on_wifi: bool, excluded: &[String]) -> bool {
    on_wifi && !excluded.is_empty()
}

/// The run state the app shows: a run parked by an excluded SSID still reads as started.
pub fn shown_state(service: &str, parked: bool) -> &str {
    if parked {
        "STARTED"
    } else {
        service
    }
}

pub fn ssid_issue(list: &[String], editing: Option<&str>, value: &str) -> Option<String> {
    let value = clip(value);
    if value.is_empty() {
        return Some("SSID不能为空".into());
    }
    if list.iter().any(|s| *s == value) && editing != Some(value.as_str()) {
        return Some("SSID当前已存在".into());
    }
    None
}

pub fn clip(value: &str) -> String {
    value.chars().take(SSID_MAX).collect()
}

/// `_handleAddOrUpdate`: the edited one leaves its place, and the new one goes last.
pub fn put(list: &[String], old: Option<&str>, new: &str) -> Vec<String> {
    let new = clip(new);
    let mut out: Vec<String> = Vec::new();
    for s in list {
        if Some(s.as_str()) != old && *s != new && !out.contains(s) {
            out.push(s.clone());
        }
    }
    out.push(new);
    out
}

pub fn select_all(selected: &BTreeSet<String>, list: &[String]) -> BTreeSet<String> {
    if list.iter().all(|s| selected.contains(s)) {
        BTreeSet::new()
    } else {
        list.iter().cloned().collect()
    }
}

pub fn without(list: &[String], selected: &BTreeSet<String>) -> Vec<String> {
    list.iter()
        .filter(|s| !selected.contains(*s))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn decodes_and_keeps_a_permanent_denial() {
        assert_eq!(Permission::decode(0), Permission::Granted);
        assert_eq!(Permission::decode(1), Permission::Denied);
        assert_eq!(Permission::decode(2), Permission::PermanentlyDenied);
        assert_eq!(Permission::decode(7), Permission::Denied);
        let p = Permission::PermanentlyDenied;
        assert_eq!(p.after_check(Permission::Denied), p);
        assert_eq!(p.after_check(Permission::Granted), Permission::Granted);
        assert_eq!(
            Permission::Granted.after_check(Permission::Denied),
            Permission::Denied
        );
    }

    #[test]
    fn suspends_on_an_excluded_wifi_only() {
        let list = v(&["Home", "Office"]);
        assert!(suspended(Some("Home"), &list));
        assert!(!suspended(Some("Cafe"), &list));
        assert!(!suspended(None, &list));
        assert!(!reads_ssid(true, &[]));
        assert!(!reads_ssid(false, &list));
        assert!(reads_ssid(true, &list));
        assert_eq!(shown_state("STOPPED", true), "STARTED");
        assert_eq!(shown_state("STOPPING", false), "STOPPING");
    }

    #[test]
    fn parks_on_an_excluded_wifi_and_resumes_once_after() {
        let list = v(&["Home"]);
        let mut p = Park {
            service: "STARTED".into(),
            ssid: Some("Cafe".into()),
            ..Default::default()
        };
        assert_eq!(p.step(&list), ParkStep::Nothing);
        p.ssid = Some("Home".into());
        assert_eq!(p.step(&list), ParkStep::Park);
        assert!(p.parked);
        p.service = "STOPPED".into();
        assert_eq!(p.step(&list), ParkStep::Nothing);
        p.ssid = None;
        assert_eq!(p.step(&list), ParkStep::Resume);
        assert_eq!(
            p.step(&list),
            ParkStep::Nothing,
            "a resume under way is not sent twice"
        );
        p.resumed();
        assert!(!p.parked && !p.resuming);
        assert_eq!(p.step(&list), ParkStep::Nothing);
    }

    #[test]
    fn a_restored_park_waits_for_a_fresh_wifi_read() {
        let list = v(&["Home"]);
        let mut p = Park {
            service: "STOPPED".into(),
            ..Default::default()
        };
        p.restore();
        assert_eq!(p.step(&list), ParkStep::Nothing);
        p.ssid = Some("Home".into());
        p.network_read();
        assert_eq!(p.step(&list), ParkStep::Nothing);
        assert!(p.parked);
        p.ssid = Some("Cafe".into());
        assert_eq!(p.step(&list), ParkStep::Resume);
        let mut p = Park::default();
        p.restore();
        assert!(!p.start(&list));
        assert!(!p.parked && !p.held);
        assert!(park_kept(100, 100 + PARK_KEPT_SECS - 1));
        assert!(!park_kept(100, 100 + PARK_KEPT_SECS));
        assert!(!park_kept(100, 99));
    }

    #[test]
    fn a_start_parks_and_a_stop_lets_the_park_go() {
        let list = v(&["Home"]);
        let mut p = Park {
            service: "STOPPED".into(),
            ssid: Some("Home".into()),
            ..Default::default()
        };
        assert!(p.start(&list));
        assert!(p.stop(), "the service is already stopped");
        assert!(!p.stop(), "nothing parked any more");
        p.ssid = Some("Cafe".into());
        assert!(!p.start(&list));
        p.parked = true;
        p.service = "STARTED".into();
        assert!(!p.stop(), "a running service still has to be stopped");
        // Emptying the list resumes a parked run.
        p.parked = true;
        p.service = "STOPPED".into();
        p.ssid = Some("Home".into());
        assert_eq!(p.step(&[]), ParkStep::Resume);
    }

    #[test]
    fn checks_and_puts_ssids() {
        let list = v(&["Home", "Office"]);
        assert_eq!(ssid_issue(&list, None, "").as_deref(), Some("SSID不能为空"));
        assert_eq!(
            ssid_issue(&list, None, "Home").as_deref(),
            Some("SSID当前已存在")
        );
        assert_eq!(ssid_issue(&list, Some("Home"), "Home"), None);
        assert_eq!(put(&list, None, "Cafe"), v(&["Home", "Office", "Cafe"]));
        assert_eq!(put(&list, Some("Home"), "Lab"), v(&["Office", "Lab"]));
        assert_eq!(clip(&"x".repeat(40)).len(), SSID_MAX);
    }

    #[test]
    fn selects_all_then_none_and_deletes() {
        let list = v(&["a", "b"]);
        let one: BTreeSet<String> = ["a".to_string()].into();
        let all = select_all(&one, &list);
        assert_eq!(all.len(), 2);
        assert!(select_all(&all, &list).is_empty());
        assert_eq!(without(&list, &one), v(&["b"]));
    }
}
