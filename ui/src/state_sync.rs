//! FlClash rs lib/core/state_sync.dart (`CoreStateSync`): orders the Core's `stateChanged`
//! against a `config.general` baseline and the app's own changes by `seq`, and answers
//! what the app writes back.

use serde_json::Value;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Write {
    Selection {
        group: String,
        proxy: String,
    },
    /// `GeneralChange`, or the baseline's general state, as the Core sends it.
    General(Value),
}

/// `ApplyOutcome`: how a `config.apply` ended. A rejected profile, or the empty config
/// applied for one that failed to build, leaves the Core on its built-in fallback.
#[derive(Clone, Debug, PartialEq)]
pub enum ApplyOutcome {
    Applied(String),
    Rejected,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
enum Change {
    Selected { group: String, proxy: String },
    General(Value),
    Other,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StateEvent {
    seq: u64,
    host: bool,
    change: Change,
}

impl StateEvent {
    /// A `stateChanged` core event; None for any other.
    pub fn parse(event: &Value) -> Option<Self> {
        if event.get("type").and_then(Value::as_str) != Some("stateChanged") {
            return None;
        }
        let change = event.get("change")?;
        let text = |k: &str| {
            change
                .get(k)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let change = match change.get("type").and_then(Value::as_str) {
            Some("selected") => Change::Selected {
                group: text("group"),
                proxy: text("proxy"),
            },
            Some("general") => Change::General(change.clone()),
            _ => Change::Other,
        };
        Some(StateEvent {
            seq: event.get("seq").and_then(Value::as_u64)?,
            host: event.get("origin").and_then(Value::as_str) == Some("host"),
            change,
        })
    }
}

#[derive(Default)]
pub struct StateSync {
    seen: Option<u64>,
    generation: u64,
    held: Vec<StateEvent>,
    own_selects: HashMap<String, u64>,
    selecting: HashMap<String, u32>,
    held_picks: HashMap<String, (u64, String)>,
    /// The app's patches by `seq`, with the keys each sent.
    own_patches: Vec<(u64, Vec<String>)>,
    patch_wanted: u64,
    patch_done: u64,
    held_generals: Vec<(u64, Value)>,
    draining: bool,
    applying: u32,
    rejected: bool,
    profile_id: Option<String>,
}

impl StateSync {
    /// Picks reported meanwhile may belong to the config being replaced.
    pub fn applying(&self) -> bool {
        self.applying > 0
    }

    /// True while the Core runs an empty config (rejected or failed profile build).
    #[cfg(test)]
    pub fn rejected(&self) -> bool {
        self.rejected
    }

    /// The profile the Core last applied, which a pick it reports belongs to.
    pub fn profile_id(&self) -> Option<String> {
        self.profile_id.clone()
    }

    pub fn reset(&mut self) {
        self.seen = None;
        self.generation += 1;
        self.held.clear();
        self.own_selects.clear();
        self.selecting.clear();
        self.held_picks.clear();
        self.own_patches.clear();
        self.patch_done = self.patch_wanted;
        self.held_generals.clear();
        self.draining = false;
        self.rejected = false;
        self.profile_id = None;
    }

    /// None while the Core runs its fallback: there is nothing of the user's to adopt.
    pub fn resync(&mut self) -> Option<u64> {
        if self.rejected {
            return None;
        }
        self.seen = None;
        self.held.clear();
        self.held_picks.clear();
        self.held_generals.clear();
        self.generation += 1;
        Some(self.generation)
    }

    /// A pick the app has and the Core lacks is kept: it may name a node of a provider
    /// that has not loaded yet.
    pub fn settle(&mut self, generation: u64, state: &Value) -> Vec<Write> {
        if generation != self.generation {
            return Vec::new();
        }
        let seq = state.get("seq").and_then(Value::as_u64).unwrap_or(0);
        self.seen = Some(seq);
        let mut writes = Vec::new();
        // The Core's built-in fallback: neither its picks nor its general are the user's.
        if state.get("fellBack").and_then(Value::as_bool) == Some(true) {
            self.rejected = true;
            self.profile_id = None;
        } else {
            if !self.applying() {
                if let Some(picks) = state.get("selections").and_then(Value::as_object) {
                    for (group, proxy) in picks {
                        if !self.selecting.contains_key(group)
                            && self.own_selects.get(group).is_none_or(|own| *own <= seq)
                        {
                            writes.push(Write::Selection {
                                group: group.clone(),
                                proxy: proxy.as_str().unwrap_or("").to_string(),
                            });
                        }
                    }
                }
            }
            if self.holding() {
                self.held_generals.push((seq, state.clone()));
            } else if let Some(state) = self.unpatched(seq, state.clone()) {
                writes.push(Write::General(state));
            }
        }
        for event in std::mem::take(&mut self.held) {
            writes.extend(self.take(event));
        }
        writes
    }

