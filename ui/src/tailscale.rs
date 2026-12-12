//! Tailscale, joined under `mesh.tailscale`, and the tailnet's live status. FlClash:
//! lib/models/config.dart (`Tailscale`), lib/providers/tailnet.dart,
//! lib/views/config/tailscale.dart and tailscale_devices.dart.

use crate::panics::LockExt;
use crate::{SetRow, SetSection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use slint::{ModelRc, VecModel};
use std::sync::Mutex;

/// `tailscaleOutbound`: the outbound the Core adds while the tailnet is joined.
pub const OUTBOUND: &str = "TAILSCALE";

/// The `network` every `mesh.*` call names.
pub fn params() -> Value {
    json!({"network": "tailscale"})
}

/// `Config.tailscale`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Tailscale {
    pub enable: bool,
    pub hostname: String,
    pub auth_key: String,
    pub control_url: String,
    pub ephemeral: bool,
    pub accept_routes: bool,
    pub exit_node: String,
    pub exit_node_allow_lan_access: bool,
}

impl Tailscale {
    /// `withDefaultHostname` then `coreJson`.
    pub fn core_json(&self, default_hostname: &str) -> Value {
        let mut m = Map::new();
        m.insert("enable".into(), true.into());
        m.insert("accept-routes".into(), self.accept_routes.into());
        m.insert("ephemeral".into(), self.ephemeral.into());
        m.insert(
            "exit-node-allow-lan-access".into(),
            self.exit_node_allow_lan_access.into(),
        );
        let hostname = if self.hostname.is_empty() {
            default_hostname
        } else {
            &self.hostname
        };
        for (key, value) in [
            ("hostname", hostname),
            ("auth-key", &self.auth_key),
            ("control-url", &self.control_url),
            ("exit-node", &self.exit_node),
        ] {
            if !value.is_empty() {
                m.insert(key.into(), value.into());
            }
        }
        Value::Object(m)
    }
}

/// `_applyMesh`: a profile's own `mesh` goes, and the app's takes its place while enabled.
pub fn apply(c: &mut Map<String, Value>, tailscale: &Tailscale, default_hostname: &str) {
    c.remove("mesh");
    if tailscale.enable {
        let core = tailscale.core_json(default_hostname);
        c.insert("mesh".into(), json!({ "tailscale": core }));
    }
}

/// `SanitizeLabel` of tailscale's util/dnsname/dnsname.go.
fn dns_label(name: &str) -> String {
    let cut: String = name.chars().take(63).collect();
    let trimmed = cut.trim_matches(|c: char| !c.is_ascii_alphanumeric());
    trimmed
        .chars()
        .filter_map(|c| match c {
            ' ' | '.' | '@' | '_' => Some('-'),
            c if c.is_ascii_alphanumeric() || c == '-' => Some(c.to_ascii_lowercase()),
            _ => None,
        })
        .collect()
}

/// `defaultTailscaleHostname`: the first device name that makes a label with a letter.
pub fn default_hostname(device_names: &[String]) -> String {
    device_names
        .iter()
        .map(|n| dns_label(n))
        .find(|label| label.chars().any(|c| c.is_ascii_lowercase()))
        .unwrap_or_default()
}

static DEVICE_HOSTNAME: Mutex<String> = Mutex::new(String::new());

/// The shell's `hello` names the device.
pub fn set_device_names(names: &[String]) {
    *DEVICE_HOSTNAME.locked() = default_hostname(names);
}

/// `tailnetDefaultHostnameProvider`.
pub fn device_hostname() -> String {
    DEVICE_HOSTNAME.locked().clone()
}

/// `MeshPeer`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Peer {
    pub id: String,
    pub name: String,
    pub dns_name: String,
    pub addrs: Vec<String>,
    pub os: String,
    pub online: bool,
    pub exit_option: bool,
    /// Unix milliseconds; zero when unknown.
    pub last_seen: i64,
    /// Unix milliseconds; zero when the key does not expire.
    pub key_expiry: i64,
    pub routes: Vec<String>,
    pub rx: u64,
    pub tx: u64,
}

impl Peer {
    pub fn address(&self) -> Option<&str> {
        self.addrs.first().map(String::as_str)
    }
}

