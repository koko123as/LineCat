//! The in-app kernel update: which Concord build runs, the newest one
//! koko123as/concord-kite publishes, and how its control schema differs from the one this
//! APK was built against, for the methods the app calls.

use serde_json::{Map, Value};
use std::collections::BTreeSet;

pub const REPOSITORY: &str = "koko123as/concord-kite";
pub const LIBRARY: &str = "libconcord-arm64.so";
pub const MANIFEST: &str = "kernel.json";
pub const API: &str = "api.json";
/// The submodule commit the APK's own `libconcord.so` is built from, and its commit time.
pub const BUNDLED_COMMIT: &str = env!("CONCORD_COMMIT");
pub const BUNDLED_TIME: &str = env!("CONCORD_COMMIT_TIME");
pub const BUNDLED_API: &str = include_str!("../../concord/schema/api.json");
const METHODS: &str = include_str!("../kernel-methods.txt");

pub fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}

pub fn bundled_time() -> i64 {
    BUNDLED_TIME.parse().unwrap_or(0)
}

pub fn release_url(tag: &str, name: &str) -> String {
    format!("https://github.com/{REPOSITORY}/releases/download/{tag}/{name}")
}

/// `kernel.json`: the upstream commit, its time and each file's SHA-256. Its `protocol` is not
/// read: a protocol change shows as another `version` in `api.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Manifest {
    pub upstream: String,
    pub time: i64,
    pub library_sha256: String,
    pub api_sha256: String,
    /// The APK's own kernel when this one was downloaded, which the app adds to the copy it keeps.
    pub bundled: Option<String>,
}

impl Manifest {
    pub fn parse(v: &Value) -> Option<Manifest> {
        let files = v.get("files")?;
        let sha = |name: &str| files.get(name).and_then(Value::as_str).map(str::to_string);
        Some(Manifest {
            upstream: v.get("upstream")?.as_str()?.to_string(),
            time: v.get("time").and_then(Value::as_i64).unwrap_or(0),
            library_sha256: sha(LIBRARY)?,
            api_sha256: sha(API)?,
            bundled: v.get("bundled").and_then(Value::as_str).map(str::to_string),
        })
    }
}

/// `files/kernel/loaded.json`, which KernelLoader writes as the process starts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Loaded {
    pub downloaded: bool,
    pub fallback: Option<String>,
    pub manifest: Option<Manifest>,
}

impl Loaded {
    pub fn parse(text: &str) -> Loaded {
        let Ok(v) = serde_json::from_str::<Value>(text) else {
            return Loaded::default();
        };
        Loaded {
            downloaded: v.get("source").and_then(Value::as_str) == Some("downloaded"),
            fallback: v
                .get("fallback")
                .and_then(Value::as_str)
                .map(str::to_string),
            manifest: v.get("kernel").and_then(Manifest::parse),
        }
    }

    /// The running kernel's commit and commit time.
    pub fn running(&self) -> (String, i64) {
        match (&self.manifest, self.downloaded) {
            (Some(m), true) => (m.upstream.clone(), m.time),
            _ => (BUNDLED_COMMIT.to_string(), bundled_time()),
        }
    }
}

/// How a published kernel stands against the one that would run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Current,
    Newer,
    Other,
}

fn same_commit(a: &str, b: &str) -> bool {
    !a.is_empty() && !b.is_empty() && (a.starts_with(b) || b.starts_with(a))
}

/// `ahead`: GitHub's `ahead_by` from the running kernel, when it could compare. Commit times
/// alone mislead: the APK's kernel is a branch commit made after newer upstream commits.
pub fn verdict(release: &Manifest, running: &(String, i64), ahead: Option<u64>) -> Verdict {
    if release.upstream.is_empty() || same_commit(&release.upstream, &running.0) {
        return Verdict::Current;
    }
    match ahead {
        Some(0) => Verdict::Current,
        Some(_) => Verdict::Newer,
        None if release.time == 0 || running.1 == 0 || release.time > running.1 => Verdict::Newer,
        None => Verdict::Other,
    }
}

pub fn ahead_by(compare: &Value) -> Option<u64> {
    let status = compare.get("status")?.as_str()?;
    matches!(status, "ahead" | "behind" | "diverged" | "identical")
        .then(|| compare.get("ahead_by")?.as_u64())
        .flatten()
}

pub fn superseded(m: &Manifest, bundled: (&str, i64)) -> bool {
    if same_commit(&m.upstream, bundled.0) {
        return true;
    }
    let apk_changed = m.bundled.as_deref().is_none_or(|b| b != bundled.0);
    apk_changed && m.time > 0 && bundled.1 >= m.time
}

