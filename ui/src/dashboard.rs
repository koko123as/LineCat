//! The dashboard's figures, worked out as FlClash shows them. FlClash: lib/views/dashboard.

use serde_json::Value;
use std::collections::VecDeque;

/// The cards a dashboard can hold, by the names settings keep (`DashboardWidget`).
pub const WIDGETS: &[&str] = &[
    "status", "speed", "mode", "vpn", "service", "profile", "groups", "stats", "ip", "memory",
];

/// `DashboardWidgetView.label`.
pub fn widget_label(w: &str) -> &'static str {
    match w {
        "status" => "状态",
        "speed" => "网络速度",
        "mode" => "出站模式",
        "vpn" => "VPN",
        "service" => "服务状态",
        "profile" => "配置",
        "groups" => "策略组",
        "stats" => "连接统计",
        "ip" => "内网 IP",
        "memory" => "内存信息",
        _ => "",
    }
}

/// `DashboardWidgetView.description`.
pub fn widget_description(w: &str) -> &'static str {
    match w {
        "status" => "含启动键，不可移除",
        "stats" => "实时连接、最近请求、DNS查询",
        "memory" => "界面与内核服务占用的内存",
        _ => "",
    }
}

/// `removable`: the status card holds the start button.
pub fn removable(w: &str) -> bool {
    w != "status"
}

/// The saved cards as the dashboard shows them: known ones once each, the status card
/// always there (first when it was missing).
pub fn normalize(list: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in list {
        if WIDGETS.contains(&w.as_str()) && !out.contains(w) {
            out.push(w.clone());
        }
    }
    if !out.iter().any(|w| w == "status") {
        out.insert(0, "status".into());
    }
    out
}

pub const REQUESTS_WIDGET: &str = "stats";

pub fn shown(list: &[String], requests: bool) -> Vec<String> {
    list.iter()
        .filter(|w| requests || w.as_str() != REQUESTS_WIDGET)
        .cloned()
        .collect()
}

/// `edit` on the shown cards, whose indexes the editor uses; a hidden one keeps its place.
pub fn edit_shown(
    list: &mut Vec<String>,
    requests: bool,
    edit: impl FnOnce(&mut Vec<String>) -> bool,
) -> bool {
    let hidden = if requests {
        None
    } else {
        list.iter().position(|w| w == REQUESTS_WIDGET)
    };
    let Some(at) = hidden else {
        return edit(list);
    };
    let card = list.remove(at);
    let done = edit(list);
    list.insert(at.min(list.len()), card);
    done
}

/// `copyAndReorder`: the card at `from` lands at `to`.
pub fn reorder(list: &mut Vec<String>, from: usize, to: usize) {
    if from >= list.len() {
        return;
    }
    let item = list.remove(from);
    list.insert(to.min(list.len()), item);
}

/// `ServiceTarget`: the Core's checker name and its label, in the default order.
pub const SERVICES: &[(&str, &str)] = &[
    ("google", "Google"),
    ("github", "GitHub"),
    ("youtube", "YouTube"),
    ("chatgpt", "ChatGPT"),
    ("claude", "Claude"),
    ("gemini", "Gemini"),
    ("netflix", "Netflix"),
    ("disney-plus", "Disney+"),
    ("prime-video", "Prime Video"),
    ("spotify", "Spotify"),
    ("tiktok", "TikTok"),
    ("discord", "Discord"),
    ("bilibili", "Bilibili"),
];

/// `orderServiceTargets`: the ids in `order` that name a service, then every other one in
/// the default order.
pub fn ordered_services(order: &[String]) -> Vec<(&'static str, &'static str)> {
    let mut out: Vec<(&'static str, &'static str)> = Vec::new();
    for id in order {
        if let Some(t) = SERVICES.iter().find(|(s, _)| s == id) {
            if !out.contains(t) {
                out.push(*t);
            }
        }
    }
    for t in SERVICES {
        if !out.contains(t) {
            out.push(*t);
        }
    }
    out
}

/// `enabledServiceTargets`: the ordered services less the disabled ones, all of them when
/// none would be left.
pub fn enabled_services(
    order: &[String],
    disabled: &[String],
) -> Vec<(&'static str, &'static str)> {
    let all = ordered_services(order);
    let enabled: Vec<_> = all
        .iter()
        .filter(|(id, _)| !disabled.iter().any(|d| d == id))
        .copied()
        .collect();
    if enabled.is_empty() {
        all
    } else {
        enabled
    }
}

/// The line under a service in the sheet (`_OutboundIpLine`): the region and the address
/// the service saw, the node it left through when there is no address, else "—".
pub fn service_where(region: &str, ip: &str, node: &str) -> String {
    match (region.is_empty(), ip.is_empty()) {
        (false, false) => format!("{region} · {ip}"),
        (true, false) => ip.to_string(),
        _ if !node.is_empty() => node.to_string(),
        (false, true) => region.to_string(),
        _ => "—".into(),
    }
}

/// `shownCount`: a row of the service card's columns on a phone, two rows on a wide
/// dashboard (at most four, what the Core checks at once).
pub fn service_shown(wide: bool, columns: i32) -> usize {
    (if wide { 2 } else { 1 }) * columns.clamp(1, 2) as usize
}

/// How a service check reads on the card: the text and its tone (0 muted, 1 ok,
/// 2 warning, 3 error). `None` is a check not answered yet.
pub fn service_status(
    status: Option<&str>,
    delay: i64,
    probing: bool,
    failed: bool,
) -> (String, i32) {
    let Some(status) = status else {
        return if probing {
            ("加载中…".into(), 0)
        } else if failed {
            ("检测失败".into(), 3)
        } else {
            ("待检测".into(), 0)
        };
    };
    match status {
        "available" if delay > 0 => (format!("{delay} ms"), 0),
        "available" => ("可用".into(), 1),
        "restricted" => ("访问受限".into(), 2),
        "disallowed-isp" => ("不允许的 ISP".into(), 2),
        "blocked" => ("已被封禁".into(), 2),
        "unsupported-region" => ("地区不支持".into(), 2),
        "originals-only" => ("仅限自制内容".into(), 2),
        "coming-soon" => ("即将上线".into(), 2),
        "unavailable" => ("不可用".into(), 3),
        "timeout" => ("超时".into(), 3),
        _ => ("检测失败".into(), 3),
    }
}

/// The dot beside a service: the status tone, none while unanswered.
pub fn service_dot(status: Option<&str>, failed: bool) -> i32 {
    match status {
        Some("available") => 1,
        Some(
            "restricted" | "disallowed-isp" | "blocked" | "unsupported-region" | "originals-only"
            | "coming-soon",
        ) => 2,
        Some(_) => 3,
        None if failed => 3,
        None => 0,
    }
}

/// The card's verdict chip: "N 项异常", "全部可用" once every service answered, else none.
pub fn service_verdict(checks: &[(Option<String>, bool)]) -> String {
    let problems = checks
        .iter()
        .filter(|(s, failed)| match s {
            Some(s) => s != "available",
            None => *failed,
        })
        .count();
    if problems > 0 {
        format!("{problems} 项异常")
    } else if !checks.is_empty() && checks.iter().all(|(s, _)| s.is_some()) {
        "全部可用".into()
    } else {
        String::new()
    }
}