/// `MeshStatus`.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Status {
    pub state: String,
    /// `MeshLogin`: where an interactive login stands.
    pub login: Login,
    pub error: String,
    /// The tailnet's name.
    pub name: String,
    pub own: Option<Peer>,
    /// The `id` of the exit node in use, empty for none.
    pub exit_node: String,
    pub peers: Vec<Peer>,
}

/// `MeshLogin`: `idle`, `fetching`, `ready` with the link, or `failed` with why.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Login {
    pub state: String,
    pub url: String,
    pub error: String,
}

impl Status {
    pub fn parse(v: &Value) -> Option<Status> {
        serde_json::from_value(v.clone()).ok()
    }

    /// `MeshStatus.loginUrl`: the link once the login is ready.
    pub fn login_url(&self) -> &str {
        if self.login.state == "ready" {
            &self.login.url
        } else {
            ""
        }
    }

    /// `MeshStatus.loginError`: why the last asked-for link did not come.
    pub fn login_error(&self) -> &str {
        if self.login.state == "failed" {
            &self.login.error
        } else {
            ""
        }
    }

    pub fn online_count(&self) -> usize {
        self.peers.iter().filter(|p| p.online).count()
    }

    pub fn exit_peer(&self) -> Option<&Peer> {
        self.peers.iter().find(|p| p.id == self.exit_node)
    }
}

/// `TailnetPhase`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Off,
    /// The network only runs while the proxy does.
    Idle,
    Connecting,
    NeedsLogin,
    NeedsApproval,
    Connected,
    Failed,
}

/// `tailnetPhaseProvider`.
pub fn phase(enable: bool, started: bool, status: Option<&Status>) -> Phase {
    if !enable {
        return Phase::Off;
    }
    if !started {
        return Phase::Idle;
    }
    match status.map(|s| s.state.as_str()) {
        Some("needsLogin") => Phase::NeedsLogin,
        Some("needsApproval") => Phase::NeedsApproval,
        Some("running") => Phase::Connected,
        Some("failed") => Phase::Failed,
        _ => Phase::Connecting,
    }
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Phase::Off => "未开启",
            Phase::Idle => "启动后连接",
            Phase::Connecting => "连接中…",
            Phase::NeedsLogin => "需要登录",
            Phase::NeedsApproval => "等待批准",
            Phase::Connected => "已连接",
            Phase::Failed => "出错",
        }
    }

    pub fn signed_in(self) -> bool {
        matches!(self, Phase::Connected | Phase::NeedsApproval)
    }

    /// `TailnetLiveStatus._title`.
    pub fn title(self) -> &'static str {
        match self {
            Phase::NeedsLogin => "需要登录 Tailscale",
            Phase::NeedsApproval => "等待管理员批准",
            Phase::Connected => "Tailscale 已连接",
            Phase::Failed => "Tailscale 连接失败",
            Phase::Off | Phase::Idle | Phase::Connecting => "正在连接 Tailscale",
        }
    }
}

/// `exitNodeNamed`.
pub fn exit_node_named(name: &str) -> String {
    format!("出口节点：{name}")
}

/// `_ExitNodeItem`: the address of every peer offering itself as an exit, each with its name.
pub fn exit_names(status: Option<&Status>) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for peer in status.map(|s| s.peers.as_slice()).unwrap_or_default() {
        let Some(addr) = peer.address().filter(|_| peer.exit_option) else {
            continue;
        };
        match out.iter_mut().find(|(a, _)| a == addr) {
            Some(entry) => entry.1 = peer.name.clone(),
            None => out.push((addr.to_string(), peer.name.clone())),
        }
    }
    out
}

/// The saved exit as the picker shows it: an offered address, the address of the peer the
/// saved name names, or the saved value as it is.
pub fn current_exit(saved: &str, status: Option<&Status>) -> String {
    let names = exit_names(status);
    if names.iter().any(|(a, _)| a == saved) {
        return saved.to_string();
    }
    status
        .and_then(|s| s.peers.iter().find(|p| p.name == saved))
        .and_then(Peer::address)
        .unwrap_or(saved)
        .to_string()
}