pub fn pending_stale(manifest: Option<&Manifest>, has_library: bool, running: &str) -> bool {
    match manifest {
        Some(m) => !has_library || same_commit(&m.upstream, running),
        None => true,
    }
}

/// What a kernel changed in a method the app calls, from least to most serious.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Change {
    Added,
    Changed,
    Removed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub method: String,
    pub change: Change,
    pub required: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub protocol_changed: bool,
    pub findings: Vec<Finding>,
    /// Methods the new kernel has and the APK's does not.
    pub new_methods: Vec<String>,
}

impl Report {
    pub fn unchanged(&self) -> bool {
        !self.protocol_changed && self.findings.is_empty() && self.new_methods.is_empty()
    }

    /// A change the app cannot run with: another protocol, or a method it needs that is
    /// gone or changed.
    pub fn blocked(&self) -> bool {
        self.protocol_changed
            || self
                .findings
                .iter()
                .any(|f| f.required && f.change != Change::Added)
    }

    fn features(&self, change: Change, required: Option<bool>) -> Vec<&'static str> {
        let set: BTreeSet<&'static str> = self
            .findings
            .iter()
            .filter(|f| f.change == change && required.is_none_or(|r| f.required == r))
            .map(|f| feature(&f.method))
            .collect();
        set.into_iter().collect()
    }

    /// The dialog's text: what was added, changed and removed, as the app's features.
    pub fn text(&self) -> String {
        if self.unchanged() {
            return "接口没有变化，可以直接更新。".into();
        }
        let mut lines = Vec::new();
        if self.protocol_changed {
            lines.push("控制协议版本变了。".to_string());
        }
        if !self.new_methods.is_empty() {
            let mut names: Vec<&str> = self
                .new_methods
                .iter()
                .map(String::as_str)
                .take(5)
                .collect();
            if self.new_methods.len() > 5 {
                names.push("…");
            }
            lines.push(format!(
                "新增 {} 个接口：{}",
                self.new_methods.len(),
                names.join("、")
            ));
        }
        let join = |v: Vec<&str>| v.join("、");
        let added = self.features(Change::Added, None);
        if !added.is_empty() {
            lines.push(format!("新增字段：{}", join(added)));
        }
        let changed = self.features(Change::Changed, Some(false));
        if !changed.is_empty() {
            lines.push(format!("有变化：{}", join(changed)));
        }
        let removed = self.features(Change::Removed, Some(false));
        if !removed.is_empty() {
            lines.push(format!("有删除：{}", join(removed)));
        }
        let mut broken: Vec<&str> = self.features(Change::Changed, Some(true));
        broken.extend(self.features(Change::Removed, Some(true)));
        broken.sort_unstable();
        broken.dedup();
        if self.blocked() {
            if broken.is_empty() {
                lines.push("这个内核与当前应用不兼容，需要先更新应用。".into());
            } else {
                lines.push(format!(
                    "{} 是应用运行必需的，这个内核会让它们无法使用，需要先更新应用。",
                    join(broken)
                ));
            }
        } else if !changed_or_removed(self) {
            lines.push("不影响现有功能。".into());
        } else {
            lines.push("更新后上面这些功能可能无法正常使用。".into());
        }
        lines.join("\n")
    }
}

fn changed_or_removed(r: &Report) -> bool {
    r.findings.iter().any(|f| f.change != Change::Added)
}

/// The app feature a method serves, as the dialog names it.
pub fn feature(method: &str) -> &'static str {
    let (group, name) = method.split_once('.').unwrap_or((method, ""));
    match (group, name) {
        ("core", "hello" | "init") => "内核启动",
        ("core", "stats" | "releaseMemory" | "setPressure") => "内存信息",
        ("core", "lastWarnings") => "内核警告",
        ("core", "capabilities") => "内核能力",
        ("config", _) => "配置应用",
        ("engine", _) => "启动与停止",
        ("tun", _) => "虚拟网卡",
        ("network", _) => "网络切换",
        ("proxy", _) => "代理与节点选择",
        ("delay", _) => "延迟测试",
        ("provider", _) => "外部资源",
        ("rule", _) => "规则",
        ("ruleSet", _) => "规则集",
        ("geo", _) => "Geo 数据更新",
        ("convert", _) => "订阅与分享链接",
        ("validate", _) => "节点与过滤器校验",
        ("profile", _) => "配置解析",
        ("dns", _) => "DNS",
        ("traffic", _) => "流量统计",
        ("connection", _) => "连接",
        ("log", _) => "日志",
        ("events", _) => "内核事件",
        ("probe", _) => "IP 与服务检测",
        ("mitm", _) => "MITM",
        ("mesh", _) => "Tailscale",
        _ => "其他",
    }
}