/// `dashboardCount`: grouped digits under 100000, compact above.
pub fn count(n: usize) -> String {
    if n >= 100_000 {
        let (v, unit) = if n >= 1_000_000 {
            (n as f64 / 1e6, "M")
        } else {
            (n as f64 / 1e3, "K")
        };
        let text = format!("{v:.1}");
        return format!("{}{unit}", text.trim_end_matches(".0"));
    }
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `platformDefaultDashboardWidgets` on Android.
pub fn default_widgets() -> Vec<String> {
    ["status", "speed", "mode", "profile", "groups"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

/// `ipInfoSources`: the sites `probe.outboundIp` asks, in order.
pub const IP_SOURCES: &[&str] = &[
    "https://www.cloudflare.com/cdn-cgi/trace",
    "https://api.ip.sb/geoip",
    "https://ipinfo.io/json",
    "https://ipwho.is",
    "https://get.geojs.io/v1/ip/geo.json",
    "https://api.country.is",
    "https://api.ipquery.io/?format=json",
    "https://ident.me/json",
];

/// `parseOutboundIp`: the address and its country from whichever site answered.
pub fn parse_ip(url: &str, body: &str) -> Option<(String, String)> {
    if url.contains("cloudflare.com") {
        let mut ip = None;
        let mut cc = None;
        for line in body.lines() {
            match line.split_once('=') {
                Some(("ip", v)) => ip = Some(v.to_string()),
                Some(("loc", v)) => cc = Some(v.to_string()),
                _ => {}
            }
        }
        return Some((ip?, cc?));
    }
    let json: Value = serde_json::from_str(body).ok()?;
    let s = |p: &str| json.pointer(p).and_then(Value::as_str).map(String::from);
    let ip = s("/ip")?;
    let cc = if url.contains("ipinfo.io") || url.contains("country.is") {
        s("/country")
    } else if url.contains("ipquery") {
        s("/location/country_code")
    } else if url.contains("ident.me") {
        s("/cc")
    } else {
        s("/country_code")
    }?;
    Some((ip, cc))
}

/// `IpType`'s label (`ipTypeResidential` ...).
fn type_label(kind: &str) -> &'static str {
    match kind {
        "residential" => "住宅",
        "mobile" => "移动网络",
        "business" => "商业",
        "hosting" => "机房",
        _ => "类型未知",
    }
}

/// `_declaredType`.
fn declared_type(value: Option<&Value>) -> Option<&'static str> {
    match value?.as_str()? {
        "isp" => Some("residential"),
        "business" | "education" | "government" | "banking" => Some("business"),
        "hosting" => Some("hosting"),
        _ => None,
    }
}

/// `_pickType`: hosting first, then mobile, then what the source declared.
fn pick_type(hosting: bool, mobile: bool, declared: Option<&'static str>) -> Option<&'static str> {
    if hosting || declared == Some("hosting") {
        Some("hosting")
    } else if mobile {
        Some("mobile")
    } else {
        declared
    }
}

/// One source's answer: organization, type label, level (1 good, 2 normal, 3 risky),
/// whether the type was only inferred (silence taken as residential), the ASN, the source's
/// label and the flags it raised (`ipFlag*`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Quality {
    pub org: String,
    pub kind: String,
    pub level: i32,
    pub inferred: bool,
    pub asn: Option<i64>,
    pub source: &'static str,
    pub flags: Vec<&'static str>,
}

/// `IpQualitySourceStatus`: why a source gave no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceStatus {
    NoType,
    Timeout,
    RateLimited,
    Failed,
    IpMismatch,
}

impl SourceStatus {
    pub fn label(self) -> &'static str {
        match self {
            SourceStatus::NoType => "无法判定类型",
            SourceStatus::Timeout => "超时",
            SourceStatus::RateLimited => "限流",
            SourceStatus::Failed => "检测失败",
            SourceStatus::IpMismatch => "出站 IP 不一致",
        }
    }
}

/// `IpQualityLookupException`: each source's failure, in `IpQualitySource` order.
pub type QualityFailures = Vec<(&'static str, SourceStatus)>;

/// `IpQualitySource.label`, by its order in `IpQualitySource`.
const SOURCES: [(&str, &str); 6] = [
    ("identMe", "ident.me"),
    ("ipApiCom", "ip-api.com"),
    ("ipQuery", "ipquery.io"),
    ("ipLocate", "iplocate.io"),
    ("proxyCheck", "proxycheck.io"),
    ("ipApiIs", "ipapi.is"),
];

fn source_index(source: &str) -> usize {
    SOURCES
        .iter()
        .position(|(s, _)| *s == source)
        .unwrap_or(SOURCES.len())
}

fn source_label(source: &str) -> &'static str {
    SOURCES
        .get(source_index(source))
        .map(|(_, l)| *l)
        .unwrap_or("")
}

const QUALITY_FLAGS: [&str; 4] = ["Tor", "滥用记录", "VPN", "代理"];

#[derive(Default)]
struct Raised {
    proxy: bool,
    vpn: bool,
    tor: bool,
    abuser: bool,
}

/// `IpQualityExt.level`: Tor or an abuser is risky, hosting is normal, the rest good.
fn quality(
    source: &str,
    kind: Option<&'static str>,
    inferred: bool,
    org: Option<String>,
    asn: Option<i64>,
    raised: Raised,
) -> Result<Quality, SourceStatus> {
    let kind = kind.ok_or(SourceStatus::NoType)?;
    let level = if raised.tor || raised.abuser {
        3
    } else if kind == "hosting" {
        2
    } else {
        1
    };
    let [tor, abuser, vpn, proxy] = QUALITY_FLAGS;
    let flags = [
        (raised.tor, tor),
        (raised.abuser, abuser),
        (raised.vpn, vpn),
        (raised.proxy, proxy),
    ]
    .into_iter()
    .filter_map(|(on, label)| on.then_some(label))
    .collect();
    Ok(Quality {
        org: org.unwrap_or_default(),
        kind: type_label(kind).into(),
        level,
        inferred,
        asn,
        source: source_label(source),
        flags,
    })
}

/// `_asn`: a number, or the first run of digits in "AS13335 Example".
fn asn(value: Option<&Value>) -> Option<i64> {
    let n = match value? {
        Value::Number(n) => n.as_i64()?,
        Value::String(s) => {
            let digits: String = s
                .chars()
                .skip_while(|c| !c.is_ascii_digit())
                .take_while(char::is_ascii_digit)
                .collect();
            digits.parse().ok()?
        }
        _ => return None,
    };
    (n != 0).then_some(n)
}

