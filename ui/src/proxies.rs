//! The proxies page: what `proxy.groups` holds, shaped as FlClash's proxies views show it
//! FlClash: lib/views/proxies, lib/providers/state/proxies.dart.

use crate::store::ProxiesStyle;
use crate::{NodeItem, ProxyGroup};
use serde_json::Value;
use slint::{Model, ModelRc, VecModel};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// Delay states kept beside the measured values (`DelayTestPhase`).
pub const DELAY_RUNNING: i32 = -3;
pub const DELAY_QUEUED: i32 = -4;
/// What a card shows for a test the Core answered with 0 (`delayFailureText`).
const DELAY_FAILED: i32 = -2;

/// Built-in adapters whose delay probe always fails, so a timeout says nothing.
const UNPROBEABLE: &[&str] = &[
    "Reject",
    "RejectDrop",
    "Pass",
    "PassRule",
    "Rematch",
    "Compatible",
    "Dns",
];

/// One group of `proxy.groups`.
#[derive(Clone, Debug, Default)]
pub struct Group {
    pub name: String,
    pub kind: String,
    pub now: String,
    pub fixed: String,
    pub all: Vec<String>,
    pub test_url: String,
    pub hidden: bool,
    pub icon: String,
}

impl Group {
    /// `_GroupIcon`'s source, empty when the icon is no picture `CommonTargetIcon` draws.
    pub fn picture(&self) -> &str {
        if crate::net_images::is_image_src(&self.icon) {
            &self.icon
        } else {
            ""
        }
    }

    /// `GroupType.isComputedSelected`: the Core picks, a pin only steers it.
    pub fn computed(&self) -> bool {
        matches!(self.kind.as_str(), "URLTest" | "Fallback" | "Smart")
    }

    /// Whether a tap may change the pick.
    pub fn selectable(&self) -> bool {
        self.computed() || self.kind == "Selector"
    }
}

pub struct Groups {
    pub order: Vec<String>,
    pub groups: HashMap<String, Group>,
    pub kinds: HashMap<String, String>,
    pub providers: HashMap<String, String>,
}

