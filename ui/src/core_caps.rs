//! `CoreCapabilities` and `RuleTable`: what the connected Core says it can do, and the rules
//! it routes by. Until either is read, everything is allowed and every rule index stands.

use crate::panics::LockExt;
use serde_json::Value;
use std::collections::BTreeSet;
use std::sync::{Mutex, OnceLock};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Capabilities {
    pub proxy_types: BTreeSet<String>,
    pub transports: BTreeSet<String>,
    pub ss_plugins: BTreeSet<String>,
    pub congestion_controllers: BTreeSet<String>,
}

impl Capabilities {
    /// `core.capabilities`' answer; None when it is not one.
    pub fn of(v: &Value) -> Option<Capabilities> {
        let names = |key: &str| -> Option<BTreeSet<String>> {
            let list = v.get(key)?.as_array()?;
            Some(
                list.iter()
                    .filter_map(Value::as_str)
                    .map(String::from)
                    .collect(),
            )
        };
        Some(Capabilities {
            proxy_types: names("proxyTypes")?,
            transports: names("transports")?,
            ss_plugins: names("ssPlugins")?,
            congestion_controllers: names("congestionControllers")?,
        })
    }

    pub fn proxy_type(&self, kind: &str) -> bool {
        self.proxy_types.contains(kind)
    }

    pub fn network(&self, network: &str) -> bool {
        network == "tcp" || self.transports.contains(network)
    }

    pub fn ss_plugin(&self, plugin: &str) -> bool {
        self.ss_plugins.contains(plugin)
    }

    pub fn congestion(&self, name: &str) -> bool {
        self.congestion_controllers.contains(name)
    }
}

/// `RuleTable`: each rule of the list in force, by its type and payload.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RuleTable(Vec<u64>);

fn rule_hash(kind: &str, payload: &str) -> u64 {
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in kind.bytes().chain([0]).chain(payload.bytes()) {
        hash = (hash ^ u64::from(b)).wrapping_mul(PRIME);
    }
    hash
}

impl RuleTable {
    /// `rule.list`'s answer; None when it is not one.
    pub fn of(v: &Value) -> Option<RuleTable> {
        let rules = v.get("rules")?.as_array()?;
        let text =
            |r: &Value, key: &str| r.get(key).and_then(Value::as_str).unwrap_or("").to_string();
        Some(RuleTable(
            rules
                .iter()
                .map(|r| rule_hash(&text(r, "type"), &text(r, "payload")))
                .collect(),
        ))
    }

    pub fn holds(&self, index: i64, kind: &str, payload: &str) -> bool {
        usize::try_from(index)
            .ok()
            .and_then(|i| self.0.get(i))
            .is_some_and(|h| *h == rule_hash(kind, payload))
    }
}

#[derive(Default)]
struct Known {
    capabilities: Option<Capabilities>,
    rules: Option<RuleTable>,
}

fn known() -> &'static Mutex<Known> {
    static K: OnceLock<Mutex<Known>> = OnceLock::new();
    K.get_or_init(Default::default)
}

pub fn set_capabilities(c: Option<Capabilities>) {
    known().locked().capabilities = c;
}

pub fn set_rules(r: Option<RuleTable>) {
    known().locked().rules = r;
}

/// Whether the Core takes it; true while nothing was read.
pub fn supports(check: impl FnOnce(&Capabilities) -> bool) -> bool {
    known().locked().capabilities.as_ref().is_none_or(check)
}

/// `_standingRuleIndex`: an index a reload since moved is dropped; kept while nothing was read.
pub fn standing_rule(index: Option<i64>, kind: &str, payload: &str) -> Option<i64> {
    let i = index?;
    let stands = known()
        .locked()
        .rules
        .as_ref()
        .is_none_or(|r| r.holds(i, kind, payload));
    stands.then_some(i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn capabilities_and_rules_read_their_answers() {
        let c = Capabilities::of(&json!({
            "implementation": "concord", "version": "1", "proxyTypes": ["ss", "vmess"],
            "transports": ["ws"], "ruleTypes": [], "ssPlugins": ["obfs"],
            "congestionControllers": ["cubic"], "features": {}
        }))
        .unwrap();
        assert!(c.proxy_type("ss") && !c.proxy_type("tuic"));
        assert!(c.network("tcp") && c.network("ws") && !c.network("grpc"));
        assert!(c.ss_plugin("obfs") && !c.ss_plugin("kcptun"));
        assert!(c.congestion("cubic") && !c.congestion("bbr"));
        assert_eq!(Capabilities::of(&json!({"proxyTypes": []})), None);

        let r = RuleTable::of(&json!({"rules": [
            {"type": "DOMAIN", "payload": "a.com", "target": "DIRECT"},
            {"type": "MATCH", "payload": "", "target": "PROXY"}
        ]}))
        .unwrap();
        assert!(r.holds(0, "DOMAIN", "a.com"));
        assert!(!r.holds(0, "DOMAIN", "b.com"));
        assert!(r.holds(1, "MATCH", ""));
        assert!(!r.holds(2, "MATCH", "") && !r.holds(-1, "DOMAIN", "a.com"));
    }
}