/// The methods the app calls, each with whether the app cannot run without it.
pub fn used_methods() -> Vec<(&'static str, bool)> {
    METHODS
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| match l.strip_prefix('!') {
            Some(name) => (name, true),
            None => (l, false),
        })
        .collect()
}

const SKIP: [&str; 4] = ["description", "title", "examples", "default"];

fn expand(node: &Value, defs: &Map<String, Value>, seen: &mut Vec<String>) -> Value {
    match node {
        Value::Object(o) => {
            if let Some(r) = o.get("$ref").and_then(Value::as_str) {
                let name = r.rsplit('/').next().unwrap_or(r).to_string();
                if seen.contains(&name) {
                    return Value::String(format!("$ref:{name}"));
                }
                seen.push(name.clone());
                let out = expand(defs.get(&name).unwrap_or(&Value::Null), defs, seen);
                seen.pop();
                return out;
            }
            Value::Object(
                o.iter()
                    .filter(|(k, _)| !SKIP.contains(&k.as_str()))
                    .map(|(k, v)| (k.clone(), expand(v, defs, seen)))
                    .collect(),
            )
        }
        Value::Array(a) => Value::Array(a.iter().map(|v| expand(v, defs, seen)).collect()),
        other => other.clone(),
    }
}

fn methods(api: &Value) -> Vec<(String, Value)> {
    let empty = Map::new();
    let defs = api
        .get("$defs")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    api.get("methods")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|m| {
            let name = m.get("name")?.as_str()?.to_string();
            let mut shape = Map::new();
            for key in ["kind", "params", "result", "event"] {
                if let Some(v) = m.get(key) {
                    shape.insert(key.to_string(), expand(v, defs, &mut Vec::new()));
                }
            }
            Some((name, Value::Object(shape)))
        })
        .collect()
}

/// How `new` differs from `old`. `inbound` is a value the app sends: a new required field
/// there is a change, where in what the kernel answers a new field is only an addition.
fn diff(old: &Value, new: &Value, inbound: bool) -> Option<Change> {
    if old == new {
        return None;
    }
    let (Some(o), Some(n)) = (old.as_object(), new.as_object()) else {
        return match (old.as_array(), new.as_array()) {
            (Some(a), Some(b)) if a.len() == b.len() => a
                .iter()
                .zip(b)
                .filter_map(|(x, y)| diff(x, y, inbound))
                .max(),
            _ => Some(Change::Changed),
        };
    };
    if o.get("type") != n.get("type") {
        return Some(Change::Changed);
    }
    let mut worst = None;
    let empty = Map::new();
    let props = |m: &Map<String, Value>| {
        m.get("properties")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_else(|| empty.clone())
    };
    let (op, np) = (props(o), props(n));
    for (key, value) in &op {
        let change = match np.get(key) {
            None => Some(Change::Removed),
            Some(v) => diff(value, v, inbound),
        };
        worst = worst.max(change);
    }
    if np.keys().any(|k| !op.contains_key(k)) {
        worst = worst.max(Some(Change::Added));
    }
    let required = |m: &Map<String, Value>| -> BTreeSet<String> {
        m.get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    };
    if inbound && !required(n).is_subset(&required(o)) {
        worst = worst.max(Some(Change::Changed));
    }
    let keys: BTreeSet<&String> = o.keys().chain(n.keys()).collect();
    for key in keys {
        if matches!(key.as_str(), "properties" | "required" | "type") {
            continue;
        }
        let change = match (o.get(key), n.get(key)) {
            (Some(a), Some(b)) => diff(a, b, inbound),
            (None, Some(_)) if key == "enum" => Some(Change::Changed),
            (Some(_), None) | (None, Some(_)) => Some(Change::Changed),
            (None, None) => None,
        };
        worst = worst.max(change);
    }
    worst
}