fn obj<'a>(json: &'a Value, key: &str) -> &'a Value {
    json.get(key)
        .filter(|v| v.is_object())
        .unwrap_or(&Value::Null)
}
fn flag(json: &Value, key: &str) -> bool {
    json.get(key).and_then(Value::as_bool).unwrap_or(false)
}
fn text(json: &Value, key: &str) -> Option<String> {
    json.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

/// `lookupIpQuality`'s sources, in `_waves` order.
pub const QUALITY_WAVES: &[&[&str]] = &[
    &["identMe", "ipApiCom", "ipQuery"],
    &["ipLocate"],
    &["ipApiIs"],
    &["proxyCheck"],
];

fn quality_url(source: &str, ip: &str) -> String {
    match source {
        "identMe" => "https://ident.me/json".into(),
        // ip-api.com serves HTTPS only on its paid plan.
        "ipApiCom" => {
            format!("http://ip-api.com/json/{ip}?fields=status,isp,org,as,mobile,proxy,hosting")
        }
        "ipQuery" => format!("https://api.ipquery.io/{ip}?format=json"),
        "ipLocate" => format!("https://iplocate.io/api/lookup/{ip}"),
        "proxyCheck" => format!("https://proxycheck.io/v3/{ip}"),
        _ => format!("https://api.ipapi.is/?q={ip}"),
    }
}

/// `_parse`: what each source says about `ip`.
pub fn parse_quality(source: &str, ip: &str, json: &Value) -> Result<Quality, SourceStatus> {
    match source {
        "identMe" => {
            if json.get("ip").and_then(Value::as_str) != Some(ip) {
                return Err(SourceStatus::IpMismatch);
            }
            quality(
                source,
                declared_type(json.get("type")),
                false,
                text(json, "aso"),
                asn(json.get("asn")),
                Raised::default(),
            )
        }
        "ipApiCom" => {
            if json.get("status").and_then(Value::as_str) != Some("success") {
                return Err(SourceStatus::Failed);
            }
            let t = pick_type(flag(json, "hosting"), flag(json, "mobile"), None);
            quality(
                source,
                Some(t.unwrap_or("residential")),
                t.is_none(),
                text(json, "org").or_else(|| text(json, "isp")),
                asn(json.get("as")),
                Raised {
                    proxy: flag(json, "proxy"),
                    ..Default::default()
                },
            )
        }
        "ipQuery" => {
            let (risk, isp) = (obj(json, "risk"), obj(json, "isp"));
            let t = pick_type(flag(risk, "is_datacenter"), flag(risk, "is_mobile"), None);
            quality(
                source,
                Some(t.unwrap_or("residential")),
                t.is_none(),
                text(isp, "org").or_else(|| text(isp, "isp")),
                asn(isp.get("asn")),
                Raised {
                    proxy: flag(risk, "is_proxy"),
                    vpn: flag(risk, "is_vpn"),
                    tor: flag(risk, "is_tor"),
                    abuser: false,
                },
            )
        }
        "ipLocate" => {
            let (privacy, company, asn_obj) =
                (obj(json, "privacy"), obj(json, "company"), obj(json, "asn"));
            let declared =
                declared_type(company.get("type")).or_else(|| declared_type(asn_obj.get("type")));
            quality(
                source,
                pick_type(flag(privacy, "is_hosting"), false, declared),
                false,
                text(company, "name").or_else(|| text(asn_obj, "name")),
                asn(asn_obj.get("asn")),
                Raised {
                    proxy: flag(privacy, "is_proxy"),
                    vpn: flag(privacy, "is_vpn"),
                    tor: flag(privacy, "is_tor"),
                    abuser: flag(privacy, "is_abuser"),
                },
            )
        }
        "proxyCheck" => {
            let status = json.get("status").and_then(Value::as_str);
            if status == Some("denied") {
                return Err(SourceStatus::RateLimited);
            }
            if status != Some("ok") && status != Some("warning") {
                return Err(SourceStatus::Failed);
            }
            let result = obj(json, ip);
            let (network, detections) = (obj(result, "network"), obj(result, "detections"));
            let nt = network.get("type").and_then(Value::as_str);
            let declared = match nt {
                Some("Residential") => Some("residential"),
                Some("Business") => Some("business"),
                _ => None,
            };
            quality(
                source,
                pick_type(
                    flag(detections, "hosting") || nt == Some("Hosting"),
                    nt == Some("Wireless"),
                    declared,
                ),
                false,
                text(network, "organisation"),
                asn(network.get("asn")),
                Raised {
                    proxy: flag(detections, "proxy"),
                    vpn: flag(detections, "vpn"),
                    tor: flag(detections, "tor"),
                    abuser: false,
                },
            )
        }
        _ => {
            let (company, asn_obj) = (obj(json, "company"), obj(json, "asn"));
            let declared =
                declared_type(company.get("type")).or_else(|| declared_type(asn_obj.get("type")));
            quality(
                source,
                pick_type(
                    flag(json, "is_datacenter"),
                    flag(json, "is_mobile"),
                    declared,
                ),
                false,
                text(company, "name").or_else(|| text(asn_obj, "org")),
                asn(asn_obj.get("asn")),
                Raised {
                    proxy: flag(json, "is_proxy"),
                    vpn: flag(json, "is_vpn"),
                    tor: flag(json, "is_tor"),
                    abuser: flag(json, "is_abuser"),
                },
            )
        }
    }
}

/// `_query`: 429 is rate limited, any other status but 200 a failure.
fn query_quality(agent: &ureq::Agent, source: &str, ip: &str) -> Result<Quality, SourceStatus> {
    let mut res = agent
        .get(&quality_url(source, ip))
        .call()
        .map_err(|e| match e {
            ureq::Error::Timeout(_) => SourceStatus::Timeout,
            _ => SourceStatus::Failed,
        })?;
    match res.status().as_u16() {
        200 => {}
        429 => return Err(SourceStatus::RateLimited),
        _ => return Err(SourceStatus::Failed),
    }
    let body = res
        .body_mut()
        .read_to_string()
        .map_err(|_| SourceStatus::Failed)?;
    let json = serde_json::from_str(&body).map_err(|_| SourceStatus::Failed)?;
    parse_quality(source, ip, &json)
}

/// `lookupIpQuality`: asks the sources wave by wave (a later wave starts after a
/// one-second hedge or once the earlier ones have all answered). The first stated type
/// wins; an inferred one only stands in when no source states a type.
const QUALITY_MAX_AGE: u64 = 3 * 24 * 3600;
pub const QUALITY_FILE: &str = "ip_quality.json";
const QUALITY_FAILURE_COOLDOWN: u64 = 5 * 60;

/// `ipQualityProvider`'s stored records, by address.
#[derive(Default)]
pub struct QualityCache {
    entries: std::collections::HashMap<String, (Result<Quality, QualityFailures>, u64)>,
}

impl QualityCache {
    pub fn get(&self, ip: &str, now: u64) -> Option<Result<Quality, QualityFailures>> {
        let (answer, at) = self.entries.get(ip)?;
        let age = if answer.is_ok() {
            QUALITY_MAX_AGE
        } else {
            QUALITY_FAILURE_COOLDOWN
        };
        (now < at + age).then(|| answer.clone())
    }

    pub fn put(&mut self, ip: &str, answer: Result<Quality, QualityFailures>, now: u64) {
        self.entries.retain(|_, (a, at)| {
            now < *at
                + if a.is_ok() {
                    QUALITY_MAX_AGE
                } else {
                    QUALITY_FAILURE_COOLDOWN
                }
        });
        self.entries.insert(ip.to_string(), (answer, now));
    }

    /// `IpQualitiesDao`: the answers found, kept across runs; a failure only cools down here.
    pub fn to_json(&self) -> Value {
        let found = self.entries.iter().filter_map(|(ip, (answer, at))| {
            let q = answer.as_ref().ok()?;
            let record = serde_json::json!({
                "org": q.org, "kind": q.kind, "level": q.level, "inferred": q.inferred,
                "asn": q.asn, "source": q.source, "flags": q.flags, "checkedAt": at,
            });
            Some((ip.clone(), record))
        });
        Value::Object(found.collect())
    }

    pub fn from_json(json: &Value) -> QualityCache {
        let known = |label: &str, all: &[&'static str]| all.iter().copied().find(|l| *l == label);
        let labels: Vec<&'static str> = SOURCES.iter().map(|(_, l)| *l).collect();
        let records = json.as_object().into_iter().flatten();
        let entries = records.filter_map(|(ip, r)| {
            let quality = Quality {
                org: r.get("org")?.as_str()?.to_string(),
                kind: r.get("kind")?.as_str()?.to_string(),
                level: r.get("level")?.as_i64()? as i32,
                inferred: r.get("inferred")?.as_bool()?,
                asn: r.get("asn").and_then(Value::as_i64),
                source: known(r.get("source")?.as_str()?, &labels).unwrap_or(""),
                flags: r
                    .get("flags")?
                    .as_array()?
                    .iter()
                    .filter_map(|f| known(f.as_str()?, &QUALITY_FLAGS))
                    .collect(),
            };
            let at = r.get("checkedAt")?.as_u64()?;
            Some((ip.clone(), (Ok(quality), at)))
        });
        QualityCache {
            entries: entries.collect(),
        }
    }
}

/// The quality of `ip`, from the cache unless `refresh` (an invalidate) asks the sources again.
pub fn cached_quality(
    ip: &str,
    refresh: bool,
    file: &std::path::Path,
) -> Result<Quality, QualityFailures> {
    use crate::panics::LockExt;
    static CACHE: std::sync::OnceLock<std::sync::Mutex<QualityCache>> = std::sync::OnceLock::new();
    let cache = CACHE.get_or_init(|| {
        let stored = std::fs::read(file)
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .unwrap_or_default();
        std::sync::Mutex::new(QualityCache::from_json(&stored))
    });
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if !refresh {
        if let Some(answer) = cache.locked().get(ip, now) {
            return answer;
        }
    }
    let answer = lookup_quality(ip);
    let json = {
        let mut cache = cache.locked();
        cache.put(ip, answer.clone(), now);
        cache.to_json()
    };
    if answer.is_ok() {
        let _ = std::fs::write(file, json.to_string());
    }
    answer
}

pub fn lookup_quality(ip: &str) -> Result<Quality, QualityFailures> {
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    let agent: ureq::Agent = crate::profile::app_agent("")
        .timeout_global(Some(Duration::from_secs(8)))
        .http_status_as_error(false)
        .build()
        .into();
    let (tx, rx) = mpsc::channel::<(&'static str, Result<Quality, SourceStatus>)>();
    let mut fallback: Option<Quality> = None;
    let mut failures: Vec<(&'static str, SourceStatus)> = Vec::new();
    let mut in_flight = 0usize;
    let mut wave = 0usize;
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if wave < QUALITY_WAVES.len() {
            for source in QUALITY_WAVES[wave] {
                let (tx, agent, ip) = (tx.clone(), agent.clone(), ip.to_string());
                in_flight += 1;
                std::thread::spawn(move || {
                    let _ = tx.send((source, query_quality(&agent, source, &ip)));
                });
            }
            wave += 1;
        }
        let hedge = Instant::now() + Duration::from_secs(1);
        loop {
            if in_flight == 0 {
                break;
            }
            let until = if wave < QUALITY_WAVES.len() {
                hedge
            } else {
                deadline
            };
            let now = Instant::now();
            if now >= until {
                break;
            }
            match rx.recv_timeout(until - now) {
                Ok((source, answer)) => {
                    in_flight -= 1;
                    match answer {
                        Ok(q) if !q.inferred => return Ok(q),
                        Ok(q) => {
                            fallback.get_or_insert(q);
                        }
                        Err(status) => failures.push((source, status)),
                    }
                }
                Err(_) => break,
            }
        }
        if wave >= QUALITY_WAVES.len() && (in_flight == 0 || Instant::now() >= deadline) {
            if let Some(q) = fallback {
                return Ok(q);
            }
            failures.sort_by_key(|(source, _)| source_index(source));
            return Err(failures
                .into_iter()
                .map(|(source, status)| (source_label(source), status))
                .collect());
        }
    }
}

/// "50.6 KB/s" as its figure and its unit.
pub fn split_unit(text: &str) -> (String, String) {
    match text.split_once(' ') {
        Some((v, u)) => (v.to_string(), u.to_string()),
        None => (text.to_string(), String::new()),
    }
}

/// `runTime` as FlClash writes it: HH:MM:SS.
pub fn run_time(secs: u64) -> String {
    format!("{:02}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
}

pub fn run_elapsed(started_ms: i64, now_ms: i64) -> Option<std::time::Duration> {
    if started_ms <= 0 || now_ms < started_ms {
        return None;
    }
    Some(std::time::Duration::from_millis(
        (now_ms - started_ms) as u64,
    ))
}

/// The speed history a card's chart draws, newest last.
pub const HISTORY: usize = 30;
const MIN_SCALE: f64 = 8.0 * 1024.0;

/// The chart's line and the area under it, in a 100 by 20 box (`_minSpeedScale` keeps a
/// quiet line low).
pub fn sparkline(samples: &VecDeque<i64>) -> (String, String) {
    if samples.len() < 2 {
        return (
            "M0 19 L100 19".into(),
            "M0 20 L0 19 L100 19 L100 20 Z".into(),
        );
    }
    let max = samples.iter().copied().max().unwrap_or(0).max(0) as f64;
    let scale = max.max(MIN_SCALE);
    let step = 100.0 / (HISTORY - 1) as f64;
    let start = (HISTORY - samples.len()) as f64 * step;
    let points: Vec<(f64, f64)> = samples
        .iter()
        .enumerate()
        .map(|(i, v)| {
            (
                start + i as f64 * step,
                19.0 - (*v).max(0) as f64 / scale * 16.0,
            )
        })
        .collect();
    let mut line = String::new();
    for (i, (x, y)) in points.iter().enumerate() {
        line.push_str(&format!("{}{x:.1} {y:.1} ", if i == 0 { "M" } else { "L" }));
    }
    let (first, last) = (points[0].0, points[points.len() - 1].0);
    let fill = format!(
        "M{first:.1} 20 L{} L{last:.1} 20 Z",
        line.trim_start_matches('M').trim_end()
    );
    (line.trim_end().to_string(), fill)
}

/// The address this device has on its own network (`localIp`): the source a UDP socket
/// would use toward the internet, which sends nothing.
pub fn local_ip() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    let ip = socket.local_addr().ok()?.ip();
    (!ip.is_unspecified()).then(|| ip.to_string())
}

/// This process's resident memory in bytes, from /proc (the Core's too, when they share it).
pub fn resident_memory() -> Option<i64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmRSS:"))?;
    let kb: i64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

/// The resident parts of `/proc/self/status`, with PSS from `/proc/self/smaps_rollup`,
/// which has no per-kind RSS. Concord reports only the process RSS,
/// and in one process with the UI the app cannot tell its memory from the Core's, so the
/// card splits the process by kind of memory instead.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcessMemory {
    pub rss: i64,
    pub pss: i64,
    pub anon: i64,
    pub file: i64,
    pub shmem: i64,
    pub swap: i64,
    /// `smaps_rollup`'s proportional parts (Linux 5.x+); zero where the kernel has none.
    pub pss_anon: i64,
    pub pss_file: i64,
    pub pss_shmem: i64,
    pub swap_pss: i64,
}

impl ProcessMemory {
    pub fn parse(status: &str, rollup: &str) -> Option<ProcessMemory> {
        let field = |text: &str, name: &str| -> Option<i64> {
            let rest = text.lines().find_map(|l| l.strip_prefix(name))?;
            let kb: i64 = rest.split_whitespace().next()?.parse().ok()?;
            Some(kb * 1024)
        };
        Some(ProcessMemory {
            rss: field(status, "VmRSS:")?,
            pss: field(rollup, "Pss:").unwrap_or(0),
            anon: field(status, "RssAnon:")?,
            file: field(status, "RssFile:").unwrap_or(0),
            shmem: field(status, "RssShmem:").unwrap_or(0),
            swap: field(status, "VmSwap:").unwrap_or(0),
            pss_anon: field(rollup, "Pss_Anon:").unwrap_or(0),
            pss_file: field(rollup, "Pss_File:").unwrap_or(0),
            pss_shmem: field(rollup, "Pss_Shmem:").unwrap_or(0),
            swap_pss: field(rollup, "SwapPss:").unwrap_or(0),
        })
    }

    pub fn read() -> Option<ProcessMemory> {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let rollup = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
        Self::parse(&status, &rollup)
    }

    /// `parse`, or the resident size alone where the kernel (before 4.5) has no `RssAnon`.
    pub fn parse_whole(status: &str, rollup: &str) -> Option<ProcessMemory> {
        Self::parse(status, rollup).or_else(|| {
            let rest = status.lines().find_map(|l| l.strip_prefix("VmRSS:"))?;
            let kb: i64 = rest.split_whitespace().next()?.parse().ok()?;
            Some(ProcessMemory {
                rss: kb * 1024,
                ..Default::default()
            })
        })
    }

    pub fn read_whole() -> Option<ProcessMemory> {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let rollup = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
        Self::parse_whole(&status, &rollup)
    }

    /// What the split card counts for the process: its proportional share (PSS), so the
    /// libraries both processes map are not counted twice; the resident size where the
    /// kernel gives no PSS.
    pub fn figure(&self) -> i64 {
        if self.pss > 0 {
            self.pss
        } else {
            self.rss
        }
    }

    /// The process by kind of memory, in the measure [ProcessMemory::figure] counts.
    pub fn figure_rows(&self) -> Vec<(&'static str, i64)> {
        let proportional = self.pss > 0 && self.pss_anon + self.pss_file + self.pss_shmem > 0;
        if !proportional {
            return self.rows();
        }
        [
            ("匿名内存（堆与栈）", self.pss_anon),
            ("共享内存（图形缓冲）", self.pss_shmem),
            ("文件映射（代码与字体）", self.pss_file),
            ("已交换", self.swap_pss),
        ]
        .into_iter()
        .filter(|(_, b)| *b > 0)
        .collect()
    }

    /// The heap, stacks and shared buffers of the app and the Core together.
    pub fn working(&self) -> i64 {
        self.anon + self.shmem
    }

    pub fn rows(&self) -> Vec<(&'static str, i64)> {
        [
            ("匿名内存（堆与栈）", self.anon),
            ("共享内存（图形缓冲）", self.shmem),
            ("文件映射（代码与字体）", self.file),
            ("已交换", self.swap),
        ]
        .into_iter()
        .filter(|(_, b)| *b > 0)
        .collect()
    }

    pub fn estimate_text(&self) -> String {
        let mut text =
            "应用和内核在同一进程中运行，系统不区分两者，这里按内存类型拆分。".to_string();
        if self.pss > 0 {
            text.push_str(&format!(
                "按比例计算（PSS）约 {}，接近系统设置中显示的数值。",
                crate::size(self.pss)
            ));
        }
        text
    }
}

/// `CoreMemoryStats` from `core.stats`: its `rss`, and the runtime figures when it reports them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoreMemory {
    pub rss: i64,
    pub heap_inuse: i64,
    pub heap_idle: i64,
    pub stack_inuse: i64,
    pub runtime_other: i64,
}

impl CoreMemory {
    pub fn parse(v: &Value) -> CoreMemory {
        let int = |k: &str| v.get(k).and_then(Value::as_i64).unwrap_or(0);
        CoreMemory {
            rss: int("rss"),
            heap_inuse: int("heap-inuse"),
            heap_idle: int("heap-idle"),
            stack_inuse: int("stack-inuse"),
            runtime_other: int("runtime-other"),
        }
    }

    pub fn runtime_total(&self) -> i64 {
        self.heap_inuse + self.heap_idle + self.stack_inuse + self.runtime_other
    }
}

/// `MemorySnapshot`; `core` is None while the Core is not connected.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemorySnapshot {
    pub app: i64,
    pub core_total: i64,
    pub core: Option<CoreMemory>,
    pub core_in_process: bool,
}