/// The picker's values: none, every offered exit, and a saved one no peer offers.
pub fn exit_options(saved: &str, status: Option<&Status>) -> Vec<(String, String)> {
    let names = exit_names(status);
    let current = current_exit(saved, status);
    let mut out = vec![(String::new(), "无".to_string())];
    out.extend(names.iter().cloned());
    if !current.is_empty() && !names.iter().any(|(a, _)| *a == current) {
        out.push((current.clone(), current));
    }
    out
}

pub fn exit_label(saved: &str, status: Option<&Status>) -> String {
    let current = current_exit(saved, status);
    exit_options(saved, status)
        .into_iter()
        .find(|(value, _)| *value == current)
        .map(|(_, label)| label)
        .unwrap_or(current)
}

/// `validateControlUrl`, held to the Core's own check (`names_a_server`): a host and at
/// most a port, since the Core refuses the whole config for anything else.
pub fn check_control_url(value: &str) -> Result<(), String> {
    let value = value.trim();
    if value.is_empty() || names_a_server(value) {
        Ok(())
    } else {
        Err("控制服务器必须为URL".into())
    }
}

fn names_a_server(url: &str) -> bool {
    let Ok(uri) = url.parse::<http::Uri>() else {
        return false;
    };
    let (Some(scheme), Some(authority), Some(host)) =
        (uri.scheme_str(), uri.authority(), uri.host())
    else {
        return false;
    };
    let port = authority.as_str().strip_prefix(host);
    let bracketed = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'));
    let host_ok = match bracketed {
        Some(inner) => inner.parse::<std::net::Ipv6Addr>().is_ok(),
        None => !host.is_empty() && !host.contains(['[', ']']),
    };
    matches!(scheme, "http" | "https")
        && host_ok
        && port.is_some_and(|port| port.is_empty() || uri.port_u16().is_some())
}

/// `validateHost`, for 设备名称.
pub fn check_hostname(value: &str) -> Result<(), String> {
    let value = value.trim();
    if value.is_empty() || crate::tun_sniffer_ntp::valid_host(value) {
        Ok(())
    } else {
        Err("请输入域名或 IP 地址".into())
    }
}

/// `MeshPingResult` as `_PingItem` shows it.
pub fn ping_label(reply: &Value) -> String {
    let via = reply.get("via").and_then(Value::as_str).unwrap_or_default();
    let path = match reply.get("path").and_then(Value::as_str) {
        Some("direct") => "直连".to_string(),
        Some("peer") => format!("经节点 {via} 中继"),
        _ => format!("经 {via} 中继"),
    };
    let us = reply.get("latencyUs").and_then(Value::as_u64).unwrap_or(0);
    format!("{path} {} ms", us / 1000)
}

fn row(id: &str, kind: &str, title: &str, subtitle: &str) -> SetRow {
    SetRow {
        id: id.into(),
        kind: kind.into(),
        glyph: "".into(),
        title: title.into(),
        subtitle: subtitle.into(),
        on: false,
        enabled: true,
        lead: "".into(),
        chip: "".into(),
        trailing: "".into(),
        image: "".into(),
        invalid: false,
    }
}

fn toggle(id: &str, title: &str, on: bool) -> SetRow {
    SetRow {
        on,
        ..row(id, "toggle", title, "")
    }
}

fn section(title: &str, footer: &str, rows: Vec<SetRow>) -> SetSection {
    SetSection {
        title: title.into(),
        footer: footer.into(),
        rows: ModelRc::new(VecModel::from(rows)),
    }
}

/// What the Tailscale page is drawn from.
pub struct View<'a> {
    pub settings: &'a Tailscale,
    pub phase: Phase,
    pub status: Option<&'a Status>,
    pub tun_on: bool,
    pub bypass_private: bool,
    pub default_name: &'a str,
    /// `mesh.setExitNode` is under way.
    pub exit_busy: bool,
    /// `tailnetSignInProvider`: a sign-in was asked for and its link has not arrived.
    pub signing_in: bool,
}

pub(crate) const SIGN_IN_PENDING: &str = "正在获取登录链接…";
const TUN_OFF_NOTE: &str = "未开启 TUN 时，只有支持代理的应用能访问此网络。";
const EXIT_NODE_NOTE: &str = "出口节点只用于规则或代理组中指向 TAILSCALE 的流量。";
const SUBNET_BYPASS_NOTE: &str =
    "开启“绕过私有路由地址”时，10.0.0.0/8 和 192.168.0.0/16 内的子网路由不经过 SeasonCat。";