    pub fn take(&mut self, event: StateEvent) -> Vec<Write> {
        let Some(seen) = self.seen else {
            self.held.push(event);
            return Vec::new();
        };
        if event.seq <= seen {
            return Vec::new();
        }
        self.seen = Some(event.seq);
        if event.host {
            return Vec::new();
        }
        match event.change {
            Change::Selected { group, proxy } if self.selecting.contains_key(&group) => {
                self.held_picks.insert(group, (event.seq, proxy));
                Vec::new()
            }
            Change::Selected { group, proxy } if self.picks(&group, event.seq) => {
                vec![Write::Selection { group, proxy }]
            }
            // An echo may beat its patch's reply, and what was held goes out first.
            Change::General(change) if self.holding() => {
                self.held_generals.push((event.seq, change));
                Vec::new()
            }
            Change::General(change) => {
                let writes = self.unpatched(event.seq, change).map(Write::General);
                self.prune();
                writes.into_iter().collect()
            }
            _ => Vec::new(),
        }
    }

    fn holding(&self) -> bool {
        self.patch_done < self.patch_wanted || self.draining
    }

    /// An older change keeps the keys later own patches did not send (a mode-only patch).
    fn unpatched(&self, seq: u64, mut change: Value) -> Option<Value> {
        let fields = change.as_object_mut()?;
        for (_, keys) in self.own_patches.iter().filter(|(own, _)| *own >= seq) {
            for key in keys {
                fields.remove(key);
            }
        }
        fields.keys().any(|k| k != "type").then_some(change)
    }

    fn prune(&mut self) {
        if self.held_generals.is_empty() {
            let seen = self.seen;
            self.own_patches
                .retain(|(own, _)| seen.is_none_or(|seen| *own > seen));
        }
    }

    /// The held changes in order; while they are written, newer ones are held behind them.
    fn release(&mut self) -> Vec<Write> {
        self.draining = false;
        if self.patch_done < self.patch_wanted {
            return Vec::new();
        }
        let writes: Vec<Write> = std::mem::take(&mut self.held_generals)
            .into_iter()
            .filter_map(|(seq, change)| self.unpatched(seq, change))
            .map(Write::General)
            .collect();
        self.draining = !writes.is_empty();
        self.prune();
        writes
    }

    pub fn select_started(&mut self, group: &str) {
        *self.selecting.entry(group.to_string()).or_default() += 1;
    }

    fn picks(&self, group: &str, seq: u64) -> bool {
        !self.applying() && self.own_selects.get(group).is_none_or(|own| *own < seq)
    }

    /// Call after the app has put its own record of the pick back on failure; answers a
    /// pick the Core reported while this one was in flight.
    pub fn select_ended(&mut self, group: &str, seq: Option<u64>) -> Vec<Write> {
        let count = self
            .selecting
            .get(group)
            .copied()
            .unwrap_or(1)
            .saturating_sub(1);
        if count > 0 {
            self.selecting.insert(group.to_string(), count);
        } else {
            self.selecting.remove(group);
        }
        if let Some(seq) = seq {
            if self.own_selects.get(group).is_none_or(|own| seq > *own) {
                self.own_selects.insert(group.to_string(), seq);
            }
        }
        if count > 0 {
            return Vec::new();
        }
        match self.held_picks.remove(group) {
            Some((seq, proxy)) if self.picks(group, seq) => vec![Write::Selection {
                group: group.to_string(),
                proxy,
            }],
            _ => Vec::new(),
        }
    }

    pub fn patch_scheduled(&mut self) {
        self.patch_wanted += 1;
    }

    pub fn patch_started(&self) -> u64 {
        self.patch_wanted
    }

    /// `seq` 0 for a failed patch; whoever gets writes back writes them, then `drained`.
    pub fn patched(&mut self, token: u64, seq: u64, keys: Vec<String>) -> Vec<Write> {
        self.patch_done = self.patch_done.max(token);
        if seq > 0 {
            self.own_patches.push((seq, keys));
        }
        if self.draining {
            return Vec::new();
        }
        self.release()
    }