impl MemorySnapshot {
    /// `resolve`: a Core in the app's process (Android) is carved out of the process RSS.
    pub fn resolve(rss: i64, core: Option<CoreMemory>, core_in_process: bool) -> MemorySnapshot {
        let Some(core) = core else {
            return MemorySnapshot {
                app: rss,
                core_in_process,
                ..Default::default()
            };
        };
        if core_in_process {
            let runtime = core.runtime_total();
            return MemorySnapshot {
                app: (rss - runtime).max(0),
                core_total: runtime,
                core: Some(core),
                core_in_process,
            };
        }
        MemorySnapshot {
            app: rss,
            core_total: core.rss,
            core: Some(core),
            core_in_process,
        }
    }

    pub fn total(&self) -> i64 {
        self.app + self.core_total
    }

    /// `_MemorySummary`: whether 内核 has a part, and the app's share of the bar.
    pub fn summary_parts(&self) -> (bool, f32) {
        let core_shown = !self.core_in_process || self.core_total > 0;
        let total = self.total();
        let ratio = if !core_shown || total <= 0 {
            1.0
        } else {
            self.app as f32 / total as f32
        };
        (core_shown, ratio)
    }

    /// `_coreItems`: None reads 内核未运行; an empty list leaves the 内核 section out.
    pub fn core_rows(&self) -> Option<Vec<(&'static str, i64)>> {
        let core = self.core?;
        let runtime = core.runtime_total();
        let other = (self.core_total - runtime).max(0);
        let rows = [
            ("堆内存使用中", core.heap_inuse),
            ("堆内存空闲", core.heap_idle),
            ("协程栈", core.stack_inuse),
            ("运行时开销", core.runtime_other),
            (
                if runtime > 0 {
                    "其他"
                } else {
                    "常驻内存"
                },
                other,
            ),
        ];
        Some(rows.into_iter().filter(|(_, b)| *b > 0).collect())
    }