fn status_rows(v: &View) -> Vec<SetRow> {
    let status = v.status;
    let error = status.map(|s| s.error.as_str()).unwrap_or_default();
    let shown = if v.phase == Phase::Failed && !error.is_empty() {
        error
    } else {
        v.phase.label()
    };
    let mut rows = vec![row("ts-status", "plain", "状态", shown)];
    if let Some(name) = status.map(|s| s.name.as_str()).filter(|n| !n.is_empty()) {
        rows.push(row("ts-network", "plain", "网络", name));
    }
    let address = status.and_then(|s| s.own.as_ref()).and_then(Peer::address);
    if let Some(address) = address {
        rows.push(row("ts-address", "copy", "本机地址", address));
    }
    if v.phase == Phase::NeedsLogin {
        let login = status.map(Status::login_url).unwrap_or_default();
        let error = status.map(Status::login_error).unwrap_or_default();
        // `TailscaleView`: the request's error first, then the wait for its link.
        let note = if !error.is_empty() {
            error
        } else if v.signing_in {
            SIGN_IN_PENDING
        } else {
            ""
        };
        let mut sign_in = row(
            "ts-sign-in",
            if v.signing_in { "busy" } else { "link" },
            "登录",
            note,
        );
        sign_in.enabled = !v.signing_in;
        rows.push(sign_in);
        if !login.is_empty() {
            rows.push(row("ts-copy-link", "copy", "复制链接", ""));
        }
    }
    rows
}

/// `TailscaleView`.
pub fn sections(v: &View) -> Vec<SetSection> {
    let s = v.settings;
    let mut first = vec![toggle("ts-enable", "启用 Tailscale", s.enable)];
    if s.enable {
        first.extend(status_rows(v));
    }
    let mut out = vec![section("", if v.tun_on { "" } else { TUN_OFF_NOTE }, first)];
    let mut footer = EXIT_NODE_NOTE.to_string();
    if s.accept_routes && v.bypass_private {
        footer.push('\n');
        footer.push_str(SUBNET_BYPASS_NOTE);
    }
    let mut routing = vec![
        SetRow {
            trailing: exit_label(&s.exit_node, v.status).into(),
            ..row(
                "ts-exit",
                if v.exit_busy { "busy" } else { "options" },
                "出口节点",
                "",
            )
        },
        toggle("ts-accept-routes", "接受子网路由", s.accept_routes),
    ];
    if let (Some(status), Phase::Connected) = (v.status, v.phase) {
        let online = format!("{}/{} 在线", status.online_count(), status.peers.len());
        routing.push(row("ts-devices", "open", "设备", &online));
    }
    out.push(section("", &footer, routing));
    let hostname = if !s.hostname.is_empty() {
        s.hostname.clone()
    } else if v.default_name.is_empty() {
        "可选".to_string()
    } else {
        format!("可选，留空用 {}", v.default_name)
    };
    let control = if s.control_url.is_empty() {
        "可选，留空用 Tailscale 官方服务器"
    } else {
        &s.control_url
    };
    let auth = if s.auth_key.is_empty() {
        "可选，留空用浏览器登录"
    } else {
        "••••••••"
    };
    out.push(section(
        "",
        "",
        vec![
            row("ts-hostname", "value", "设备名称", &hostname),
            row("ts-control-url", "value", "控制服务器", control),
            row("ts-auth-key", "value", "认证密钥", auth),
            row("ts-advanced", "open", "高级", ""),
        ],
    ));
    if v.phase.signed_in() {
        out.push(section(
            "",
            "",
            vec![row("ts-sign-out", "danger", "退出登录", "")],
        ));
    }
    out
}

/// `_TailscaleAdvancedView`.
pub fn advanced_sections(s: &Tailscale) -> Vec<SetSection> {
    vec![section(
        "",
        "",
        vec![
            toggle("ts-ephemeral", "临时设备", s.ephemeral),
            toggle(
                "ts-lan",
                "使用出口节点时允许访问局域网",
                s.exit_node_allow_lan_access,
            ),
        ],
    )]
}