impl Groups {
    pub fn parse(v: &Value) -> Groups {
        let str_of =
            |g: &Value, k: &str| g.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let mut groups = HashMap::new();
        let mut kinds = HashMap::new();
        let mut providers = HashMap::new();
        for g in v
            .get("groups")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let group = Group {
                name: str_of(g, "name"),
                kind: str_of(g, "type"),
                now: str_of(g, "now"),
                fixed: str_of(g, "fixed"),
                all: g
                    .get("all")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default(),
                test_url: str_of(g, "testUrl"),
                hidden: g.get("hidden").and_then(Value::as_bool).unwrap_or(false),
                icon: str_of(g, "icon"),
            };
            kinds.insert(group.name.clone(), group.kind.clone());
            groups.insert(group.name.clone(), group);
        }
        for n in v
            .get("nodes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let (Some(name), Some(kind)) = (
                n.get("name").and_then(Value::as_str),
                n.get("type").and_then(Value::as_str),
            ) {
                kinds.entry(name.into()).or_insert_with(|| kind.into());
                if let Some(p) = n.get("provider").and_then(Value::as_str) {
                    providers.insert(name.to_string(), p.to_string());
                }
            }
        }
        let order = v
            .get("order")
            .and_then(Value::as_array)
            .map(|o| {
                o.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        Groups {
            order,
            groups,
            kinds,
            providers,
        }
    }

    /// `getCurrentSelectedName`: the saved pick while still a member, else the Core's `now`;
    /// a computed group keeps the Core's `now`, and the saved pick only stands in while it
    /// has none yet.
    pub fn with_selection(
        mut self,
        selection: &std::collections::BTreeMap<String, String>,
    ) -> Self {
        for g in self.groups.values_mut() {
            let saved = selection.get(&g.name).filter(|p| !p.is_empty());
            if g.computed() {
                if let Some(pick) = saved.filter(|_| g.now.is_empty()) {
                    g.now = pick.clone();
                }
            } else if let Some(pick) = saved.filter(|p| g.all.is_empty() || g.all.contains(p)) {
                g.now = pick.clone();
            }
        }
        self
    }

    /// `currentGroupsState`: Global lists every group, Rule those not hidden, Direct none.
    pub fn visible(&self, mode: i32) -> Vec<&Group> {
        if mode == 2 {
            return vec![];
        }
        self.order
            .iter()
            .filter_map(|n| self.groups.get(n))
            .filter(|g| if mode == 1 { true } else { !g.hidden })
            .collect()
    }

    /// `computeRealSelectedProxyState`: a group stands for the proxy it picks, through
    /// any nesting.
    pub fn real(&self, name: &str) -> String {
        let mut current = name.to_string();
        for _ in 0..16 {
            match self.groups.get(&current) {
                Some(g) if !g.now.is_empty() && g.now != current => current = g.now.clone(),
                Some(_) => return String::new(),
                None => return current,
            }
        }
        current
    }

    pub fn test_url(&self, group: &str, fallback: &str) -> String {
        self.groups
            .get(group)
            .map(|g| g.test_url.clone())
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| fallback.to_string())
    }

    /// `getRealSelectedProxyState`, with the test URL of the last group on the way.
    pub fn real_state(&self, name: &str) -> (String, String) {
        let mut current = name.to_string();
        let mut url = String::new();
        for _ in 0..16 {
            match self.groups.get(&current) {
                Some(g) if !g.now.is_empty() && g.now != current => {
                    url = g.test_url.clone();
                    current = g.now.clone();
                }
                Some(_) => return (String::new(), url),
                None => return (current, url),
            }
        }
        (current, url)
    }

    pub fn delay_target(&self, name: &str, group_url: &str) -> Option<(String, String)> {
        let (real, url) = self.real_state(name);
        if real.is_empty() {
            return None;
        }
        let url = if url.is_empty() { group_url } else { &url };
        Some((delay_key(url, &real), url.to_string()))
    }

    pub fn matches(&self, query: &str, name: &str) -> bool {
        let kind = self.kinds.get(name).map(String::as_str).unwrap_or("");
        matches(query, &format!("{name}\n{kind}"))
    }

    /// `delayProvider`.
    pub fn delay(&self, delays: &HashMap<String, i32>, name: &str, group_url: &str) -> i32 {
        self.delay_target(name, group_url)
            .and_then(|(key, _)| delays.get(&key).copied())
            .unwrap_or(0)
    }

    /// The card's figure: an absent delay is 0, so an answered 0 shows as 失败.
    pub fn shown_delay(&self, delays: &HashMap<String, i32>, name: &str, group_url: &str) -> i32 {
        match self
            .delay_target(name, group_url)
            .and_then(|(key, _)| delays.get(&key).copied())
        {
            Some(0) => DELAY_FAILED,
            d => d.unwrap_or(0),
        }
    }
}

/// `delayTestKey`: delays are kept per test URL, as a group may test with its own.
pub fn delay_key(url: &str, name: &str) -> String {
    format!("{url}\u{0}{name}")
}

pub fn key_name(key: &str) -> &str {
    key.split_once('\u{0}').map_or(key, |(_, n)| n)
}

/// `SearchQuery.matches`: every word, case-insensitive.
pub fn matches(query: &str, name: &str) -> bool {
    let name = name.to_lowercase();
    query
        .split_whitespace()
        .all(|w| name.contains(&w.to_lowercase()))
}

/// No test is under way, so the delays can be what sorting reads.
pub fn settled(delays: &HashMap<String, i32>) -> bool {
    !delays.values().any(|d| *d <= DELAY_RUNNING)
}

fn priority(delay: i32) -> i32 {
    match delay {
        d if d > 0 => 0,
        0 => 1,
        -1 => 2,
        _ => 3,
    }
}