    pub fn estimate_text(&self) -> &'static str {
        if self.core_in_process && self.core_total > 0 {
            "内核与应用运行在同一进程，内核部分按运行时统计估算，其余计入应用及共享内存。"
        } else {
            "基于进程常驻内存估算，可能与系统显示的数值不同。"
        }
    }
}

/// The memory card with the Core in a process of its own (`:core`): the UI's process and the
/// Core's, each as it reads its own `/proc/self`. `core` is None while `:core` does not answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SplitMemory {
    pub ui: ProcessMemory,
    pub core: Option<ProcessMemory>,
}

/// The card's names for the two parts.
pub const UI_PART: &str = "界面";
pub const CORE_PART: &str = "内核服务";

impl SplitMemory {
    pub fn ui_bytes(&self) -> i64 {
        self.ui.figure()
    }

    pub fn core_bytes(&self) -> i64 {
        self.core.map_or(0, |c| c.figure())
    }

    pub fn total(&self) -> i64 {
        self.ui_bytes() + self.core_bytes()
    }

    /// The UI's share of the bar: all of it while the Core's process is not there.
    pub fn ui_ratio(&self) -> f32 {
        let total = self.total();
        if total <= 0 {
            return 1.0;
        }
        (self.ui_bytes() as f64 / total as f64).clamp(0.0, 1.0) as f32
    }