fn peer_row(peer: &Peer, exit: &str) -> SetRow {
    SetRow {
        lead: if peer.online { "online" } else { "offline" }.into(),
        trailing: if peer.id == exit { "出口节点" } else { "" }.into(),
        ..row(
            &format!("peer:{}", peer.id),
            "peer",
            &peer.name,
            peer.address().unwrap_or_default(),
        )
    }
}

/// `TailnetDevicesView`: online then offline, each by name.
pub fn devices_sections(status: Option<&Status>) -> Vec<SetSection> {
    let Some(status) = status.filter(|s| !s.peers.is_empty()) else {
        return Vec::new();
    };
    let mut peers: Vec<&Peer> = status.peers.iter().collect();
    peers.sort_by_key(|p| p.name.to_lowercase());
    let rows = |online: bool| -> Vec<SetRow> {
        peers
            .iter()
            .filter(|p| p.online == online)
            .map(|p| peer_row(p, &status.exit_node))
            .collect()
    };
    [("在线", rows(true)), ("离线", rows(false))]
        .into_iter()
        .filter(|(_, rows)| !rows.is_empty())
        .map(|(title, rows)| section(&format!("{title} {}", rows.len()), "", rows))
        .collect()
}

/// `_PeerSheet`; `time` shows a Unix millisecond time, `ping` is the last ping's line and
/// whether one is running.
pub fn peer_sections(
    peer: &Peer,
    time: &dyn Fn(i64) -> String,
    ping: (&str, bool),
) -> Vec<SetSection> {
    let mut rows: Vec<SetRow> = peer
        .addrs
        .iter()
        .enumerate()
        .map(|(i, a)| row(&format!("copy-addr:{i}"), "copy", "地址", a))
        .collect();
    let dns = peer.dns_name.strip_suffix('.').unwrap_or(&peer.dns_name);
    if !dns.is_empty() {
        rows.push(row("copy-dns", "stacked", "域名", dns));
    }
    if !peer.os.is_empty() {
        rows.push(row("os", "plain", "系统", &peer.os));
    }
    if !peer.routes.is_empty() {
        rows.push(row(
            "copy-routes",
            "stacked",
            "子网路由",
            &peer.routes.join("\n"),
        ));
    }
    if !peer.online && peer.last_seen > 0 {
        let seen = format!("上次在线 {}", time(peer.last_seen));
        rows.push(row("seen", "plain", "状态", &seen));
    }
    if peer.key_expiry > 0 {
        rows.push(row("expiry", "plain", "密钥到期", &time(peer.key_expiry)));
    }
    let mut out = vec![section("", "", rows)];
    if peer.online && peer.address().is_some() {
        let kind = if ping.1 { "busy" } else { "ping" };
        out.push(section("", "", vec![row("ping", kind, "Ping", ping.0)]));
    }
    out
}