/// What the page shows: the groups with their nodes, searched, sorted and with timeouts
/// hidden as the style asks.
pub struct View<'a> {
    pub groups: &'a Groups,
    pub mode: i32,
    pub delays: &'a HashMap<String, i32>,
    /// The delays as the last finished test left them, which sorting reads so the
    /// cards do not jump while a test runs (`delaysAtLastTestBatch`).
    pub sorted_by: &'a HashMap<String, i32>,
    pub test_url: &'a str,
    pub style: &'a ProxiesStyle,
    pub query: &'a str,
    pub testing: &'a HashSet<String>,
    pub custom_profile: bool,
    /// The current profile's `unfoldSet`.
    pub unfold: &'a [String],
}

impl View<'_> {
    pub fn build(&self) -> Vec<ProxyGroup> {
        let searching = !self.query.trim().is_empty();
        let mut out = Vec::new();
        for g in self.groups.visible(self.mode) {
            let url = self.groups.test_url(&g.name, self.test_url);
            let delay_of = |map, n: &str| self.groups.delay(map, n, &url);
            let mut names: Vec<&String> = g
                .all
                .iter()
                .filter(|n| !searching || self.groups.matches(self.query, n))
                .collect();
            if searching && names.is_empty() {
                continue;
            }
            if self.style.hide_timeout {
                let all = names.clone();
                names.retain(|n| {
                    if **n == g.now || self.groups.groups.contains_key(*n) {
                        return true;
                    }
                    let kind = self.groups.kinds.get(*n).map(String::as_str).unwrap_or("");
                    let tested = self
                        .groups
                        .delay_target(n, &url)
                        .and_then(|(key, _)| self.sorted_by.get(&key).copied());
                    UNPROBEABLE.contains(&kind) || tested.is_none_or(|d| d > 0)
                });
                if names.is_empty() {
                    names = all;
                }
            }
            match self.style.sort {
                1 => names.sort_by_key(|n| {
                    let d = delay_of(self.sorted_by, n);
                    (priority(d), d, !self.groups.groups.contains_key(*n))
                }),
                2 => names.sort(),
                _ => {}
            }
            let nodes: Vec<NodeItem> = names
                .iter()
                .map(|n| {
                    let kind = self.groups.kinds.get(*n).cloned().unwrap_or_default();
                    let is_group = self.groups.groups.contains_key(*n);
                    let real = self.groups.real(n);
                    // `_ProxyDesc`: a group names the proxy it stands for.
                    let desc = if is_group && !real.is_empty() && &real != *n {
                        format!("{kind}({real})")
                    } else {
                        kind
                    };
                    NodeItem {
                        name: n.as_str().into(),
                        kind: desc.into(),
                        delay: self.groups.shown_delay(self.delays, n, &url),
                        selected: **n == g.now,
                        pinned: g.computed() && **n == g.fixed,
                        addable: addable_to_local(self.groups, n, self.custom_profile),
                    }
                })
                .collect();
            let first = g.name.chars().next().map(String::from).unwrap_or_default();
            out.push(ProxyGroup {
                name: g.name.as_str().into(),
                kind: g.kind.as_str().into(),
                now: g.now.as_str().into(),
                count: g.all.len() as i32,
                monogram: first.into(),
                icon: g.picture().into(),
                expanded: self.unfold.iter().any(|u| u == &g.name),
                testing: self.testing.contains(&g.name),
                nodes: ModelRc::new(VecModel::from(nodes)),
            });
        }
        out
    }
}

/// Lays `list` over the page's model. While the groups keep their rows, each keeps its
/// node model too, and only the cards that differ are written, so a delay result repaints
/// one card instead of the page.
pub fn patch(model: &VecModel<ProxyGroup>, list: Vec<ProxyGroup>) {
    let same_groups = model.row_count() == list.len()
        && list
            .iter()
            .enumerate()
            .all(|(i, g)| model.row_data(i).is_some_and(|old| old.name == g.name));
    if !same_groups {
        model.set_vec(list);
        return;
    }
    for (i, mut group) in list.into_iter().enumerate() {
        let Some(old) = model.row_data(i) else {
            continue;
        };
        if let Some(nodes) = old.nodes.as_any().downcast_ref::<VecModel<NodeItem>>() {
            patch_nodes(nodes, group.nodes.iter().collect());
            group.nodes = old.nodes.clone();
        }
        if group != old {
            model.set_row_data(i, group);
        }
    }
}