    pub fn proportional(&self) -> bool {
        self.ui.pss > 0 && self.core.is_none_or(|c| c.pss > 0)
    }

    pub fn estimate_text(&self) -> String {
        let mut text = format!(
            "「{UI_PART}」是界面进程；「{CORE_PART}」是单独的 :core 进程，包含 VPN 服务、后台 agent 与 concord 内核，三者同在一个进程中，无法再细分。"
        );
        if self.core.is_none() {
            text.push_str("内核服务当前未运行。");
        }
        text.push_str(if self.proportional() {
            "数值按比例计算（PSS），两进程共用的系统库按比例分摊，接近系统设置中显示的数值。"
        } else {
            "数值为常驻内存，两进程共用的系统库会重复计入，可能高于系统显示的数值。"
        });
        text
    }
}

/// FlClash resets the Core's traffic once a run it started has stopped, not when the app
/// first learns the service is stopped.
pub fn stop_resets_traffic(previous: &str) -> bool {
    matches!(previous, "STARTED" | "STOPPING")
}

/// The profile card's usage line: "42%" and "42.0 GB / 100.0 GB" with the share used.
pub fn usage(used: i64, total: i64) -> Option<(String, String, f32)> {
    if total <= 0 {
        return None;
    }
    let ratio = (used as f64 / total as f64).clamp(0.0, 1.0);
    Some((
        format!("{}%", (ratio * 100.0).round() as i64),
        format!("{} / {}", crate::size(used), crate::size(total)),
        ratio as f32,
    ))
}

/// `ServiceFaultL10n`: "混合端口 127.0.0.1:7890" over the reason, for each fault in an
/// `engine.state` answer.
pub fn service_faults(engine: &serde_json::Value) -> Vec<String> {
    let Some(faults) = engine.get("faults").and_then(|f| f.as_array()) else {
        return Vec::new();
    };
    faults
        .iter()
        .map(|f| {
            let get = |k: &str| f.get(k).and_then(|v| v.as_str()).unwrap_or("");
            let name = match get("service") {
                "mixed" => "混合端口",
                "http" => "HTTP端口",
                "socks" => "Socks端口",
                "redir" => "Redir端口",
                "tproxy" => "Tproxy端口",
                "tun" => "虚拟网卡",
                "dns" => "DNS 服务器",
                "mesh" => "Tailscale",
                "listener" => "入站",
                _ => "其他",
            };
            let label = [name, get("name"), get("address")]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let reason = match get("reason") {
                "address_in_use" => "地址已被占用。",
                "address_not_available" => "本机没有这个地址。",
                "permission_denied" => "没有权限。",
                _ => get("message"),
            };
            format!("{label}\n{reason}")
        })
        .collect()
}

/// `profileStatsOf`: groups, proxies (with those the proxy providers bring), rules and
/// providers, from `profile.inspect` and `provider.list`.
pub fn profile_stats(inspect: &serde_json::Value, providers: &[serde_json::Value]) -> [i64; 4] {
    let n = |k: &str| inspect.get(k).and_then(|v| v.as_i64()).unwrap_or(0);
    let provided: i64 = providers
        .iter()
        .filter(|p| p.get("type").and_then(|t| t.as_str()) != Some("rule"))
        .map(|p| p.get("count").and_then(|c| c.as_i64()).unwrap_or(0))
        .sum();
    [
        n("proxyGroups"),
        n("proxies") + provided,
        n("rules"),
        providers.len() as i64,
    ]
}

/// `ProfileDetailSheet`'s 扩展脚本: 无 when the profile names no script or it is gone.
pub fn script_label(scripts: &[crate::items::Script], script_id: Option<&str>) -> String {
    script_id
        .and_then(|id| scripts.iter().find(|s| s.id == id))
        .map_or_else(|| "无".to_string(), |s| s.label.clone())
}