    pub fn drained(&mut self) -> Vec<Write> {
        self.release()
    }

    pub fn drain_stopped(&mut self) {
        self.draining = false;
    }

    pub fn apply_started(&mut self) {
        self.applying += 1;
    }

    /// True when the last apply in flight ended, which calls for a new baseline.
    pub fn apply_ended(&mut self, outcome: ApplyOutcome) -> bool {
        match outcome {
            ApplyOutcome::Applied(id) => {
                self.rejected = false;
                self.profile_id = Some(id);
            }
            ApplyOutcome::Rejected => {
                self.rejected = true;
                self.profile_id = None;
                self.generation += 1;
            }
            ApplyOutcome::Failed => {}
        }
        if self.applying > 0 {
            self.applying -= 1;
            return self.applying == 0;
        }
        false
    }
}

#[derive(Debug, Default)]
pub struct Adopted {
    pub changed: bool,
    /// The new mode, when it changed.
    pub mode: Option<i32>,
    /// The overlay keys the change touched, for the kept `config.apply` params.
    pub overlay: Vec<(String, Value)>,
    /// `refusedPort`: the Core's mixed port as it gave it, when it was no port.
    pub refused_port: Option<String>,
}

/// `adoptCoreGeneral`: IPv6 and TCP concurrency are kept only while their general
/// overrides are on, since otherwise the profile's own value stands.
pub fn adopt_general(settings: &mut crate::store::Settings, change: &Value) -> Adopted {
    let mut out = Adopted::default();
    let put = |out: &mut Adopted, key: &str, value: Value| {
        out.changed = true;
        out.overlay.push((key.to_string(), value));
    };
    let mode = change
        .get("mode")
        .and_then(Value::as_str)
        .and_then(|m| (0..3).find(|i| crate::store::mode_name(*i) == m));
    if let Some(mode) = mode.filter(|m| *m != settings.mode) {
        settings.mode = mode;
        out.mode = Some(mode);
        put(&mut out, "mode", crate::store::mode_name(mode).into());
    }
    let general = &mut settings.general;
    if let Some(level) = change.get("logLevel").and_then(Value::as_str) {
        if crate::logs::LEVELS.contains(&level) && general.log_level != level {
            general.log_level = level.to_string();
            put(&mut out, "log-level", level.into());
        }
    }
    if let Some(allow) = change.get("allowLan").and_then(Value::as_bool) {
        if general.allow_lan != allow {
            general.allow_lan = allow;
            put(&mut out, "allow-lan", allow.into());
        }
    }
    if let Some(raw) = change.get("mixedPort").filter(|v| !v.is_null()) {
        match raw.as_i64().filter(|p| (1..=65535).contains(p)) {
            Some(port) if general.mixed_port != port => {
                general.mixed_port = port;
                put(&mut out, "mixed-port", port.into());
            }
            Some(_) => {}
            None => {
                out.refused_port =
                    Some(raw.as_str().map_or_else(|| raw.to_string(), str::to_string))
            }
        }
    }
    if let Some(mode) = change.get("findProcessMode").and_then(Value::as_str) {
        let always = mode == "always";
        if general.find_process_always != always {
            general.find_process_always = always;
            put(
                &mut out,
                "find-process-mode",
                if always { "always" } else { "strict" }.into(),
            );
        }
    }
    let kept = &mut settings.general_override;
    for (field, key) in [("ipv6", "ipv6"), ("tcpConcurrent", "tcp-concurrent")] {
        let Some(value) = change.get(field).and_then(Value::as_bool) else {
            continue;
        };
        if kept.keys.iter().any(|k| k == key) && kept.model.get(key) != Some(&Value::Bool(value)) {
            kept.model.insert(key.to_string(), value.into());
            put(&mut out, key, value.into());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn picked(seq: u64, origin: &str, group: &str, proxy: &str) -> StateEvent {
        StateEvent::parse(&json!({
            "type": "stateChanged", "seq": seq, "origin": origin,
            "change": {"type": "selected", "group": group, "proxy": proxy},
        }))
        .unwrap()
    }

    fn pick(group: &str, proxy: &str) -> Write {
        Write::Selection {
            group: group.into(),
            proxy: proxy.into(),
        }
    }

    #[test]
    fn events_wait_for_the_baseline_and_older_ones_drop() {
        let mut s = StateSync::default();
        let generation = s.resync().unwrap();
        assert!(s.take(picked(3, "controller", "A", "x")).is_empty());
        assert!(s.take(picked(6, "controller", "A", "y")).is_empty());
        let state = json!({"seq": 4, "selections": {"B": "z"}, "mode": "rule"});
        let writes = s.settle(generation, &state);
        assert_eq!(writes[0], pick("B", "z"));
        assert!(matches!(writes[1], Write::General(_)));
        assert!(writes.contains(&pick("A", "y")));
        assert!(!writes.contains(&pick("A", "x")));
    }

    #[test]
    fn a_core_change_is_kept_in_the_settings() {
        let mut settings = crate::store::Settings::default();
        settings.general_override.keys = vec!["ipv6".into()];
        let change = json!({
            "mode": "global", "logLevel": "debug", "allowLan": true, "mixedPort": 7891,
            "findProcessMode": "always", "ipv6": true, "tcpConcurrent": false,
        });
        let adopted = adopt_general(&mut settings, &change);
        assert_eq!(adopted.mode, Some(1));
        assert_eq!(settings.general.log_level, "debug");
        assert!(settings.general.allow_lan && settings.general.find_process_always);
        assert_eq!(settings.general.mixed_port, 7891);
        assert_eq!(settings.general_override.model["ipv6"], true);
        assert!(!settings
            .general_override
            .model
            .contains_key("tcp-concurrent"));
        assert!(!adopt_general(&mut settings, &change).changed);
        let refused = adopt_general(&mut settings, &json!({"mixedPort": 0}));
        assert!(!refused.changed);
        assert_eq!(refused.refused_port.as_deref(), Some("0"));
        assert_eq!(settings.general.mixed_port, 7891);
        assert_eq!(adopt_general(&mut settings, &change).refused_port, None);
    }

    #[test]
    fn a_fallen_back_core_is_not_adopted_until_an_apply_succeeds() {
        let mut s = StateSync::default();
        let g = s.resync().unwrap();
        assert!(s.take(picked(2, "controller", "A", "x")).is_empty());
        let fallback = json!({
            "seq": 1, "fellBack": true, "mixedPort": 0, "mode": "rule",
            "selections": {"A": "DIRECT"},
        });
        assert_eq!(s.settle(g, &fallback), vec![pick("A", "x")]);
        assert!(s.rejected());
        assert_eq!(s.profile_id(), None);
        assert_eq!(s.resync(), None);
        s.apply_started();
        assert!(s.apply_ended(ApplyOutcome::Rejected));
        assert!(s.rejected());
        assert_eq!(s.resync(), None);
        s.apply_started();
        assert!(s.apply_ended(ApplyOutcome::Failed));
        assert_eq!(s.resync(), None);
        s.apply_started();
        assert!(s.apply_ended(ApplyOutcome::Applied("p".into())));
        assert!(!s.rejected());
        let g = s.resync().unwrap();
        let writes = s.settle(g, &json!({"seq": 3, "mode": "global"}));
        assert!(matches!(writes[..], [Write::General(_)]));
    }

    #[test]
    fn a_stale_baseline_writes_nothing() {
        let mut s = StateSync::default();
        let old = s.resync().unwrap();
        s.resync();
        assert!(s.settle(old, &json!({"seq": 1})).is_empty());
    }

    #[test]
    fn host_changes_and_own_picks_are_not_written_back() {
        let mut s = StateSync::default();
        let g = s.resync().unwrap();
        s.settle(g, &json!({"seq": 1}));
        assert!(s.take(picked(2, "host", "A", "x")).is_empty());
        s.select_started("A");
        assert!(s.take(picked(3, "controller", "A", "y")).is_empty());
        assert!(s.select_ended("A", Some(4)).is_empty());
        assert!(s.take(picked(4, "core", "A", "y")).is_empty());
        assert_eq!(s.take(picked(5, "core", "A", "z")), vec![pick("A", "z")]);
    }

    #[test]
    fn a_pick_reported_during_an_own_select_follows_it() {
        let mut s = StateSync::default();
        let g = s.resync().unwrap();
        s.settle(g, &json!({"seq": 1}));
        s.select_started("A");
        s.take(picked(5, "controller", "A", "y"));
        assert_eq!(s.select_ended("A", Some(3)), vec![pick("A", "y")]);
    }

    #[test]
    fn picks_wait_out_an_apply_and_general_waits_for_own_patches() {
        let mut s = StateSync::default();
        let g = s.resync().unwrap();
        s.settle(g, &json!({"seq": 1}));
        s.apply_started();
        assert!(s.take(picked(2, "controller", "A", "x")).is_empty());
        assert!(s.apply_ended(ApplyOutcome::Applied("p".into())));
        assert_eq!(s.profile_id().as_deref(), Some("p"));
        s.patch_scheduled();
        let token = s.patch_started();
        s.patched(token, 7, vec!["mode".into()]);
        let general = StateEvent::parse(&json!({
            "type": "stateChanged", "seq": 6, "origin": "controller",
            "change": {"type": "general", "mode": "global"},
        }))
        .unwrap();
        assert!(s.take(general).is_empty());
        let later = StateEvent::parse(&json!({
            "type": "stateChanged", "seq": 8, "origin": "controller",
            "change": {"type": "general", "logLevel": "debug"},
        }))
        .unwrap();
        assert_eq!(s.take(later).len(), 1);
    }

    #[test]
    fn a_general_change_during_own_patches_waits_for_the_last() {
        let general = |seq: u64, mode: &str| {
            StateEvent::parse(&json!({
                "type": "stateChanged", "seq": seq, "origin": "controller",
                "change": {"type": "general", "mode": mode},
            }))
            .unwrap()
        };
        let mut s = StateSync::default();
        let g = s.resync().unwrap();
        s.settle(g, &json!({"seq": 1}));
        s.patch_scheduled();
        let first = s.patch_started();
        s.patch_scheduled();
        assert!(s.take(general(2, "global")).is_empty());
        assert!(s.patched(first, 2, vec!["mode".into()]).is_empty());
        let second = s.patch_started();
        assert!(s.patched(second, 3, vec!["mode".into()]).is_empty());
        s.patch_scheduled();
        assert!(s.take(general(5, "direct")).is_empty());
        let third = s.patch_started();
        assert_eq!(s.patched(third, 4, vec!["mode".into()]).len(), 1);
    }

    fn general(seq: u64, mut change: Value) -> StateEvent {
        change["type"] = "general".into();
        StateEvent::parse(&json!({
            "type": "stateChanged", "seq": seq, "origin": "controller", "change": change,
        }))
        .unwrap()
    }

    #[test]
    fn a_mode_patch_keeps_the_other_changes_held_meanwhile() {
        let mut s = StateSync::default();
        let g = s.resync().unwrap();
        s.settle(g, &json!({"seq": 1}));
        s.patch_scheduled();
        let token = s.patch_started();
        let held = general(
            2,
            json!({"mode": "global", "logLevel": "debug", "allowLan": true}),
        );
        assert!(s.take(held).is_empty());
        assert!(s.take(general(3, json!({"mode": "direct"}))).is_empty());
        let writes = s.patched(token, 4, vec!["mode".into()]);
        assert_eq!(writes.len(), 1);
        let Write::General(kept) = &writes[0] else {
            panic!("not a general change");
        };
        assert!(kept.get("mode").is_none());
        assert_eq!(kept["logLevel"], "debug");
        assert_eq!(kept["allowLan"], true);
        assert!(s.drained().is_empty());
        let full: Vec<String> = vec!["mode".into(), "logLevel".into(), "allowLan".into()];
        s.patch_scheduled();
        let token = s.patch_started();
        assert!(s.take(general(5, json!({"logLevel": "info"}))).is_empty());
        assert!(s.patched(token, 6, full).is_empty());
    }

    #[test]
    fn changes_during_a_drain_follow_it_in_order() {
        let mut s = StateSync::default();
        let g = s.resync().unwrap();
        s.settle(g, &json!({"seq": 1}));
        s.patch_scheduled();
        let token = s.patch_started();
        assert!(s.take(general(3, json!({"logLevel": "debug"}))).is_empty());
        assert_eq!(s.patched(token, 2, vec!["mode".into()]).len(), 1);
        assert!(s.take(general(4, json!({"logLevel": "info"}))).is_empty());
        let next = s.drained();
        let Some(Write::General(newer)) = next.first() else {
            panic!("the newer change was not held");
        };
        assert_eq!(newer["logLevel"], "info");
        assert!(s.drained().is_empty());
        assert_eq!(s.take(general(5, json!({"allowLan": true}))).len(), 1);
    }
}