/// Compares the schema of a downloaded kernel with the one the APK was built against.
pub fn compare(old: &Value, new: &Value) -> Report {
    let (old_methods, new_methods) = (methods(old), methods(new));
    let find = |list: &[(String, Value)], name: &str| {
        list.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone())
    };
    let mut findings = Vec::new();
    for (name, required) in used_methods() {
        let change = match (find(&old_methods, name), find(&new_methods, name)) {
            (_, None) => Some(Change::Removed),
            (None, Some(_)) => Some(Change::Added),
            (Some(a), Some(b)) => {
                let part = |key: &str, inbound: bool| {
                    diff(
                        a.get(key).unwrap_or(&Value::Null),
                        b.get(key).unwrap_or(&Value::Null),
                        inbound,
                    )
                };
                [
                    part("params", true),
                    part("kind", false),
                    part("result", false),
                    part("event", false),
                ]
                .into_iter()
                .flatten()
                .max()
            }
        };
        if let Some(change) = change {
            findings.push(Finding {
                method: name.to_string(),
                change,
                required,
            });
        }
    }
    let known: BTreeSet<&str> = old_methods.iter().map(|(n, _)| n.as_str()).collect();
    let added = new_methods
        .iter()
        .map(|(n, _)| n.clone())
        .filter(|n| !known.contains(n.as_str()))
        .collect();
    Report {
        protocol_changed: old.get("version") != new.get("version"),
        findings,
        new_methods: added,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn bundled() -> Value {
        serde_json::from_str(BUNDLED_API).unwrap()
    }

    fn of<'a>(r: &'a Report, method: &str) -> Option<&'a Finding> {
        r.findings.iter().find(|f| f.method == method)
    }

    #[test]
    fn the_same_schema_updates_without_a_word() {
        let a = bundled();
        let names: Vec<String> = methods(&a).into_iter().map(|(n, _)| n).collect();
        for (m, _) in used_methods() {
            assert!(names.iter().any(|n| n == m), "{m}");
        }
        let r = compare(&a, &a);
        assert!(r.unchanged());
        assert!(!r.blocked());
    }

    /// Each method a production source names as the first argument of a bridge call or watch;
    /// `$/` names are the protocol's own notices.
    fn called_methods() -> BTreeSet<String> {
        const CALLS: [&str; 7] = [
            ".call(",
            ".call_coded(",
            ".notify(",
            ".watch(",
            ".watch_resyncing(",
            ".watch_counting(",
            ".watch_ending(",
        ];
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut dirs = vec![root.join("src")];
        let mut found = BTreeSet::new();
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                    continue;
                }
                if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                let code = text.split("#[cfg(test)]\nmod tests").next().unwrap_or("");
                for call in CALLS {
                    for (at, _) in code.match_indices(call) {
                        let rest = code[at + call.len()..].trim_start();
                        let Some(rest) = rest.strip_prefix('"') else {
                            continue;
                        };
                        let name = rest.split('"').next().unwrap_or("");
                        if !name.starts_with("$/") {
                            found.insert(name.to_string());
                        }
                    }
                }
            }
        }
        found
    }

    #[test]
    fn every_method_the_ui_calls_is_listed() {
        let called = called_methods();
        assert!(called.contains("proxy.groups") && called.contains("mesh.login"));
        let listed: BTreeSet<&str> = used_methods().into_iter().map(|(n, _)| n).collect();
        let missing: Vec<String> = called
            .into_iter()
            .filter(|m| !listed.contains(m.as_str()))
            .collect();
        assert!(missing.is_empty(), "not in kernel-methods.txt: {missing:?}");
    }

    #[test]
    fn a_field_gone_from_a_required_method_blocks_the_update() {
        let a = bundled();
        let mut b = a.clone();
        b["$defs"]["TunStartParams"]["properties"]
            .as_object_mut()
            .unwrap()
            .remove("mtu");
        let r = compare(&a, &b);
        assert_eq!(of(&r, "tun.start").unwrap().change, Change::Removed);
        assert!(r.blocked());
        assert!(r.text().contains("虚拟网卡"));
    }

    #[test]
    fn a_new_field_or_method_only_adds() {
        let a = bundled();
        let mut b = a.clone();
        b["$defs"]["MitmBodyResult"]["properties"]["size"] = json!({"type": "integer"});
        b["methods"]
            .as_array_mut()
            .unwrap()
            .push(json!({"name": "core.brandNew", "kind": "unary"}));
        let r = compare(&a, &b);
        assert_eq!(of(&r, "mitm.body").unwrap().change, Change::Added);
        assert_eq!(r.new_methods, vec!["core.brandNew".to_string()]);
        assert!(!r.blocked());
        assert!(r.text().contains("不影响现有功能"));
    }

    #[test]
    fn a_change_to_an_optional_method_asks_but_does_not_block() {
        let a = bundled();
        let mut b = a.clone();
        b["$defs"]["MitmBodyResult"]["properties"]["result"] = json!({"type": "string"});
        let r = compare(&a, &b);
        assert_eq!(of(&r, "mitm.body").unwrap().change, Change::Changed);
        assert!(!r.blocked());
        assert!(r.text().contains("MITM"));
    }

    #[test]
    fn a_new_required_parameter_is_a_change() {
        let a = bundled();
        let mut b = a.clone();
        b["$defs"]["TunStartParams"]["required"] = json!(["source", "mtu"]);
        let r = compare(&a, &b);
        assert_eq!(of(&r, "tun.start").unwrap().change, Change::Changed);
        assert!(r.blocked());
    }

    #[test]
    fn another_protocol_blocks() {
        let a = bundled();
        let mut b = a.clone();
        b["version"] = json!(99);
        assert!(compare(&a, &b).blocked());
    }

    fn m(c: &str, t: i64) -> Manifest {
        Manifest {
            upstream: c.into(),
            time: t,
            ..Manifest::default()
        }
    }

    #[test]
    fn a_release_ahead_of_the_running_kernel_is_offered_whatever_its_commit_time() {
        let running = ("16c8f0ebd4b9".to_string(), 1_796_229_828);
        let release = m("9f05d4eadfce", 1_796_204_706);
        assert_eq!(verdict(&release, &running, Some(53)), Verdict::Newer);
        assert_eq!(verdict(&release, &running, Some(0)), Verdict::Current);
        assert_eq!(verdict(&release, &running, None), Verdict::Other);
        assert_eq!(
            verdict(&m("b", 20), &("a".into(), 10), None),
            Verdict::Newer
        );
        assert_eq!(
            verdict(&m("a", 20), &("a".into(), 10), Some(3)),
            Verdict::Current
        );
        let short = ("16c8f0e".to_string(), 0);
        let same = m("16c8f0ebd4b9c9284dd4976af32a1cd04d68c5f8", 1);
        assert_eq!(verdict(&same, &short, None), Verdict::Current);
        assert_eq!(verdict(&m("", 1), &short, Some(4)), Verdict::Current);
    }

    #[test]
    fn compare_answers_give_the_commits_ahead() {
        let answer = json!({"status": "diverged", "ahead_by": 53, "behind_by": 2});
        assert_eq!(ahead_by(&answer), Some(53));
        assert_eq!(
            ahead_by(&json!({"status": "behind", "ahead_by": 0})),
            Some(0)
        );
        assert_eq!(
            ahead_by(&json!({"message": "Not Found", "status": "404"})),
            None
        );
    }

    #[test]
    fn a_downloaded_kernel_stays_until_the_apk_catches_up() {
        let mut d = m("9f05d4e", 100);
        d.bundled = Some("16c8f0e".into());
        assert!(!superseded(&d, ("16c8f0e", 200)));
        assert!(superseded(&d, ("aaaaaaa", 200)));
        assert!(!superseded(&d, ("aaaaaaa", 50)));
        assert!(superseded(&d, ("9f05d4eadf", 10)));
        d.bundled = None;
        assert!(superseded(&d, ("16c8f0e", 200)));
    }

    #[test]
    fn a_stale_pending_kernel_is_cleared() {
        let p = m("9f05d4e", 1);
        assert!(!pending_stale(Some(&p), true, "16c8f0e"));
        assert!(pending_stale(Some(&p), false, "16c8f0e"));
        assert!(pending_stale(Some(&p), true, "9f05d4eadfce"));
        assert!(pending_stale(None, true, "16c8f0e"));
    }

    #[test]
    fn the_kept_manifest_names_the_apks_kernel() {
        let v = json!({"upstream": "a", "time": 1, "bundled": "b",
            "files": {"libconcord-arm64.so": "x", "api.json": "y"}});
        assert_eq!(Manifest::parse(&v).unwrap().bundled.as_deref(), Some("b"));
    }

    #[test]
    fn loaded_reads_what_the_loader_wrote() {
        let l = Loaded::parse(
            r#"{"source":"downloaded","code":0,"kernel":{"upstream":"cc0aa105","time":9,"protocol":1,"files":{"libconcord-arm64.so":"aa","api.json":"bb"}}}"#,
        );
        assert!(l.downloaded);
        assert_eq!(l.running(), ("cc0aa105".to_string(), 9));
        let l = Loaded::parse(r#"{"source":"bundled","fallback":"crashed"}"#);
        assert_eq!(l.fallback.as_deref(), Some("crashed"));
        assert_eq!(l.running().0, BUNDLED_COMMIT);
    }
}