fn patch_nodes(model: &VecModel<NodeItem>, nodes: Vec<NodeItem>) {
    let same_members = model.row_count() == nodes.len()
        && nodes
            .iter()
            .enumerate()
            .all(|(i, n)| model.row_data(i).is_some_and(|old| old.name == n.name));
    if !same_members {
        model.set_vec(nodes);
        return;
    }
    for (i, node) in nodes.into_iter().enumerate() {
        if model.row_data(i).as_ref() != Some(&node) {
            model.set_row_data(i, node);
        }
    }
}

/// `_isAddableToLocal`: a custom profile's own nodes already are local proxies.
pub fn addable_to_local(groups: &Groups, name: &str, custom_profile: bool) -> bool {
    const GROUP_TYPES: &[&str] = &[
        "Selector",
        "URLTest",
        "Fallback",
        "LoadBalance",
        "Relay",
        "Smart",
    ];
    let kind = groups.kinds.get(name).map(String::as_str).unwrap_or("");
    (groups.providers.contains_key(name) || !custom_profile)
        && !crate::custom_proxies::RESERVED_NAMES.contains(&name)
        && !GROUP_TYPES.contains(&kind)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    pub name: String,
    pub url: String,
    pub key: String,
}

/// `_resolveDelayTestTargets`: each name as the proxy it stands for, once per URL.
pub fn resolve(groups: &Groups, names: &[String], group_url: &str) -> Vec<Target> {
    let mut seen = HashSet::new();
    names
        .iter()
        .filter_map(|n| {
            let (key, url) = groups.delay_target(n, group_url)?;
            seen.insert(key.clone()).then(|| Target {
                name: key_name(&key).to_string(),
                url,
                key,
            })
        })
        .collect()
}

pub fn targets(groups: &Groups, group: &str, query: &str, fallback: &str) -> Vec<Target> {
    let Some(g) = groups.groups.get(group) else {
        return vec![];
    };
    let names: Vec<String> = g
        .all
        .iter()
        .filter(|n| query.trim().is_empty() || groups.matches(query, n))
        .cloned()
        .collect();
    resolve(groups, &names, &groups.test_url(group, fallback))
}

pub fn by_url(targets: Vec<Target>) -> Vec<Vec<Target>> {
    let mut out: Vec<Vec<Target>> = Vec::new();
    for t in targets {
        match out.iter_mut().find(|b| b[0].url == t.url) {
            Some(b) => b.push(t),
            None => out.push(vec![t]),
        }
    }
    out
}

/// `getProxiesColumns` for a view this wide, in logical pixels.
pub fn columns(width: f32, layout: i32) -> i32 {
    let base = ((width.max(0.0) / 250.0).ceil() as i32).max(2);
    match layout {
        0 => base + 1,
        2 => base - 1,
        _ => base,
    }
}

const PAD: f32 = 8.0;
const GAP: f32 = 8.0;
const HEADER: f32 = 64.0;
const GROUP_GAP: f32 = 10.0;

pub struct Placed {
    pub name: String,
    pub count: usize,
    pub expanded: bool,
    pub selected: Option<usize>,
}

/// `scrollToGroupSelected`: list groups go to `group_columns` columns in turn, so only
/// the groups above in the same column count. The group's top plus the selected row, so
/// the pinned header covers the rows above it; nothing when no node is selected.
pub fn locate(
    groups: &[Placed],
    group: &str,
    tab: bool,
    columns: usize,
    group_columns: usize,
    card_height: f32,
) -> Option<f32> {
    let columns = columns.max(1);
    let group_columns = group_columns.max(1);
    let card = card_height + GAP;
    let at = groups.iter().position(|g| g.name == group)?;
    let row = (groups[at].selected? / columns) as f32 * card;
    if tab {
        return Some(PAD + row);
    }
    let mut y = PAD;
    for g in groups[..at]
        .iter()
        .skip(at % group_columns)
        .step_by(group_columns)
    {
        y += HEADER + GROUP_GAP;
        if g.expanded {
            y += g.count.div_ceil(columns) as f32 * card;
        }
    }
    Some(y + row)
}