/// `_handleRelease`'s banner: what was freed, else that memory was released.
pub fn released_text(before: i64, after: i64) -> String {
    let freed = (before - after).max(0);
    if freed > 0 {
        format!("已释放 {}", crate::size(freed))
    } else {
        "内存已释放".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn run_time_counts_from_the_service_start() {
        assert_eq!(
            run_elapsed(1_000, 4_500).map(|d| d.as_millis()),
            Some(3_500)
        );
        assert_eq!(run_elapsed(0, 4_500), None);
        assert_eq!(run_elapsed(5_000, 4_500), None);
    }

    #[test]
    fn ip_sources_read() {
        assert_eq!(
            parse_ip(IP_SOURCES[0], "fl=1\nip=203.0.113.42\nloc=US\n"),
            Some(("203.0.113.42".into(), "US".into()))
        );
        assert_eq!(
            parse_ip(IP_SOURCES[2], r#"{"ip":"1.2.3.4","country":"JP"}"#),
            Some(("1.2.3.4".into(), "JP".into()))
        );
        assert_eq!(
            parse_ip(
                IP_SOURCES[6],
                r#"{"ip":"1.2.3.4","location":{"country_code":"HK"}}"#
            ),
            Some(("1.2.3.4".into(), "HK".into()))
        );
        assert_eq!(parse_ip(IP_SOURCES[1], "nope"), None);
    }

    #[test]
    fn quality_reads_sources() {
        let q = parse_quality("ipApiCom", "1.2.3.4", &json!({"status": "success", "org": "Example Broadband", "hosting": false, "mobile": false, "proxy": true})).unwrap();
        assert_eq!((q.kind.as_str(), q.level, q.inferred), ("住宅", 1, true));
        let q = parse_quality(
            "ipApiCom",
            "1.2.3.4",
            &json!({"status": "success", "org": "", "isp": "Cloud", "hosting": true}),
        )
        .unwrap();
        assert_eq!(
            (q.org.as_str(), q.kind.as_str(), q.level, q.inferred),
            ("Cloud", "机房", 2, false)
        );
        assert_eq!(
            parse_quality("ipApiCom", "1.2.3.4", &json!({"status": "fail"})),
            Err(SourceStatus::Failed)
        );
        let q = parse_quality(
            "identMe",
            "1.2.3.4",
            &json!({"ip": "1.2.3.4", "type": "hosting", "aso": "CLOUDFLARENET"}),
        )
        .unwrap();
        assert_eq!((q.kind.as_str(), q.level), ("机房", 2));
        assert_eq!(
            parse_quality(
                "identMe",
                "1.2.3.4",
                &json!({"ip": "9.9.9.9", "type": "hosting"})
            ),
            Err(SourceStatus::IpMismatch)
        );
        let q = parse_quality("ipApiIs", "1.2.3.4", &json!({"is_datacenter": false, "is_tor": true, "company": {"type": "isp", "name": "Home"}})).unwrap();
        assert_eq!((q.kind.as_str(), q.level), ("住宅", 3));
        let q = parse_quality(
            "proxyCheck",
            "1.2.3.4",
            &json!({"status": "ok", "1.2.3.4": {"network": {"type": "Wireless"}}}),
        )
        .unwrap();
        assert_eq!(q.kind, "移动网络");
        assert_eq!(
            parse_quality(
                "ipLocate",
                "1.2.3.4",
                &json!({"privacy": {}, "company": {}})
            ),
            Err(SourceStatus::NoType)
        );
        let q = parse_quality("ipLocate", "1.2.3.4", &json!({"privacy": {"is_vpn": true, "is_abuser": true, "is_proxy": true}, "company": {"type": "isp", "name": "Home"}, "asn": {"asn": "AS64500"}})).unwrap();
        assert_eq!(q.flags, ["滥用记录", "VPN", "代理"]);
        assert_eq!((q.level, q.asn, q.source), (3, Some(64500), "iplocate.io"));
        let q = parse_quality(
            "ipQuery",
            "1.2.3.4",
            &json!({"risk": {"is_tor": true}, "isp": {"asn": 0}}),
        )
        .unwrap();
        assert_eq!((q.flags.clone(), q.asn), (vec!["Tor"], None));
        assert_eq!(
            parse_quality("proxyCheck", "1.2.3.4", &json!({"status": "denied"})),
            Err(SourceStatus::RateLimited)
        );
        assert_eq!(SourceStatus::IpMismatch.label(), "出站 IP 不一致");
    }

    #[test]
    fn only_a_stopped_run_resets_traffic() {
        assert!(stop_resets_traffic("STARTED"));
        assert!(stop_resets_traffic("STOPPING"));
        assert!(!stop_resets_traffic(""));
        assert!(!stop_resets_traffic("OFFLINE"));
    }

    #[test]
    fn the_memory_card_splits_its_bar_once_the_core_reports() {
        let alone = MemorySnapshot::resolve(100, None, true);
        assert_eq!(alone.summary_parts(), (false, 1.0));
        let split = MemorySnapshot {
            app: 30,
            core_total: 10,
            core_in_process: true,
            ..Default::default()
        };
        assert_eq!(split.summary_parts(), (true, 0.75));
        let apart = MemorySnapshot::resolve(0, None, false);
        assert_eq!(apart.summary_parts(), (true, 1.0));
    }

    #[test]
    fn the_process_splits_by_kind_of_memory() {
        let status = "Name:\tseasoncat\nVmRSS:\t  320000 kB\nRssAnon:\t  180000 kB\nRssFile:\t  100000 kB\nRssShmem:\t   40000 kB\nVmSwap:\t       0 kB\n";
        let rollup = "55d0000000-7fff [rollup]\nRss:              320000 kB\nPss:              250000 kB\nPss_Anon:         150000 kB\nSwap:                  0 kB\n";
        let m = ProcessMemory::parse(status, rollup).unwrap();
        assert_eq!(m.pss, 250000 * 1024);
        assert_eq!(
            (m.rss, m.anon, m.file, m.shmem),
            (320000 * 1024, 180000 * 1024, 100000 * 1024, 40000 * 1024)
        );
        assert_eq!(m.working(), 220000 * 1024);
        assert_eq!(m.rows().len(), 3);
        assert!(m.estimate_text().contains("PSS"));
        assert!(ProcessMemory::parse("VmRSS: 1 kB\n", "").is_none());
        let whole = ProcessMemory::parse_whole("VmRSS: 1 kB\n", "").unwrap();
        assert_eq!(
            (whole.rss, whole.figure(), whole.rows().len()),
            (1024, 1024, 0)
        );
        assert_eq!(ProcessMemory::parse(status, "").unwrap().pss, 0);
    }

    #[test]
    fn the_split_card_counts_each_process_once() {
        let status = "VmRSS:\t  300 kB\nRssAnon:\t  200 kB\nRssFile:\t  100 kB\n";
        let rollup = "Pss:  120 kB\nPss_Anon:  90 kB\nPss_File:  30 kB\nSwapPss:  0 kB\n";
        let ui = ProcessMemory::parse(status, rollup).unwrap();
        assert_eq!(ui.figure(), 120 * 1024);
        assert_eq!(
            ui.figure_rows(),
            vec![
                ("匿名内存（堆与栈）", 90 * 1024),
                ("文件映射（代码与字体）", 30 * 1024)
            ]
        );
        let rss_only = ProcessMemory::parse(status, "").unwrap();
        assert_eq!(rss_only.figure(), 300 * 1024);
        assert_eq!(rss_only.figure_rows(), rss_only.rows());
        let alone = SplitMemory { ui, core: None };
        assert_eq!((alone.total(), alone.ui_ratio()), (120 * 1024, 1.0));
        assert!(alone.estimate_text().contains("未运行"));
        let both = SplitMemory {
            ui,
            core: Some(ProcessMemory {
                pss: 360 * 1024,
                ..ui
            }),
        };
        assert_eq!(both.total(), 480 * 1024);
        assert_eq!(both.ui_ratio(), 0.25);
        assert!(both.proportional() && both.estimate_text().contains("concord"));
        let mixed = SplitMemory {
            ui,
            core: Some(rss_only),
        };
        assert!(!mixed.proportional() && mixed.estimate_text().contains("常驻内存"));
    }

    #[test]
    fn memory_follows_flclash_rs() {
        let none = MemorySnapshot::resolve(100, None, true);
        assert_eq!((none.app, none.total(), none.core_rows()), (100, 100, None));
        let rss_only =
            MemorySnapshot::resolve(100, Some(CoreMemory::parse(&json!({"rss": 60}))), true);
        assert_eq!((rss_only.app, rss_only.core_total), (100, 0));
        assert_eq!(rss_only.core_rows(), Some(vec![]));
        assert!(rss_only.estimate_text().starts_with("基于"));
        let core = CoreMemory {
            heap_inuse: 10,
            stack_inuse: 5,
            ..Default::default()
        };
        let shared = MemorySnapshot::resolve(100, Some(core), true);
        assert_eq!((shared.app, shared.core_total), (85, 15));
        assert_eq!(
            shared.core_rows(),
            Some(vec![("堆内存使用中", 10), ("协程栈", 5)])
        );
        assert!(shared.estimate_text().starts_with("内核与应用"));
        let apart = MemorySnapshot::resolve(100, Some(CoreMemory { rss: 40, ..core }), false);
        assert_eq!((apart.app, apart.total()), (100, 140));
        assert_eq!(
            apart.core_rows(),
            Some(vec![("堆内存使用中", 10), ("协程栈", 5), ("其他", 25)])
        );
    }

    #[test]
    fn figures_read_like_flclash() {
        assert_eq!(split_unit("50.6 KB/s"), ("50.6".into(), "KB/s".into()));
        assert_eq!(run_time(7_977), "02:12:57");
        assert_eq!(usage(42, 100).unwrap().0, "42%");
        assert!(usage(1, 0).is_none());
        let mut s = VecDeque::new();
        s.push_back(0);
        s.push_back(16 * 1024);
        let (line, fill) = sparkline(&s);
        assert!(line.starts_with("M96.6 19.0 L100.0 3.0"));
        assert!(fill.ends_with("Z"));
    }

    #[test]
    fn request_capture_off_hides_the_stats_card_but_keeps_its_place() {
        let l = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let saved = l(&["status", "stats", "speed", "ip"]);
        assert_eq!(shown(&saved, true), saved);
        assert_eq!(shown(&saved, false), l(&["status", "speed", "ip"]));
        let mut v = saved.clone();
        assert!(edit_shown(&mut v, false, |s| {
            reorder(s, 2, 1);
            true
        }));
        assert_eq!(v, l(&["status", "stats", "ip", "speed"]));
        assert!(!edit_shown(&mut v, false, |_| false));
        assert_eq!(v, l(&["status", "stats", "ip", "speed"]));
        let mut v = saved.clone();
        edit_shown(&mut v, true, |s| {
            reorder(s, 1, 3);
            true
        });
        assert_eq!(v, l(&["status", "speed", "ip", "stats"]));
    }

    #[test]
    fn widgets_keep_the_status_card() {
        let l = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            normalize(&l(&["speed", "x", "speed"])),
            l(&["status", "speed"])
        );
        assert_eq!(normalize(&l(&["ip", "status"])), l(&["ip", "status"]));
        assert!(!removable("status") && removable("ip"));
        let mut v = l(&["a", "b", "c", "d"]);
        reorder(&mut v, 0, 2);
        assert_eq!(v, l(&["b", "c", "a", "d"]));
        reorder(&mut v, 3, 0);
        assert_eq!(v, l(&["d", "b", "c", "a"]));
        reorder(&mut v, 9, 0);
        assert_eq!(v.len(), 4);
        assert_eq!(widget_label(REQUESTS_WIDGET), "连接统计");
        assert_eq!(widget_description("status"), "含启动键，不可移除");
        assert_eq!(widget_description("speed"), "");
    }

    #[test]
    fn services_follow_the_saved_order_and_switches() {
        let ids = |v: Vec<(&str, &str)>| v.iter().map(|(i, _)| i.to_string()).collect::<Vec<_>>();
        let order = vec!["netflix".to_string(), "nope".into(), "google".into()];
        let o = ids(ordered_services(&order));
        assert_eq!(o.len(), SERVICES.len());
        assert_eq!(&o[..3], ["netflix", "google", "github"]);
        let disabled = vec!["netflix".to_string(), "github".into()];
        let e = ids(enabled_services(&order, &disabled));
        assert_eq!(&e[..2], ["google", "youtube"]);
        assert_eq!(e.len(), SERVICES.len() - 2);
        let all: Vec<String> = SERVICES.iter().map(|(i, _)| i.to_string()).collect();
        assert_eq!(enabled_services(&[], &all).len(), SERVICES.len());
        assert_eq!(service_where("JP", "1.2.3.4", "n"), "JP · 1.2.3.4");
        assert_eq!(service_where("", "", "日本 03"), "日本 03");
        assert_eq!(service_where("", "", ""), "—");
    }

    #[test]
    fn service_checks_read_as_the_card_shows_them() {
        assert_eq!(
            service_status(Some("available"), 120, false, false),
            ("120 ms".into(), 0)
        );
        assert_eq!(
            service_status(Some("available"), 0, false, false),
            ("可用".into(), 1)
        );
        assert_eq!(service_status(Some("blocked"), 0, false, false).1, 2);
        assert_eq!(
            service_status(Some("timeout"), 0, false, false),
            ("超时".into(), 3)
        );
        assert_eq!(service_status(None, 0, true, false).0, "加载中…");
        assert_eq!(service_status(None, 0, false, true).0, "检测失败");
        assert_eq!(service_status(None, 0, false, false).0, "待检测");
        assert_eq!(service_dot(Some("coming-soon"), false), 2);
        assert_eq!(service_dot(None, false), 0);
        assert_eq!(service_shown(false, 2), 2);
        assert_eq!(service_shown(true, 1), 2);
        assert_eq!(service_shown(true, 2), 4);
        let ok = |s: &str| (Some(s.to_string()), false);
        assert_eq!(
            service_verdict(&[ok("available"), ok("blocked"), (None, true)]),
            "2 项异常"
        );
        assert_eq!(
            service_verdict(&[ok("available"), ok("available")]),
            "全部可用"
        );
        assert_eq!(service_verdict(&[ok("available"), (None, false)]), "");
    }

    #[test]
    fn counts_group_then_compact() {
        assert_eq!(count(0), "0");
        assert_eq!(count(1234), "1,234");
        assert_eq!(count(99_999), "99,999");
        assert_eq!(count(123_400), "123.4K");
        assert_eq!(count(2_000_000), "2M");
    }

    #[test]
    fn faults_name_the_service_and_reason() {
        let v = serde_json::json!({"state": "running", "faults": [
            {"service": "mixed", "address": "127.0.0.1:7890", "reason": "address_in_use", "message": "x"},
            {"service": "tun", "reason": "other", "message": "no fd"},
            {"service": "listener", "name": "in-1", "address": ":1080", "reason": "permission_denied"},
        ]});
        assert_eq!(
            service_faults(&v),
            vec![
                "混合端口 127.0.0.1:7890\n地址已被占用。",
                "虚拟网卡\nno fd",
                "入站 in-1 :1080\n没有权限。",
            ]
        );
        assert!(service_faults(&serde_json::json!({"state": "running"})).is_empty());
    }

    #[test]
    fn profile_stats_count_provided_proxies() {
        let inspect = serde_json::json!({"proxyGroups": 3, "proxies": 10, "rules": 120});
        let providers = vec![
            serde_json::json!({"name": "a", "type": "proxy", "vehicleType": "HTTP", "count": 5}),
            serde_json::json!({"name": "r", "type": "rule", "vehicleType": "File", "count": 900}),
        ];
        assert_eq!(profile_stats(&inspect, &providers), [3, 15, 120, 2]);
    }

    #[test]
    fn script_label_names_the_profile_script() {
        let scripts = vec![crate::items::Script {
            id: "s1".into(),
            label: "去广告".into(),
            ..Default::default()
        }];
        assert_eq!(script_label(&scripts, Some("s1")), "去广告");
        assert_eq!(script_label(&scripts, Some("gone")), "无");
        assert_eq!(script_label(&scripts, None), "无");
    }

    #[test]
    fn release_reports_what_was_freed() {
        assert_eq!(released_text(100, 200), "内存已释放");
        assert!(released_text(3 << 20, 1 << 20).starts_with("已释放 2"));
    }

    #[test]
    fn quality_answers_keep_three_days_and_failures_five_minutes() {
        let mut c = QualityCache::default();
        c.put("1.1.1.1", Ok(Quality::default()), 100);
        c.put("2.2.2.2", Err(vec![("x", SourceStatus::Timeout)]), 100);
        assert!(c.get("1.1.1.1", 100 + 3 * 24 * 3600 - 1).is_some());
        assert!(c.get("1.1.1.1", 100 + 3 * 24 * 3600).is_none());
        assert!(c.get("2.2.2.2", 100 + 299).unwrap().is_err());
        assert!(c.get("2.2.2.2", 100 + 300).is_none());
        assert!(c.get("3.3.3.3", 100).is_none());
        let found = Quality {
            org: "Example".into(),
            level: 2,
            source: SOURCES[0].1,
            flags: vec!["VPN"],
            ..Default::default()
        };
        c.put("4.4.4.4", Ok(found.clone()), 100);
        let back = QualityCache::from_json(&c.to_json());
        assert_eq!(back.get("4.4.4.4", 100), Some(Ok(found)));
        assert!(back.get("2.2.2.2", 100).is_none());
    }
}
