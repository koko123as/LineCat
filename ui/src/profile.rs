//! Subscription download and the `config.apply` arguments, the minimum FlClash does for
//! them on Android. FlClash: lib/models/profile.dart, lib/common/task.dart (`_makeRealProfileTask`).

use crate::panics::LockExt;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

/// `PackageInfo.ua`: FlClash's product name with the app's `versionName`, so subscription
/// servers answer as they answer FlClash. FlClash: lib/common/package.dart.
pub const USER_AGENT: &str = concat!(
    "FlClash/v",
    env!("APP_VERSION_NAME"),
    " clash-verge Platform/android"
);
pub const DEFAULT_TEST_URL: &str = "https://www.gstatic.com/generate_204";

pub struct Download {
    pub bytes: Vec<u8>,
    /// The file name from `content-disposition`, without a yaml extension.
    pub name: Option<String>,
    /// The `subscription-userinfo` header.
    pub userinfo: Option<String>,
}

/// FlClash: lib/common/file.dart (`_ageArmorHeader`).
pub const AGE_ARMOR_HEADER: &[u8] = b"-----BEGIN AGE ENCRYPTED FILE-----";

/// FlClash: lib/common/constant.dart (`shareLinkSchemes`).
const SHARE_LINK_SCHEMES: &[&str] = &[
    "hysteria",
    "hysteria2",
    "hy2",
    "hysteria2+realm",
    "hy2+realm",
    "tuic",
    "trojan",
    "vless",
    "vmess",
    "ss",
    "ssr",
    "socks",
    "socks5",
    "socks5h",
    "anytls",
    "mierus",
];

/// FlClash: lib/common/string.dart (`isShareLink`).
pub fn is_share_link(s: &str) -> bool {
    match s.find("://") {
        Some(i) if i > 0 && s.len() > i + 3 && !s.contains('\n') => {
            SHARE_LINK_SCHEMES.contains(&s[..i].to_ascii_lowercase().as_str())
        }
        _ => false,
    }
}

/// `String.isUrl`: http, https or ftp with a host.
pub fn is_url(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("ftp://"))
        && crate::store::host_of(s).is_some()
}

/// `parseUrlInput` for a batch of links: the new ones in order, how many were already
/// listed, and the first that is neither a URL nor a share link.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct UrlInput {
    pub entries: Vec<String>,
    pub skipped_existing: usize,
    /// The line (from 1) of each link that is neither a url nor a share link.
    pub invalid: Vec<usize>,
}

impl UrlInput {
    /// `batchPreviewTip`.
    /// `BatchInput.issuesOf`: the first three, one "第 {line} 行：…" each.
    pub fn issues(&self) -> Option<String> {
        if self.invalid.is_empty() {
            return None;
        }
        let lines: Vec<String> = self
            .invalid
            .iter()
            .take(3)
            .map(|&l| crate::share_links::line_issue(l, INVALID_LINK))
            .collect();
        Some(lines.join("\n"))
    }

    pub fn preview(&self) -> String {
        format!(
            "将添加 {} 项，跳过 {} 项已存在",
            self.entries.len(),
            self.skipped_existing
        )
    }
}

fn strip_line_markup(line: &str) -> &str {
    let mut value = line.trim();
    if let Some(rest) = value.strip_prefix("- ") {
        value = rest.trim();
    }
    if let Some(rest) = value.strip_suffix(',') {
        value = rest.trim();
    }
    value
}

fn unquote(value: &str) -> &str {
    for q in ['"', '\''] {
        if value.len() >= 2 && value.starts_with(q) && value.ends_with(q) {
            return value[1..value.len() - 1].trim();
        }
    }
    value
}

/// `invalidLinkTip`.
pub const INVALID_LINK: &str = "不是有效的订阅链接或代理分享链接";

pub fn parse_url_input(text: &str, existing: &HashSet<String>) -> UrlInput {
    let mut input = UrlInput::default();
    let mut seen = HashSet::new();
    for (index, line) in text.lines().map(strip_line_markup).enumerate() {
        let parts: Vec<&str> = if is_share_link(line) {
            vec![line]
        } else {
            line.split_whitespace().collect()
        };
        for url in parts.into_iter().map(unquote).filter(|u| !u.is_empty()) {
            if !is_url(url) && !is_share_link(url) {
                input.invalid.push(index + 1);
                continue;
            }
            if !seen.insert(url.to_string()) {
                continue;
            }
            if existing.contains(url) {
                input.skipped_existing += 1;
                continue;
            }
            input.entries.push(url.to_string());
        }
    }
    input
}

/// FlClash: lib/providers/state/custom.dart (`reservedCustomProxyNames`).
const RESERVED_NAMES: &[&str] = &[
    "DIRECT",
    "REJECT",
    "REJECT-DROP",
    "COMPATIBLE",
    "PASS",
    "PASS-RULE",
    "GLOBAL",
];

/// `linkProxyName`: a link's own name, else its server, else its type.
pub(crate) fn link_proxy_name(definition: &Value) -> String {
    let name = definition
        .get("name")
        .map(|v| match v {
            Value::String(s) => s.trim().to_string(),
            other => other.to_string(),
        })
        .unwrap_or_default();
    let unnamed = name.is_empty()
        || (name.starts_with('-')
            && name.len() > 1
            && name[1..].chars().all(|c| c.is_ascii_digit()));
    if !unnamed {
        return name;
    }
    let text = |v: &Value| match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    definition
        .get("server")
        .map(text)
        .or_else(|| definition.get("type").map(text))
        .unwrap_or_default()
}

/// `freeProxyName`: `base`, else `base-01`, `base-02`, ...
pub(crate) fn free_proxy_name(base: &str, taken: &mut std::collections::HashSet<String>) -> String {
    let mut name = base.to_string();
    let mut index = 1;
    while !taken.insert(name.clone()) {
        name = format!("{base}-{index:02}");
        index += 1;
    }
    name
}