/// `updateGroups`' `retry`: an empty or failed answer is asked again, three times in all.
pub const GROUPS_ATTEMPTS: usize = 3;
pub const GROUPS_RETRY: Duration = Duration::from_millis(200);

pub fn no_groups(answer: &Result<Value, String>) -> bool {
    answer.as_ref().map_or(true, |v| {
        v.get("groups")
            .and_then(Value::as_array)
            .is_none_or(|g| g.is_empty())
    })
}

pub fn retry<T>(
    attempts: usize,
    delay: Duration,
    mut task: impl FnMut() -> T,
    again: impl Fn(&T) -> bool,
) -> T {
    let mut n = 1;
    loop {
        let res = task();
        if n >= attempts || !again(&res) {
            return res;
        }
        n += 1;
        std::thread::sleep(delay);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const DEF: &str = "https://d.example/";

    fn k(url: &str, name: &str) -> String {
        delay_key(url, name)
    }

    fn names_of(t: &[Target]) -> Vec<&str> {
        t.iter().map(|t| t.name.as_str()).collect()
    }

    fn sample() -> Groups {
        Groups::parse(&json!({
            "order": ["GLOBAL", "节点选择", "自动", "隐藏"],
            "groups": [
                {"name": "GLOBAL", "type": "Selector", "now": "节点选择", "all": ["节点选择", "DIRECT"], "testUrl": "", "hidden": true},
                {"name": "节点选择", "type": "Selector", "now": "自动", "all": ["自动", "香港", "日本", "美国"], "testUrl": "", "hidden": false, "icon": "https://a.test/select.png"},
                {"name": "自动", "type": "URLTest", "now": "日本", "fixed": "日本", "all": ["香港", "日本"], "testUrl": "https://t.example/", "hidden": false, "icon": "auto"},
                {"name": "隐藏", "type": "Selector", "now": "香港", "all": ["香港"], "testUrl": "", "hidden": true}
            ],
            "nodes": [
                {"name": "香港", "type": "Shadowsocks"}, {"name": "日本", "type": "Trojan"},
                {"name": "美国", "type": "VMess", "provider": "订阅"}, {"name": "DIRECT", "type": "Direct"}
            ]
        }))
    }

    fn view<'a>(
        g: &'a Groups,
        d: &'a HashMap<String, i32>,
        s: &'a ProxiesStyle,
        q: &'a str,
        t: &'a HashSet<String>,
    ) -> Vec<ProxyGroup> {
        View {
            groups: g,
            mode: 0,
            delays: d,
            sorted_by: d,
            test_url: DEF,
            style: s,
            query: q,
            testing: t,
            custom_profile: false,
            unfold: &[],
        }
        .build()
    }

    #[test]
    fn only_plain_nodes_go_to_local_proxies() {
        let mut g = sample();
        assert!(addable_to_local(&g, "香港", false));
        assert!(!addable_to_local(&g, "自动", false));
        assert!(!addable_to_local(&g, "DIRECT", false));
        assert!(!addable_to_local(&g, "香港", true));
        g.providers.insert("香港".into(), "sub".into());
        assert!(addable_to_local(&g, "香港", true));
    }

    fn names(g: &ProxyGroup) -> Vec<String> {
        use slint::Model;
        g.nodes.iter().map(|n| n.name.to_string()).collect()
    }

    #[test]
    fn a_group_keeps_its_icon_when_it_is_a_picture() {
        let g = sample();
        assert_eq!(g.groups["节点选择"].icon, "https://a.test/select.png");
        assert_eq!(g.groups["节点选择"].picture(), "https://a.test/select.png");
        assert_eq!(g.groups["自动"].icon, "auto");
        assert_eq!(g.groups["自动"].picture(), "");
        assert_eq!(g.groups["GLOBAL"].picture(), "");
    }

    #[test]
    fn a_node_keeps_its_provider() {
        let g = sample();
        assert_eq!(g.providers.get("美国").map(String::as_str), Some("订阅"));
        assert!(!g.providers.contains_key("香港"));
    }

    #[test]
    fn groups_follow_the_mode() {
        let g = sample();
        let names = |m| {
            g.visible(m)
                .iter()
                .map(|x| x.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(0), ["节点选择", "自动"]);
        assert_eq!(names(1), ["GLOBAL", "节点选择", "自动", "隐藏"]);
        assert!(names(2).is_empty());
    }

    #[test]
    fn a_group_stands_for_its_pick() {
        let g = sample();
        assert_eq!(g.real("节点选择"), "日本");
        assert_eq!(g.real("香港"), "香港");
        let d = HashMap::from([(k("https://t.example/", "日本"), 120)]);
        let s = ProxiesStyle::default();
        let t = HashSet::new();
        let v = view(&g, &d, &s, "", &t);
        use slint::Model;
        let first = v[0].nodes.row_data(0).unwrap();
        assert_eq!(first.name, "自动");
        assert_eq!(first.kind, "URLTest(日本)");
        assert_eq!(first.delay, 120);
        assert!(first.selected);
        let auto = v[1].nodes.row_data(1).unwrap();
        assert!(auto.pinned && auto.selected);
        let t = targets(&g, "节点选择", "", DEF);
        // `_resolveDelayTestTargets` keeps one per URL and name: 自动 tests 日本 on its own URL.
        assert_eq!(names_of(&t), ["日本", "香港", "日本", "美国"]);
        assert_eq!(t[0].url, "https://t.example/");
        assert_eq!(t[1].url, DEF);
        let batches = by_url(t);
        assert_eq!(batches.len(), 2);
        assert_eq!(names_of(&batches[1]), ["香港", "日本", "美国"]);
        assert_eq!(
            g.real_state("GLOBAL"),
            ("日本".into(), "https://t.example/".into())
        );
    }

    #[test]
    fn a_saved_pick_shows_while_it_is_a_member() {
        let g = Groups::parse(&json!({"groups": [
            {"name": "S", "type": "Selector", "now": "a", "all": ["a", "b"]},
            {"name": "U", "type": "URLTest", "now": "a", "all": ["a", "b"]},
        ]}));
        let picks = std::collections::BTreeMap::from([
            ("S".to_string(), "b".to_string()),
            ("U".to_string(), "b".to_string()),
        ]);
        let g = g.with_selection(&picks);
        assert_eq!(
            (g.groups["S"].now.as_str(), g.groups["U"].now.as_str()),
            ("b", "a")
        );
        let gone = std::collections::BTreeMap::from([("S".to_string(), "z".to_string())]);
        let g = g.with_selection(&gone);
        assert_eq!(g.groups["S"].now, "b");
        let untested = Groups::parse(&json!({"groups": [
            {"name": "U", "type": "URLTest", "now": "", "all": ["a", "b"]},
        ]}));
        let g = untested.with_selection(&picks);
        assert_eq!(g.groups["U"].now, "b");
    }

    #[test]
    fn delays_settle_once_no_test_runs() {
        let mut d = HashMap::from([("a".to_string(), 80), ("b".to_string(), -1)]);
        assert!(settled(&d));
        d.insert("c".into(), DELAY_QUEUED);
        assert!(!settled(&d));
        d.insert("c".into(), DELAY_RUNNING);
        assert!(!settled(&d));
    }

    #[test]
    fn search_sort_and_hide() {
        let g = sample();
        let d = HashMap::from([
            (k(DEF, "香港"), 300),
            (k(DEF, "日本"), 80),
            (k("https://t.example/", "日本"), 80),
            (k(DEF, "美国"), -1),
        ]);
        let t = HashSet::new();
        let mut s = ProxiesStyle {
            sort: 1,
            ..Default::default()
        };
        let v = view(&g, &d, &s, "", &t);
        assert_eq!(names(&v[0]), ["自动", "日本", "香港", "美国"]);
        s.sort = 2;
        s.hide_timeout = true;
        let v = view(&g, &d, &s, "", &t);
        assert_eq!(names(&v[0]), ["日本", "自动", "香港"]);
        let mut failed = d.clone();
        failed.insert(k(DEF, "香港"), 0);
        let v = view(&g, &failed, &s, "", &t);
        assert_eq!(names(&v[0]), ["日本", "自动"]);
        let v = view(&g, &d, &ProxiesStyle::default(), "香", &t);
        assert_eq!(v.len(), 2);
        assert_eq!(names(&v[0]), ["香港"]);
        assert_eq!(names_of(&targets(&g, "节点选择", "日", DEF)), ["日本"]);
        let v = view(&g, &d, &ProxiesStyle::default(), "trojan", &t);
        assert_eq!(names(&v[0]), ["日本"]);
        let s = ProxiesStyle {
            hide_timeout: true,
            ..Default::default()
        };
        let v = view(&g, &d, &s, "美国", &t);
        assert_eq!(names(&v[0]), ["美国"]);
    }

    #[test]
    fn a_patch_keeps_the_node_models_while_the_groups_stay() {
        let g = sample();
        let s = ProxiesStyle::default();
        let t = HashSet::new();
        let d = HashMap::new();
        let model = VecModel::from(view(&g, &d, &s, "", &t));
        let before = model.row_data(0).unwrap().nodes;
        let d = HashMap::from([(k(DEF, "香港"), 90)]);
        patch(&model, view(&g, &d, &s, "", &t));
        let after = model.row_data(0).unwrap().nodes;
        assert!(before == after);
        assert_eq!(after.row_data(1).unwrap().delay, 90);
        patch(&model, view(&g, &d, &s, "香", &t));
        assert_eq!(names(&model.row_data(0).unwrap()), ["香港"]);
        patch(&model, view(&g, &d, &s, "美国", &t));
        assert_eq!(model.row_count(), 1);
        assert_eq!(names(&model.row_data(0).unwrap()), ["美国"]);
    }

    #[test]
    fn columns_follow_the_layout() {
        assert_eq!(columns(380.0, 1), 2);
        assert_eq!(columns(380.0, 0), 3);
        assert_eq!(columns(380.0, 2), 1);
        assert_eq!(columns(900.0, 1), 4);
    }

    #[test]
    fn locate_counts_only_the_groups_above_in_the_same_column() {
        let g = |name: &str, count, expanded, selected| Placed {
            name: name.into(),
            count,
            expanded,
            selected,
        };
        let groups = [
            g("a", 5, true, Some(0)),
            g("b", 3, false, Some(0)),
            g("c", 4, true, Some(3)),
            g("d", 1, true, Some(0)),
            g("e", 2, true, None),
        ];
        let one = locate(&groups, "c", false, 2, 1, 76.0);
        assert_eq!(one, Some(8.0 + (74.0 + 3.0 * 84.0) + 74.0 + 84.0));
        let two = locate(&groups, "c", false, 2, 2, 76.0);
        assert_eq!(two, Some(8.0 + (74.0 + 3.0 * 84.0) + 84.0));
        assert_eq!(locate(&groups, "d", false, 2, 2, 76.0), Some(8.0 + 74.0));
        assert_eq!(locate(&groups, "c", true, 2, 2, 76.0), Some(8.0 + 84.0));
        assert_eq!(locate(&groups, "zz", false, 2, 2, 76.0), None);
        assert_eq!(locate(&groups, "e", false, 2, 2, 76.0), None);
    }

    #[test]
    fn empty_groups_are_asked_again_three_times_in_all() {
        let mut calls = 0;
        let res = retry(
            GROUPS_ATTEMPTS,
            Duration::ZERO,
            || {
                calls += 1;
                Ok(json!({"groups": []}))
            },
            no_groups,
        );
        assert_eq!(calls, 3);
        assert!(no_groups(&res));
        let mut calls = 0;
        let res = retry(
            GROUPS_ATTEMPTS,
            Duration::ZERO,
            || {
                calls += 1;
                match calls {
                    1 => Err("down".to_string()),
                    _ => Ok(json!({"groups": [{"name": "a"}]})),
                }
            },
            no_groups,
        );
        assert_eq!(calls, 2);
        assert!(!no_groups(&res));
    }
}