/// The text a copy row of the peer page puts on the clipboard.
pub fn peer_copy(peer: &Peer, id: &str) -> Option<String> {
    if let Some(i) = id.strip_prefix("copy-addr:") {
        return peer.addrs.get(i.parse::<usize>().ok()?).cloned();
    }
    match id {
        "copy-dns" => Some(
            peer.dns_name
                .strip_suffix('.')
                .unwrap_or(&peer.dns_name)
                .to_string(),
        ),
        "copy-routes" => Some(peer.routes.join("\n")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slint::Model;

    fn peer(id: &str, name: &str, addr: &str, online: bool, exit: bool) -> Peer {
        Peer {
            id: id.into(),
            name: name.into(),
            addrs: vec![addr.into()],
            online,
            exit_option: exit,
            ..Peer::default()
        }
    }

    fn status() -> Status {
        Status {
            state: "running".into(),
            name: "example.ts.net".into(),
            own: Some(peer("1", "this", "100.101.2.3", true, false)),
            exit_node: "2".into(),
            peers: vec![
                peer("2", "router", "100.64.0.2", true, true),
                peer("3", "nas", "100.64.0.3", true, false),
                peer("4", "Laptop", "100.64.0.4", false, false),
            ],
            ..Status::default()
        }
    }

    fn titles(sections: &[SetSection]) -> Vec<String> {
        sections
            .iter()
            .flat_map(|s| s.rows.iter().map(|r| r.title.to_string()))
            .collect()
    }

    #[test]
    fn core_json_falls_back_to_the_device_name() {
        let ts = Tailscale {
            enable: true,
            exit_node: "100.64.0.2".into(),
            ..Tailscale::default()
        };
        let v = ts.core_json("pixel-8");
        assert_eq!(v["hostname"], "pixel-8");
        assert_eq!(v["exit-node"], "100.64.0.2");
        assert_eq!(v["enable"], true);
        assert!(v.get("auth-key").is_none());
        let named = Tailscale {
            hostname: "phone".into(),
            ..ts
        };
        assert_eq!(named.core_json("pixel-8")["hostname"], "phone");
    }

    #[test]
    fn apply_replaces_the_profiles_mesh() {
        let mut c = Map::new();
        c.insert("mesh".into(), json!({"tailscale": {"enable": true}}));
        apply(&mut c, &Tailscale::default(), "");
        assert!(c.get("mesh").is_none());
        let on = Tailscale {
            enable: true,
            ..Tailscale::default()
        };
        apply(&mut c, &on, "");
        assert_eq!(c["mesh"]["tailscale"]["enable"], true);
        assert!(c["mesh"]["tailscale"].get("hostname").is_none());
    }

    #[test]
    fn default_hostname_takes_the_first_name_with_a_letter() {
        let names = vec!["  ".to_string(), "Kim's Pixel 8".into(), "Pixel 8".into()];
        assert_eq!(default_hostname(&names), "kims-pixel-8");
        assert_eq!(default_hostname(&["123".into()]), "");
        assert_eq!(
            default_hostname(&["my_phone.local".into()]),
            "my-phone-local"
        );
    }

    #[test]
    fn phase_follows_the_run_and_the_node() {
        let s = status();
        assert_eq!(phase(false, true, Some(&s)), Phase::Off);
        assert_eq!(phase(true, false, Some(&s)), Phase::Idle);
        assert_eq!(phase(true, true, None), Phase::Connecting);
        assert_eq!(phase(true, true, Some(&s)), Phase::Connected);
        let login = Status {
            state: "needsLogin".into(),
            ..Status::default()
        };
        assert_eq!(phase(true, true, Some(&login)), Phase::NeedsLogin);
        let odd = Status {
            state: "stopped".into(),
            ..Status::default()
        };
        assert_eq!(phase(true, true, Some(&odd)), Phase::Connecting);
    }

    #[test]
    fn login_reads_the_link_and_the_error() {
        let ready = Status::parse(&json!({"state": "needsLogin",
            "login": {"state": "ready", "url": "https://login.example/a"}}))
        .unwrap();
        assert_eq!(ready.login_url(), "https://login.example/a");
        assert_eq!(ready.login_error(), "");
        let failed = Status::parse(&json!({"state": "needsLogin",
            "login": {"state": "failed", "error": "refused"}}))
        .unwrap();
        assert_eq!(failed.login_url(), "");
        assert_eq!(failed.login_error(), "refused");
        let idle = Status::parse(&json!({"state": "needsLogin", "login": {"state": "idle"}}));
        assert_eq!(idle.unwrap().login_url(), "");
    }

    #[test]
    fn status_parses_the_cores_reply() {
        let v = json!({"state": "running", "name": "t", "exitNode": "", "peers": [
            {"id": "a", "name": "b", "dnsName": "b.t.", "addrs": ["100.1.1.1"], "os": "linux",
             "online": true, "exitOption": true, "lastSeen": 0, "keyExpiry": 5,
             "routes": [], "rx": 1, "tx": 2}]});
        let s = Status::parse(&v).unwrap();
        assert_eq!(s.peers[0].dns_name, "b.t.");
        assert_eq!(s.online_count(), 1);
        assert!(s.exit_peer().is_none());
    }

    #[test]
    fn exit_picker_lists_offered_exits_and_a_saved_name() {
        let s = status();
        assert_eq!(exit_label("", Some(&s)), "无");
        assert_eq!(exit_label("100.64.0.2", Some(&s)), "router");
        assert_eq!(current_exit("router", Some(&s)), "100.64.0.2");
        let options = exit_options("gone", Some(&s));
        let values: Vec<&str> = options.iter().map(|(v, _)| v.as_str()).collect();
        assert_eq!(values, ["", "100.64.0.2", "gone"]);
        assert_eq!(exit_label("gone", None), "gone");
    }

    #[test]
    fn checks_read_as_flclash() {
        assert!(check_control_url("").is_ok());
        assert!(check_control_url("https://hs.example.com").is_ok());
        assert!(check_control_url("ftp://x").is_err());
        assert!(check_control_url("https://").is_err());
        assert!(check_control_url("http://hs.example.com:8080/path").is_ok());
        assert!(check_control_url("http://[fd7a::1]:443").is_ok());
        assert!(check_control_url("https://user@hs.example.com").is_err());
        assert!(check_control_url("https://hs.example.com:http").is_err());
        assert!(check_control_url("HTTPS://hs.example.com").is_ok());
        assert!(check_control_url("https://例子.测试").is_err());
        assert!(check_control_url("https://hs.example.com/a b").is_err());
        assert!(check_hostname("my-phone").is_ok());
        assert!(check_hostname("-bad").is_err());
        assert!(check_hostname("a b").is_err());
    }

    #[test]
    fn ping_reads_its_path() {
        let direct = json!({"latencyUs": 12_500, "path": "direct", "via": "1.2.3.4:41641"});
        assert_eq!(ping_label(&direct), "直连 12 ms");
        let relay = json!({"latencyUs": 80_000, "path": "relay", "via": "tok"});
        assert_eq!(ping_label(&relay), "经 tok 中继 80 ms");
    }

    #[test]
    fn page_shows_status_only_while_enabled() {
        let s = status();
        let off = Tailscale::default();
        let view = View {
            settings: &off,
            phase: Phase::Off,
            status: None,
            tun_on: false,
            bypass_private: true,
            default_name: "pixel",
            exit_busy: false,
            signing_in: false,
        };
        let sections_off = sections(&view);
        assert_eq!(sections_off[0].footer.as_str(), TUN_OFF_NOTE);
        assert!(!titles(&sections_off).contains(&"状态".to_string()));
        assert!(titles(&sections_off).contains(&"设备名称".to_string()));
        let on = Tailscale {
            enable: true,
            accept_routes: true,
            ..Tailscale::default()
        };
        let view = View {
            settings: &on,
            phase: Phase::Connected,
            status: Some(&s),
            tun_on: true,
            ..view
        };
        let all = sections(&view);
        let t = titles(&all);
        assert!(t.contains(&"本机地址".to_string()));
        assert!(t.contains(&"设备".to_string()));
        assert!(t.contains(&"退出登录".to_string()));
        assert!(all[1].footer.contains("子网路由"));
        let host = all[2].rows.row_data(0).unwrap();
        assert_eq!(host.subtitle.as_str(), "可选，留空用 pixel");
        let busy = sections(&View {
            exit_busy: true,
            ..view
        });
        assert_eq!(busy[1].rows.row_data(0).unwrap().kind.as_str(), "busy");
    }

    #[test]
    fn devices_split_online_and_offline() {
        let s = status();
        let list = devices_sections(Some(&s));
        assert_eq!(list[0].title.as_str(), "在线 2");
        assert_eq!(list[1].title.as_str(), "离线 1");
        let first = list[0].rows.row_data(0).unwrap();
        assert_eq!(first.title.as_str(), "nas");
        let router = list[0].rows.row_data(1).unwrap();
        assert_eq!(router.trailing.as_str(), "出口节点");
        assert_eq!(router.lead.as_str(), "online");
        assert_eq!(list[1].rows.row_data(0).unwrap().lead.as_str(), "offline");
        assert!(devices_sections(None).is_empty());
    }

    #[test]
    fn peer_page_copies_and_pings() {
        let mut p = peer("2", "router", "100.64.0.2", true, true);
        p.dns_name = "router.t.".into();
        let list = peer_sections(&p, &|ms| ms.to_string(), ("", false));
        assert_eq!(list.len(), 2);
        assert_eq!(peer_copy(&p, "copy-dns").as_deref(), Some("router.t"));
        assert_eq!(peer_copy(&p, "copy-addr:0").as_deref(), Some("100.64.0.2"));
        p.online = false;
        p.last_seen = 7;
        let list = peer_sections(&p, &|ms| ms.to_string(), ("", false));
        assert_eq!(list.len(), 1);
        assert!(titles(&list).contains(&"状态".to_string()));
    }
}