/// `_fromShareLinks` (FlClash: lib/providers/actions/profiles.dart): the decoded proxies, renamed
/// apart, and the profile's label. `decoded` is `convert.decodeLinks`' results, one list per
/// link.
pub fn share_link_proxies(
    links: &[String],
    decoded: &[Value],
) -> Result<(Vec<Value>, String), String> {
    let mut taken: std::collections::HashSet<String> =
        RESERVED_NAMES.iter().map(|s| s.to_string()).collect();
    let mut proxies = Vec::new();
    for (index, link) in links.iter().enumerate() {
        let definitions = decoded
            .get(index)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if definitions.is_empty() {
            return Err(if links.len() == 1 {
                "无法从链接中读取代理".into()
            } else {
                format!("无法从 {link} 中读取代理")
            });
        }
        for mut definition in definitions {
            let name = free_proxy_name(&link_proxy_name(&definition), &mut taken);
            definition["name"] = name.into();
            proxies.push(definition);
        }
    }
    let first = proxies
        .first()
        .and_then(|p| p.get("name"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let label = if proxies.len() == 1 {
        first
    } else {
        format!("{first} 等 {} 个代理", proxies.len())
    };
    Ok((proxies, label))
}

/// What `Request._clashDio` needs to reach the web the way FlClash does.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DownloadRoute {
    pub running: bool,
    pub mixed_port: i64,
    /// `user:password` the mixed port asks for, if any.
    pub credential: String,
    pub user_agent: String,
}

static DOWNLOAD_ROUTE: std::sync::Mutex<Option<DownloadRoute>> = std::sync::Mutex::new(None);

static HOST_CREDENTIAL: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// `getHostCredential`: one per install, kept out of `state.json` so no backup carries it.
pub fn load_host_credential(dir: &std::path::Path) -> String {
    HOST_CREDENTIAL
        .get_or_init(|| {
            let path = dir.join("host_credential");
            let stored = std::fs::read_to_string(&path)
                .ok()
                .map(|s| s.trim().to_string())
                .filter(|s| {
                    s.split_once(':')
                        .is_some_and(|(u, p)| !u.is_empty() && !p.is_empty())
                });
            stored.unwrap_or_else(|| {
                let made = format!(
                    "{}:{}",
                    crate::settings_view::random_secret(16),
                    crate::settings_view::random_secret(32)
                );
                let _ = std::fs::write(&path, &made);
                made
            })
        })
        .clone()
}

pub fn host_credential() -> String {
    HOST_CREDENTIAL.get().cloned().unwrap_or_default()
}

pub fn set_download_route(route: DownloadRoute) {
    *DOWNLOAD_ROUTE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(route);
}

/// `findProxyForReader`: through the mixed port while a run is on and not suspended.
pub fn download_proxy(route: &DownloadRoute, parked: bool, host: &str) -> Option<String> {
    if !route.running || parked || host == "localhost" || route.mixed_port <= 0 {
        return None;
    }
    let user = match route.credential.split_once(':') {
        Some((name, pass)) => format!("{}:{}@", url_escape(name), url_escape(pass)),
        None => String::new(),
    };
    Some(format!("http://{user}127.0.0.1:{}", route.mixed_port))
}

fn url_escape(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// `downloadTarget`: credentials in the URL go as a Basic authorization instead.
pub fn download_target(url: &str) -> (String, Option<String>) {
    let Some((scheme, rest)) = url.split_once("://") else {
        return (url.into(), None);
    };
    let (authority, tail) = rest.split_at(rest.find(['/', '?', '#']).unwrap_or(rest.len()));
    let Some((info, host)) = authority.rsplit_once('@').filter(|(i, _)| !i.is_empty()) else {
        return (url.into(), None);
    };
    let credentials: Vec<String> = info.split(':').map(percent_decode).collect();
    let basic = crate::backup::base64(credentials.join(":").as_bytes());
    (
        format!("{scheme}://{host}{tail}"),
        Some(format!("Basic {basic}")),
    )
}

/// `Uri.parse`: what a URL cannot carry as it is goes percent-escaped; an escape stays.
pub fn escape_url(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    for b in url.trim().bytes() {
        if b > 0x20 && b < 0x7f && !b"\"<>\\^`{|}".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn download_route() -> DownloadRoute {
    DOWNLOAD_ROUTE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .unwrap_or_default()
}

fn route_proxy(route: &DownloadRoute, url: &str) -> Option<ureq::Proxy> {
    let host = url
        .split_once("://")
        .map_or(url, |(_, rest)| rest)
        .split(['/', ':', '?', '#'])
        .next()
        .unwrap_or("");
    download_proxy(route, crate::on_demand_app::parked(), host)
        .and_then(|p| ureq::Proxy::new(&p).ok())
}

/// `FlClashHttpOverrides`: the app's own requests go as a download does; `url` spots loopback.
pub fn app_agent(url: &str) -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    ureq::Agent::config_builder()
        .proxy(route_proxy(&download_route(), url))
        .tls_config(crate::store::tls_config())
}

/// `check` off is `checkCertificate` off: the certificate goes unverified.
pub fn download(url: &str, check: bool) -> Result<Download, String> {
    let (url, authorization) = download_target(url);
    let url = escape_url(&url);
    let url = url.as_str();
    let route = download_route();
    let user_agent = if route.user_agent.is_empty() {
        USER_AGENT
    } else {
        route.user_agent.as_str()
    };
    let agent: ureq::Agent = app_agent(url)
        .redirect_auth_headers(ureq::config::RedirectAuthHeaders::SameHost)
        .timeout_global(Some(Duration::from_secs(20)))
        .tls_config(crate::store::tls_config_for(check))
        .build()
        .into();
    let mut request = agent.get(url).header("User-Agent", user_agent);
    if let Some(a) = &authorization {
        request = request.header("Authorization", a);
    }
    let mut response = request.call().map_err(|e| format!("下载失败: {e}"))?;
    let name = response
        .headers()
        .get("content-disposition")
        .and_then(|v| v.to_str().ok())
        .and_then(disposition_name);
    let userinfo = response
        .headers()
        .get("subscription-userinfo")
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    let bytes = response
        .body_mut()
        .with_config()
        .limit(u64::MAX)
        .read_to_vec()
        .map_err(|e| format!("下载失败: {e}"))?;
    Ok(Download {
        bytes: decompress_unlabeled(bytes),
        name,
        userinfo,
    })
}

/// A gzip or zlib body the server did not label. FlClash: lib/common/request.dart.
pub fn decompress_unlabeled(bytes: Vec<u8>) -> Vec<u8> {
    let mut out = Vec::new();
    let ok = match bytes.as_slice() {
        [0x1f, 0x8b, ..] => flate2::read::GzDecoder::new(bytes.as_slice())
            .read_to_end(&mut out)
            .is_ok(),
        [0x78, flags, ..] if ((0x78u16 << 8) | *flags as u16).is_multiple_of(31) => {
            flate2::read::ZlibDecoder::new(bytes.as_slice())
                .read_to_end(&mut out)
                .is_ok()
        }
        _ => return bytes,
    };
    if ok {
        out
    } else {
        bytes
    }
}

pub(crate) fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 3 <= b.len() {
            if let Some(Ok(v)) = s.get(i + 1..i + 3).map(|h| u8::from_str_radix(h, 16)) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn disposition_name(header: &str) -> Option<String> {
    let mut plain = None;
    for part in header.split(';').map(str::trim) {
        if let Some(v) = part.strip_prefix("filename*=") {
            let v = v.trim_matches('"');
            let v = v.splitn(3, '\'').last().unwrap_or(v);
            return clean_name(&percent_decode(v));
        }
        if let Some(v) = part.strip_prefix("filename=") {
            plain = clean_name(&percent_decode(v.trim_matches('"')));
        }
    }
    plain
}

fn clean_name(name: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    let name = if lower.ends_with(".yaml") || lower.ends_with(".yml") {
        &name[..name.rfind('.').unwrap()]
    } else {
        name
    };
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_string())
}

const PRIVATE_ROUTES: [&str; 11] = [
    "0.0.0.0/8",
    "10.0.0.0/8",
    "127.0.0.0/8",
    "169.254.0.0/16",
    "172.16.0.0/12",
    "192.168.0.0/16",
    "224.0.0.0/4",
    "255.255.255.255/32",
    "fc00::/7",
    "fe80::/10",
    "ff00::/8",
];

/// The overlay `config.apply` takes beside the profile: every key but the profile's proxies,
/// groups and rules. [base] is `profile.inspect`'s `config`. Defaults are PatchClashConfig's,
/// with the Android branches of `_makeRealProfileTask`; the log level is `info` so the logs
/// page has something to show (FlClash defaults to `error`).
pub fn overlay(base: &Value, mode: &str, settings: &crate::store::Settings) -> Value {
    overlay_for(
        base,
        mode,
        settings,
        &crate::custom_profile::Own::default(),
        Vec::new(),
        &crate::mitm_network::Network::default(),
    )
}

/// [overlay] with what the profile brings of its own ([crate::custom_profile::apply_own]) and
/// the added rules' lines.
pub fn overlay_for(
    base: &Value,
    mode: &str,
    settings: &crate::store::Settings,
    own: &crate::custom_profile::Own,
    added: Vec<String>,
    modules: &crate::mitm_network::Network,
) -> Value {
    let mut c: Map<String, Value> = base.as_object().cloned().unwrap_or_default();
    c.remove("rule");
    for key in [
        "external-controller",
        "secret",
        "external-controller-tls",
        "external-controller-unix",
        "external-controller-pipe",
        "external-ui",
        "interface-name",
        "external-ui-url",
    ] {
        c.insert(key.into(), "".into());
    }
    let spaced_inbound = c
        .get("iptables")
        .and_then(|t| t.get("inbound-interface"))
        .and_then(Value::as_str)
        .is_some_and(|i| i.contains(' '));
    if spaced_inbound {
        c.insert("iptables".into(), json!({ "enable": false }));
    }
    let set = |c: &mut Map<String, Value>, k: &str, v: Value| {
        c.insert(k.into(), v);
    };
    set(
        &mut c,
        "log-level",
        settings.general.log_level.as_str().into(),
    );
    let general = &settings.general;
    set(
        &mut c,
        "keep-alive-interval",
        general.keep_alive_interval.into(),
    );
    set(&mut c, "keep-alive-idle", general.keep_alive_idle.into());
    set(
        &mut c,
        "disable-keep-alive",
        general.disable_keep_alive.into(),
    );
    set(&mut c, "routing-mark", 0.into());
    set(&mut c, "mixed-port", general.mixed_port.into());
    set(&mut c, "port", general.http_port.into());
    set(&mut c, "socks-port", general.socks_port.into());
    set(&mut c, "redir-port", general.redir_port.into());
    set(&mut c, "tproxy-port", general.tproxy_port.into());
    set(&mut c, "allow-lan", general.allow_lan.into());
    set(&mut c, "authentication", json!(authentication(general)));
    set(&mut c, "skip-auth-prefixes", json!([]));
    set(
        &mut c,
        "find-process-mode",
        if general.find_process_always {
            "always"
        } else {
            "strict"
        }
        .into(),
    );
    set(&mut c, "mode", mode.into());
    let mut tun = c
        .get("tun")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    tun.insert("dns-hijack".into(), json!(["any:53"]));
    tun.insert("enable".into(), false.into());
    tun.insert("device".into(), "FlClash".into());
    tun.insert("auto-route".into(), true.into());
    tun.insert("auto-detect-interface".into(), true.into());
    let mut excluded: Vec<Value> = tun
        .get("route-exclude-address")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let network = &settings.network;
    excluded.extend(
        network
            .route_exclude_address
            .iter()
            .map(|r| Value::from(r.as_str())),
    );
    if network.bypass_private_route && !cfg!(target_os = "android") {
        excluded.extend(PRIVATE_ROUTES.iter().map(|r| Value::from(*r)));
    }
    tun.insert("route-exclude-address".into(), Value::Array(excluded));
    set(&mut c, "tun", Value::Object(tun));
    set(&mut c, "geo-auto-update", settings.geo_auto_update.into());
    set(
        &mut c,
        "geo-update-interval",
        settings.geo_update_interval.into(),
    );
    let mut profile = c
        .get("profile")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    profile.insert("store-selected".into(), false.into());
    set(&mut c, "profile", Value::Object(profile));
    set(&mut c, "geox-url", json!(settings.geox_url));
    set(
        &mut c,
        "mitm",
        crate::mitm::core_json(
            &settings.mitm,
            &settings.mitm_modules,
            crate::mitm::LANGUAGE,
        ),
    );
    set(
        &mut c,
        "global-ua",
        general.global_ua.as_deref().unwrap_or(USER_AGENT).into(),
    );
    if !c.get("hosts").is_some_and(Value::is_object) {
        set(&mut c, "hosts", json!({}));
    }
    if let Some(hosts) = c.get_mut("hosts").and_then(Value::as_object_mut) {
        for (host, value) in &general.hosts {
            hosts.insert(host.clone(), host_value(value));
        }
    }
    let mut dns = c
        .get("dns")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if dns.get("enable").and_then(Value::as_bool) != Some(true) {
        // baselineDns: a profile that brings no DNS of its own still resolves.
        dns.insert("enable".into(), true.into());
        dns.insert("enhanced-mode".into(), "fake-ip".into());
        dns.insert(
            "nameserver".into(),
            json!([
                "https://doh.pub/dns-query",
                "https://dns.alidns.com/dns-query"
            ]),
        );
    }
    if general.append_system_dns {
        dns.insert("append-system".into(), true.into());
    }
    crate::custom_profile::apply_dns(own, &settings.dns_override, &mut dns);
    set(&mut c, "dns", Value::Object(dns));
    let mut general_patch = Map::new();
    crate::overrides::GENERAL.apply(&settings.general_override, &mut general_patch);
    general_patch.remove("test-url");
    for (k, v) in general_patch {
        set(&mut c, &k, v);
    }
    crate::custom_profile::apply_own(&mut c, own, added);
    crate::tailscale::apply(
        &mut c,
        &settings.tailscale,
        &crate::tailscale::device_hostname(),
    );
    if let Some(tun) = c.get_mut("tun").and_then(Value::as_object_mut) {
        modules.apply_to_tun(tun);
    }
    sniff_ports_as_text(&mut c);
    lazy_health_checks(&mut c);
    Value::Object(c)
}

/// Health checks the config leaves unset run only while their group or provider is in use.
fn lazy_health_checks(c: &mut Map<String, Value>) {
    if let Some(groups) = c.get_mut("proxy-groups").and_then(Value::as_array_mut) {
        for group in groups.iter_mut().filter_map(Value::as_object_mut) {
            let checked = matches!(
                group.get("type").and_then(Value::as_str),
                Some("url-test" | "fallback" | "load-balance")
            );
            if checked && !group.contains_key("lazy") {
                group.insert("lazy".into(), true.into());
            }
        }
    }
    if let Some(providers) = c.get_mut("proxy-providers").and_then(Value::as_object_mut) {
        for provider in providers.values_mut() {
            if let Some(check) = provider
                .get_mut("health-check")
                .and_then(Value::as_object_mut)
            {
                check.entry("lazy").or_insert(true.into());
            }
        }
    }
}

/// FlClash lib/common/task.dart: every sniffed protocol's `ports` go to the Core as text.
fn sniff_ports_as_text(c: &mut Map<String, Value>) {
    let Some(sniff) = c
        .get_mut("sniffer")
        .and_then(|s| s.get_mut("sniff"))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    for entry in sniff.values_mut() {
        let Some(ports) = entry.get_mut("ports").and_then(Value::as_array_mut) else {
            continue;
        };
        for p in ports {
            if !p.is_string() {
                *p = Value::String(p.to_string());
            }
        }
    }
}

/// The test URL the general overrides give, else the default.
pub fn test_url(settings: &crate::store::Settings) -> String {
    crate::overrides::GENERAL
        .picked_value(&settings.general_override, "test-url")
        .and_then(|v| v.as_str().map(str::to_string))
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| DEFAULT_TEST_URL.to_string())
}

pub fn options(settings: &crate::store::Settings, mitm_capture: bool) -> Value {
    json!({
        "testUrl": test_url(settings),
        "skipCertVerify": !settings.general.check_certificate,
        "delayTestTimeout": settings.general.delay_test_timeout,
        "mitmCapture": mitm_capture,
    })
}

/// `configPatchOf`: what the Core takes live, without a `config.apply`.
pub fn config_patch(settings: &crate::store::Settings, mitm_capture: bool) -> Value {
    let g = &settings.general;
    let mut patch = json!({
        "tun": { "enable": false, "device": "FlClash", "autoRoute": true },
        "allowLan": g.allow_lan,
        "mixedPort": g.mixed_port,
        "findProcessMode": if g.find_process_always { "always" } else { "strict" },
        "mode": crate::store::mode_name(settings.mode),
        "logLevel": g.log_level,
        "authentication": authentication(g),
        "geoAutoUpdate": settings.geo_auto_update,
        "geoUpdateInterval": settings.geo_update_interval,
        "geoxUrl": settings.geox_url,
        "options": options(settings, mitm_capture),
        "externalController": "",
        "secret": "",
    });
    let host = host_settings(g);
    for (k, v) in host.as_object().into_iter().flatten() {
        patch[k.as_str()] = v.clone();
    }
    let mut picked = Map::new();
    crate::overrides::GENERAL.apply(&settings.general_override, &mut picked);
    for (from, to) in [
        ("ipv6", "ipv6"),
        ("tcp-concurrent", "tcpConcurrent"),
        ("unified-delay", "unifiedDelay"),
    ] {
        if let Some(v) = picked.remove(from) {
            patch[to] = v;
        }
    }
    patch
}

/// A patch carried into the kept apply params, so a later start replays it.
pub fn keep_patch(params: &mut Value, patch: &Value) {
    for (from, to) in [
        ("allowLan", "allow-lan"),
        ("mixedPort", "mixed-port"),
        ("findProcessMode", "find-process-mode"),
        ("mode", "mode"),
        ("logLevel", "log-level"),
        ("authentication", "authentication"),
        ("geoAutoUpdate", "geo-auto-update"),
        ("geoUpdateInterval", "geo-update-interval"),
        ("geoxUrl", "geox-url"),
        ("ipv6", "ipv6"),
        ("tcpConcurrent", "tcp-concurrent"),
        ("unifiedDelay", "unified-delay"),
    ] {
        if let Some(v) = patch.get(from) {
            params["overlay"][to] = v.clone();
        }
    }
    params["options"] = patch["options"].clone();
    params["host"] = json!({
        "externalController": patch["externalController"],
        "secret": patch["secret"],
        "externalControllerCors": patch["externalControllerCors"],
        "hostCredential": patch["hostCredential"],
    });
}

/// `authentication` as `user:pass` entries, from `NetworkProps.authentication`.
pub fn authentication(general: &crate::store::General) -> Vec<String> {
    let a = &general.authentication;
    if a.enable && !a.username.is_empty() {
        vec![format!("{}:{}", a.username, a.password)]
    } else {
        Vec::new()
    }
}

/// `String.splitByMultipleSeparators`: a value naming several addresses becomes a list.
pub fn host_value(value: &str) -> Value {
    let parts: Vec<&str> = value
        .split([',', ' ', ';'])
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() > 1 {
        json!(parts)
    } else {
        value.into()
    }
}

/// `hostSettingsOf`: the external controller only the host sets, never a profile.
pub fn host_settings(general: &crate::store::General) -> Value {
    let open = general.external_controller && !general.secret.is_empty();
    json!({
        "externalController": if open { "127.0.0.1:9090" } else { "" },
        "secret": general.secret,
        "externalControllerCors": {
            "allowOrigins": if general.external_controller_cors { json!(["*"]) } else { json!([]) },
            "allowPrivateNetwork": general.external_controller_cors,
        },
        "hostCredential": host_credential(),
    })
}

/// FlClash's `sharedStateProvider`, sent by both `vpn.start` and `vpn.sync`.
pub fn shared_state(
    profile_name: &str,
    settings: &crate::store::Settings,
    modules: &crate::mitm_network::Network,
    setup: Value,
) -> Value {
    json!({
        "profileName": profile_name,
        "vpnOptions": vpn_options(settings, modules),
        "setupParams": setup,
        "onlyStatisticsProxy": settings.general.only_statistics_proxy,
        "showStopAction": settings.general.show_notification_stop_action,
        // `SharedState.mitm`: the service polls memory only while MITM is on.
        "mitm": settings.mitm.enable,
        // `sharedStateProvider` writes these in the app's language, which a quick start keeps.
        "stopText": "暂停",
        "startTip": "正在启动VPN…",
        "stopTip": "正在停止VPN…",
    })
}

/// `vpnRouteAddress`: Android's VPN cannot exclude a route, so exclusions are cut out of the list.
pub fn vpn_route_address(
    network: &crate::store::Network,
    modules: &crate::mitm_network::Network,
) -> Vec<String> {
    let routes = modules.vpn_route_address(&network.route_address);
    let mut excluded = network.route_exclude_address.clone();
    if let Some(edit) = &modules.route_exclude_address {
        excluded.extend(edit.values());
    }
    if network.bypass_private_route {
        excluded.extend(PRIVATE_ROUTES.iter().map(|r| r.to_string()));
    }
    if routes.is_empty() && excluded.is_empty() {
        return Vec::new();
    }
    crate::cidr::subtract(&routes, &excluded, true)
}

/// `vpnOptionsProvider` with FlClash's defaults (VpnProps, NetworkProps, Tun).
pub fn vpn_options(
    settings: &crate::store::Settings,
    modules: &crate::mitm_network::Network,
) -> Value {
    let n = &settings.network;
    let authenticated = !authentication(&settings.general).is_empty();
    json!({
        "enable": n.vpn,
        "port": settings.general.mixed_port,
        "ipv6": n.ipv6,
        "dnsHijacking": n.dns_hijacking,
        "accessControlProps": settings.access_control.sorted(),
        "allowBypass": n.allow_bypass,
        // VpnService.setHttpProxy cannot carry credentials.
        "systemProxy": n.system_proxy && !authenticated,
        "bypassDomain": modules
            .bypass_domain
            .as_ref()
            .map_or_else(|| n.bypass_domain.clone(), |e| e.apply_to(&n.bypass_domain)),
        "routeAddress": vpn_route_address(n, modules),
        "mtu": n.mtu,
        "congestionController": n.congestion_controller,
    })
}

/// `VpnOptionsExt.effective`: only what starting the VPN service reads, for telling whether
/// a running VPN needs a restart to take a change.
pub fn effective_vpn(options: &Value) -> Value {
    if options["enable"] != true {
        return json!({"enable": false});
    }
    let mut out = options.clone();
    if options["systemProxy"] != true {
        out["port"] = 0.into();
        out["bypassDomain"] = json!([]);
    }
    let access = &options["accessControlProps"];
    out["accessControlProps"] = if access["enable"] == true {
        let accepts = access["mode"] == "acceptSelected";
        json!({
            "enable": true,
            "mode": access["mode"],
            "acceptList": if accepts { access["acceptList"].clone() } else { json!([]) },
            "rejectList": if accepts { json!([]) } else { access["rejectList"].clone() },
        })
    } else {
        json!({"enable": false})
    };
    out
}

/// FlClash: lib/models/config.dart (`defaultBypassDomain`).
pub const BYPASS_DOMAIN: [&str; 26] = [
    "*zhihu.com",
    "*zhimg.com",
    "*jd.com",
    "100ime-iat-api.xfyun.cn",
    "*360buyimg.com",
    "localhost",
    "*.local",
    "127.*",
    "10.*",
    "172.16.*",
    "172.17.*",
    "172.18.*",
    "172.19.*",
    "172.20.*",
    "172.21.*",
    "172.22.*",
    "172.23.*",
    "172.24.*",
    "172.25.*",
    "172.26.*",
    "172.27.*",
    "172.28.*",
    "172.29.*",
    "172.30.*",
    "172.31.*",
    "192.168.*",
];

/// Applies run one at a time. A caller changes the store before taking its ticket, so an
/// apply that read the store covers every ticket issued until then; such a ticket, still
/// waiting for its turn, is answered without applying an older state over the newer one.
#[derive(Default)]
pub struct ApplyTurns {
    issued: AtomicU64,
    covered: Mutex<u64>,
}

impl ApplyTurns {
    pub fn ticket(&self) -> u64 {
        self.issued.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn run(
        &self,
        ticket: u64,
        apply: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        let mut covered = self.covered.locked();
        if *covered >= ticket {
            return Ok(());
        }
        let reads = self.issued.load(Ordering::SeqCst);
        apply()?;
        *covered = reads;
        Ok(())
    }
}

/// What `lastConfigMd5` stands for: the profile file and the overlay built over it, as
/// FlClash hashes the yaml alone. The selection, the options and the host settings reach the
/// Core without an apply. FNV-1a, since it only has to tell one config from the next.
pub fn config_digest(params: &Value, profile: &std::path::Path) -> String {
    let file = std::fs::read(profile).unwrap_or_default();
    let config = json!({"profile": params["profile"], "overlay": params["overlay"]});
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in config.to_string().bytes().chain([0]).chain(file) {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// `maxConcurrentImports`.
pub const MAX_CONCURRENT_IMPORTS: usize = 4;

/// `batchRun`: `f` over `items`, at most `limit` at a time, the results in the items' order.
pub fn run_batch<T: Sync, R: Send>(
    items: &[T],
    limit: usize,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: Vec<Mutex<Option<R>>> = items.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        for _ in 0..limit.min(items.len()) {
            scope.spawn(|| {
                let mut i = next.fetch_add(1, Ordering::SeqCst);
                while let Some(item) = items.get(i) {
                    let result = f(item);
                    *results[i].locked() = Some(result);
                    i = next.fetch_add(1, Ordering::SeqCst);
                }
            });
        }
    });
    results
        .into_iter()
        .filter_map(|r| r.into_inner().ok().flatten())
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_batch_keeps_the_order_within_its_limit() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        let (running, peak) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let items: Vec<u32> = (0..12).collect();
        let doubled = super::run_batch(&items, 4, |n| {
            peak.fetch_max(running.fetch_add(1, SeqCst) + 1, SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(5));
            running.fetch_sub(1, SeqCst);
            n * 2
        });
        assert_eq!(doubled, items.iter().map(|n| n * 2).collect::<Vec<_>>());
        assert!(peak.load(SeqCst) <= 4);
    }

    #[test]
    fn url_credentials_become_basic_authorization() {
        assert_eq!(
            super::download_target("https://u%40x:p%3Aw@a.test:8443/s?t=1"),
            (
                "https://a.test:8443/s?t=1".to_string(),
                Some(format!("Basic {}", crate::backup::base64(b"u@x:p:w")))
            )
        );
        assert_eq!(
            super::download_target("https://a.test/s?mail=a@b"),
            ("https://a.test/s?mail=a@b".to_string(), None)
        );
    }

    use super::*;

    #[test]
    fn an_apply_covers_the_tickets_issued_before_it() {
        let turns = ApplyTurns::default();
        let (first, second) = (turns.ticket(), turns.ticket());
        let mut ran = Vec::new();
        turns
            .run(second, || {
                ran.push(second);
                Ok(())
            })
            .unwrap();
        turns
            .run(first, || {
                ran.push(first);
                Ok(())
            })
            .unwrap();
        assert_eq!(ran, [second]);
        let third = turns.ticket();
        assert!(turns.run(third, || Err("refused".into())).is_err());
        turns
            .run(third, || {
                ran.push(third);
                Ok(())
            })
            .unwrap();
        assert_eq!(ran, [second, third]);
    }

    #[test]
    fn a_batch_counts_what_it_adds_and_skips() {
        let existing: HashSet<String> = ["https://a.example/sub".to_string()].into();
        let text = "- https://a.example/sub,\n\"https://b.example/sub\" https://b.example/sub\n\n  ss://YWVzOmFiYw@h:1#n m\n";
        let input = parse_url_input(text, &existing);
        assert_eq!(
            input.entries,
            vec!["https://b.example/sub", "ss://YWVzOmFiYw@h:1#n m"]
        );
        assert_eq!(input.skipped_existing, 1);
        assert!(input.invalid.is_empty());
        assert_eq!(input.preview(), "将添加 2 项，跳过 1 项已存在");
        let bad = parse_url_input("https://c.example nope\nx\ny\nz", &HashSet::new());
        assert_eq!(bad.invalid, vec![1, 2, 3, 4]);
        assert_eq!(
            bad.issues().as_deref(),
            Some("第 1 行：不是有效的订阅链接或代理分享链接\n第 2 行：不是有效的订阅链接或代理分享链接\n第 3 行：不是有效的订阅链接或代理分享链接")
        );
        assert_eq!(bad.entries, vec!["https://c.example"]);
    }

    #[test]
    fn the_shared_state_carries_the_active_profile_name() {
        let mut settings = crate::store::Settings::default();
        settings.general.show_notification_stop_action = false;
        let setup = json!({"profile": "b"});
        let s = shared_state("机场 B", &settings, &Default::default(), setup.clone());
        assert_eq!(s["profileName"], "机场 B");
        assert_eq!(s["setupParams"], setup);
        assert_eq!(s["showStopAction"], false);
        assert_eq!(s["mitm"], false);
        assert_eq!(s["stopText"], "暂停");
        assert!(s["vpnOptions"].is_object());
        settings.mitm.enable = true;
        let s = shared_state("机场 B", &settings, &Default::default(), setup);
        assert_eq!(s["mitm"], true);
    }

    #[test]
    fn general_settings_reach_the_overlay() {
        let mut settings = crate::store::Settings::default();
        let g = &mut settings.general;
        g.mixed_port = 7899;
        g.redir_port = 7892;
        g.allow_lan = true;
        g.find_process_always = true;
        g.global_ua = Some("sample/1.0".into());
        g.authentication = crate::store::Authentication {
            enable: true,
            username: "user".into(),
            password: "pass".into(),
        };
        g.hosts.insert("a.test".into(), "1.1.1.1, 2.2.2.2".into());
        g.hosts.insert("b.test".into(), "3.3.3.3".into());
        g.append_system_dns = true;
        g.check_certificate = false;
        g.delay_test_timeout = 2000;
        let c = overlay(&json!({"hosts": {"c.test": "4.4.4.4"}}), "rule", &settings);
        assert_eq!(c["mixed-port"], 7899);
        assert_eq!(
            (c["redir-port"].clone(), c["tproxy-port"].clone()),
            (json!(7892), json!(0))
        );
        assert_eq!(c["allow-lan"], true);
        assert_eq!(c["find-process-mode"], "always");
        assert_eq!(c["global-ua"], "sample/1.0");
        assert_eq!(c["authentication"], json!(["user:pass"]));
        assert_eq!(c["hosts"]["a.test"], json!(["1.1.1.1", "2.2.2.2"]));
        assert_eq!(c["hosts"]["b.test"], "3.3.3.3");
        assert_eq!(c["hosts"]["c.test"], "4.4.4.4");
        assert_eq!(c["dns"]["append-system"], true);
        let o = options(&settings, false);
        assert_eq!(
            (o["skipCertVerify"].clone(), o["delayTestTimeout"].clone()),
            (json!(true), json!(2000))
        );
        assert_eq!(vpn_options(&settings, &Default::default())["port"], 7899);
    }

    #[test]
    fn module_bypass_domains_edit_the_vpn_list() {
        let mut settings = crate::store::Settings::default();
        settings.network.bypass_domain = vec!["a.test".into()];
        let modules = crate::mitm_network::Network {
            bypass_domain: Some(crate::mitm_network::ListEdit {
                replace: false,
                before: vec![],
                after: vec!["b.test".into()],
            }),
            ..Default::default()
        };
        assert_eq!(
            vpn_options(&settings, &modules)["bypassDomain"],
            json!(["a.test", "b.test"])
        );
        assert_eq!(
            vpn_options(&settings, &Default::default())["bypassDomain"],
            json!(["a.test"])
        );
    }

    #[test]
    fn only_what_the_service_reads_calls_for_a_restart() {
        let mut settings = crate::store::Settings::default();
        let none = crate::mitm_network::Network::default();
        let before = effective_vpn(&vpn_options(&settings, &none));
        settings.network.system_proxy = false;
        settings.network.bypass_domain.push("a.test".into());
        settings.general.mixed_port += 1;
        let after = effective_vpn(&vpn_options(&settings, &none));
        assert_eq!(after["port"], 0);
        settings.network.bypass_domain.push("b.test".into());
        assert_eq!(after, effective_vpn(&vpn_options(&settings, &none)));
        settings.network.mtu += 1;
        assert_ne!(after, effective_vpn(&vpn_options(&settings, &none)));
        settings.network.vpn = false;
        assert_eq!(
            effective_vpn(&vpn_options(&settings, &none)),
            json!({"enable": false})
        );
        assert!(before["enable"] == true);
    }

    #[test]
    fn urls_are_escaped_as_uri_parse_does() {
        assert_eq!(
            escape_url("https://h.example/订阅 1?a=b%20c"),
            "https://h.example/%E8%AE%A2%E9%98%85%201?a=b%20c"
        );
        assert_eq!(escape_url(" https://h/x|y "), "https://h/x%7Cy");
    }

    #[test]
    fn downloads_go_through_the_mixed_port_while_running() {
        let mut route = DownloadRoute {
            running: true,
            mixed_port: 7890,
            ..Default::default()
        };
        assert_eq!(
            download_proxy(&route, false, "a.test").as_deref(),
            Some("http://127.0.0.1:7890")
        );
        assert!(download_proxy(&route, true, "a.test").is_none());
        assert!(download_proxy(&route, false, "localhost").is_none());
        route.credential = "me:p@ss".into();
        assert_eq!(
            download_proxy(&route, false, "a.test").as_deref(),
            Some("http://me:p%40ss@127.0.0.1:7890")
        );
        route.running = false;
        assert!(download_proxy(&route, false, "a.test").is_none());
    }

    #[test]
    fn the_vpn_routes_leave_out_every_excluded_block() {
        let s = |items: &[&str]| -> Vec<String> { items.iter().map(|i| i.to_string()).collect() };
        let mut n = crate::store::Network {
            bypass_private_route: false,
            ..Default::default()
        };
        let none = crate::mitm_network::Network::default();
        assert!(vpn_route_address(&n, &none).is_empty());
        n.route_exclude_address = s(&["0.0.0.0/1"]);
        assert_eq!(vpn_route_address(&n, &none), s(&["128.0.0.0/1", "::/0"]));
        n.route_address = s(&["10.0.0.0/8"]);
        n.route_exclude_address = s(&["10.0.0.0/9"]);
        assert_eq!(vpn_route_address(&n, &none), s(&["10.128.0.0/9", "::/0"]));
        n.bypass_private_route = true;
        let routes = vpn_route_address(&n, &none);
        assert!(routes.iter().all(|r| r.contains(':')));
        assert!(!routes.contains(&"::/0".to_string()));
        n.route_address.clear();
        n.route_exclude_address.clear();
        let routes = vpn_route_address(&n, &none);
        assert!(!routes
            .iter()
            .any(|r| r.starts_with("10.") || r.starts_with("192.168.")));
        assert!(routes.contains(&"8.0.0.0/7".to_string()));
    }

    #[test]
    fn the_controller_goes_to_the_host_once_set() {
        let mut g = crate::store::General::default();
        assert_eq!(host_settings(&g)["externalController"], "");
        assert_eq!(host_settings(&g)["secret"], "");
        g.external_controller = true;
        assert_eq!(host_settings(&g)["externalController"], "");
        g.secret = "s".into();
        assert!(g.external_controller_cors);
        let h = host_settings(&g);
        assert_eq!(h["externalController"], "127.0.0.1:9090");
        assert_eq!(h["externalControllerCors"]["allowOrigins"], json!(["*"]));
        g.external_controller = false;
        assert_eq!(host_settings(&g)["externalController"], "");
    }

    #[test]
    fn share_links_are_named_apart() {
        assert!(is_share_link("vmess://abc"));
        assert!(!is_share_link("https://a.com"));
        assert!(is_url("https://a.com/x"));
        let links = vec!["ss://a".to_string(), "ss://b".to_string()];
        let decoded = vec![
            json!([{"name": "", "server": "1.1.1.1", "type": "ss"}]),
            json!([{"name": "1.1.1.1", "type": "ss"}, {"name": "DIRECT", "type": "ss"}]),
        ];
        let (proxies, label) = share_link_proxies(&links, &decoded).unwrap();
        let names: Vec<&str> = proxies
            .iter()
            .map(|p| p["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["1.1.1.1", "1.1.1.1-01", "DIRECT-01"]);
        assert_eq!(label, "1.1.1.1 等 3 个代理");
        assert!(share_link_proxies(&links[..1], &[json!([])]).is_err());
    }

    #[test]
    fn disposition_names() {
        assert_eq!(
            disposition_name("attachment; filename=\"My Sub.yaml\"").as_deref(),
            Some("My Sub")
        );
        assert_eq!(
            disposition_name(
                "attachment; filename=x.yaml; filename*=UTF-8''%E6%9C%BA%E5%9C%BA.yml"
            )
            .as_deref(),
            Some("机场")
        );
        assert_eq!(disposition_name("inline"), None);
    }

    #[test]
    fn gzip_bodies_are_inflated() {
        use std::io::Write;
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(b"proxies: []").unwrap();
        assert_eq!(decompress_unlabeled(gz.finish().unwrap()), b"proxies: []");
        assert_eq!(decompress_unlabeled(b"plain".to_vec()), b"plain");
    }

    #[test]
    fn overlay_keeps_profile_dns_and_sets_the_mode() {
        let base = json!({"dns": {"enable": true, "nameserver": ["1.1.1.1"]}, "tun": {"stack": "mixed"}, "rule": 1});
        let o = overlay(&base, "global", &crate::store::Settings::default());
        assert_eq!(o["mode"], "global");
        assert_eq!(o["dns"]["nameserver"], json!(["1.1.1.1"]));
        assert_eq!(o["tun"]["stack"], "mixed");
        assert_eq!(o["tun"]["auto-route"], true);
        assert!(o.get("rule").is_none());
        assert_eq!(o["external-controller"], "");
        let o = overlay(&json!({}), "rule", &crate::store::Settings::default());
        assert_eq!(o["dns"]["enhanced-mode"], "fake-ip");
        let base = json!({"sniffer": {"sniff": {"HTTP": {"ports": [80, "8080-8880"]}, "TLS": {}}}});
        let o = overlay(&base, "rule", &crate::store::Settings::default());
        assert_eq!(
            o["sniffer"]["sniff"]["HTTP"]["ports"],
            json!(["80", "8080-8880"])
        );
        assert_eq!(o["sniffer"]["sniff"]["TLS"], json!({}));
    }

    #[test]
    fn a_custom_profile_overlay_carries_its_groups_rules_and_settings() {
        use crate::custom_profile::{new_profile, own, ProfileRule, ProxyGroupRow};
        let mut state = crate::store::State::default();
        let mut p = new_profile("7".into(), "c", 1);
        p.overrides.sniffer.keys.push("enable".into());
        p.overrides
            .sniffer
            .model
            .insert("enable".into(), json!(true));
        state.profiles.push(p.clone());
        state.proxy_groups.push(ProxyGroupRow {
            id: 1,
            profile_id: "7".into(),
            definition: json!({"name": "G", "type": "select", "proxies": ["DIRECT"]}),
            order: None,
        });
        state.profile_rules.push(ProfileRule {
            id: 2,
            profile_id: "7".into(),
            action: "MATCH".into(),
            target: "G".into(),
            ..Default::default()
        });
        state.settings.dns_override.keys.push("ipv6".into());
        state
            .settings
            .dns_override
            .model
            .insert("ipv6".into(), json!(true));
        let own = own(&state, &p);
        let o = overlay_for(
            &json!({}),
            "rule",
            &state.settings,
            &own,
            vec!["DOMAIN,x,DIRECT".into()],
            &crate::mitm_network::Network::from_core_json(&json!({
                "routeAddress": ["10.0.0.0/8"],
                "routeExcludeAddress": {"after": ["1.1.1.1/32"]},
            })),
        );
        assert!(o["tun"].get("route-address").is_none());
        let excluded = o["tun"]["route-exclude-address"].as_array().unwrap();
        assert_eq!(excluded.last().unwrap(), "1.1.1.1/32");
        assert_eq!(o["proxy-groups"][0]["name"], "G");
        assert_eq!(o["rules"], json!(["MATCH,G"]));
        assert_eq!(o["sniffer"]["enable"], true);
        assert_eq!(o["dns"]["enhanced-mode"], "fake-ip");
        assert!(o["dns"].get("ipv6").is_none());
        let file = overlay(&json!({}), "rule", &state.settings);
        assert_eq!(file["dns"]["ipv6"], true);
        assert_eq!(file["rules"], json!([]));
        assert!(file.get("proxy-groups").is_none());
    }

    #[test]
    fn a_profile_keeps_its_own_sniffer_and_ntp_and_old_app_pages_are_dropped() {
        let base = json!({"sniffer": {"enable": false, "skip-domain": ["a.com"]}});
        let s: crate::store::Settings = serde_json::from_value(json!({
            "sniffer_override": {"keys": ["enable"], "model": {"enable": true}},
            "ntp_override": {"keys": ["enable"]},
            "tun_override": {"keys": ["dns-hijack"], "model": {"dns-hijack": ["any:5353"]}},
            "mode": 1
        }))
        .unwrap();
        assert_eq!(s.mode, 1);
        let o = overlay(&base, "rule", &s);
        assert!(o.get("ntp").is_none());
        assert_eq!(o["sniffer"], base["sniffer"]);
        assert_eq!(o["tun"]["dns-hijack"], json!(["any:53"]));
        assert_eq!(o["tun"]["auto-route"], true);
        let back = serde_json::to_value(&s).unwrap();
        assert!(back.get("sniffer_override").is_none() && back.get("tun_override").is_none());
    }

    #[test]
    fn general_overrides_patch_the_config_and_the_test_url() {
        use crate::overrides::GENERAL;
        let base = json!({"unified-delay": false, "ipv6": true});
        let mut s = crate::store::Settings::default();
        let o = overlay(&base, "rule", &s);
        assert_eq!(
            (o["unified-delay"].clone(), o["ipv6"].clone()),
            (json!(false), json!(true))
        );
        assert!(o.get("tcp-concurrent").is_none());
        assert_eq!(test_url(&s), DEFAULT_TEST_URL);
        for k in ["test-url", "unified-delay", "ipv6"] {
            GENERAL.add(&mut s.general_override, k);
        }
        GENERAL.set(&mut s.general_override, "ipv6", true.into());
        GENERAL.set(
            &mut s.general_override,
            "test-url",
            "https://cp.example/204".into(),
        );
        let o = overlay(&base, "rule", &s);
        assert_eq!(
            (o["unified-delay"].clone(), o["ipv6"].clone()),
            (json!(true), json!(true))
        );
        assert!(o.get("test-url").is_none());
        assert_eq!(options(&s, false)["testUrl"], "https://cp.example/204");
        GENERAL.remove(&mut s.general_override, "test-url");
        assert_eq!(test_url(&s), DEFAULT_TEST_URL);
    }

    #[test]
    fn a_patch_carries_the_live_settings_into_the_kept_apply() {
        let mut s = crate::store::Settings::default();
        s.general.allow_lan = true;
        s.general.log_level = "debug".into();
        s.general.secret = "k".into();
        s.general.external_controller = true;
        let patch = config_patch(&s, false);
        assert_eq!(patch["allowLan"], true);
        assert_eq!(patch["logLevel"], "debug");
        assert_eq!(patch["externalController"], "127.0.0.1:9090");
        let mut params =
            json!({"overlay": {"allow-lan": false, "log-level": "error"}, "options": {}});
        keep_patch(&mut params, &patch);
        assert_eq!(params["overlay"]["allow-lan"], true);
        assert_eq!(params["overlay"]["log-level"], "debug");
        assert_eq!(params["host"]["secret"], "k");
        s.general.secret.clear();
        keep_patch(&mut params, &config_patch(&s, false));
        assert_eq!(params["host"]["secret"], "");
        assert_eq!(params["host"]["externalController"], "");
    }

    #[test]
    fn the_user_agent_carries_the_app_version() {
        let version = env!("APP_VERSION_NAME");
        assert!(!version.is_empty() && !version.starts_with('v'));
        assert_eq!(
            USER_AGENT,
            format!("FlClash/v{version} clash-verge Platform/android")
        );
    }

    #[test]
    fn the_config_digest_follows_the_overlay_and_the_file() {
        let dir = std::env::temp_dir().join(format!("digest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("p.yaml");
        std::fs::write(&file, "a: 1").unwrap();
        let params = json!({"overlay": {"mode": "rule"}, "selection": {"g": "a"}});
        let first = config_digest(&params, &file);
        let picked = json!({"overlay": {"mode": "rule"}, "selection": {"g": "b"}, "host": {}});
        assert_eq!(first, config_digest(&picked, &file));
        assert_ne!(
            first,
            config_digest(&json!({"overlay": {"mode": "global"}}), &file)
        );
        std::fs::write(&file, "a: 2").unwrap();
        assert_ne!(first, config_digest(&params, &file));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn checked_groups_without_lazy_become_lazy() {
        let mut c = json!({"proxy-groups": [
            {"name": "u", "type": "url-test", "proxies": ["a"]},
            {"name": "f", "type": "fallback", "proxies": ["a"], "lazy": false},
            {"name": "l", "type": "load-balance", "proxies": ["a"], "lazy": true},
            {"name": "s", "type": "select", "proxies": ["a"]},
            {"name": "r", "type": "relay", "proxies": ["a"]}
        ]});
        lazy_health_checks(c.as_object_mut().unwrap());
        let g = &c["proxy-groups"];
        assert_eq!(g[0]["lazy"], true);
        assert_eq!(g[1]["lazy"], false);
        assert_eq!(g[2]["lazy"], true);
        assert!(g[3].get("lazy").is_none());
        assert!(g[4].get("lazy").is_none());
    }

    #[test]
    fn only_provider_health_checks_without_lazy_become_lazy() {
        let mut c = json!({"proxy-providers": {
            "a": {"type": "http", "health-check": {"enable": true, "url": "u"}},
            "b": {"type": "http", "health-check": {"enable": true, "lazy": false}},
            "c": {"type": "http", "health-check": {"enable": true, "lazy": true}},
            "d": {"type": "file"}
        }});
        lazy_health_checks(c.as_object_mut().unwrap());
        let p = &c["proxy-providers"];
        assert_eq!(p["a"]["health-check"]["lazy"], true);
        assert_eq!(p["b"]["health-check"]["lazy"], false);
        assert_eq!(p["c"]["health-check"]["lazy"], true);
        assert_eq!(p["d"], json!({"type": "file"}));
    }

    #[test]
    fn the_overlay_makes_unset_health_checks_lazy() {
        let base = json!({
            "proxy-providers": {"p": {"type": "http", "health-check": {"enable": true}}}
        });
        let o = overlay(&base, "rule", &crate::store::Settings::default());
        assert_eq!(o["proxy-providers"]["p"]["health-check"]["lazy"], true);
    }
}
