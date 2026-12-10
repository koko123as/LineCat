//! Settings and profiles, kept as one JSON file under the app's internal data directory.
//! Profile files live beside it in `ui/profiles/<id>.yaml`, inside the Core's home, since
//! `config.apply` only reads files there.

use crate::panics::LockExt;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// `ThemeProps`' colours; None follows the system. Older versions saved `accent` instead.
    pub primary_color: Option<u32>,
    pub primary_colors: Vec<u32>,
    pub color_style: i32,
    #[serde(rename = "accent", skip_serializing)]
    pub legacy_accent: Option<usize>,
    /// 0 follow system, 1 light, 2 dark.
    pub theme_mode: i32,
    /// 0 rule, 1 global, 2 direct.
    pub mode: i32,
    pub proxies: ProxiesStyle,
    /// The dashboard's cards in order; none kept means the defaults.
    pub dashboard: Option<Vec<String>>,
    pub mitm: MitmSettings,
    pub geo_auto_update: bool,
    /// Hours.
    pub geo_update_interval: i64,
    /// `geox-url`, keyed mmdb / asn / geosite.
    pub geox_url: BTreeMap<String, String>,
    pub pure_black: bool,
    pub developer_mode: bool,
    pub auto_check_update: bool,
    pub general: General,
    /// `vpnProps.accessControlProps`.
    pub access_control: crate::access::AccessControl,
    /// `davProps`; None until a server is bound.
    pub dav: Option<crate::backup::Dav>,
    /// `restoreStrategy`: false compatible, true override.
    pub restore_override: bool,
    /// FlClash: lib/views/config/network.dart, its Android rows.
    pub network: Network,
    /// `PatchClashConfig.dns` with `dnsOverrideKeys`: what the DNS page writes over
    /// every URL and file profile.
    pub dns_override: crate::overrides::OverrideState,
    /// `PatchClashConfig.generalOverrideKeys` with their values.
    pub general_override: crate::overrides::OverrideState,
    /// The added rules (`globalRulesProvider`), put before every profile's rules.
    pub added_rules: Vec<crate::rules::Rule>,
    /// `AppSettingProps.filters`.
    pub filters: Vec<crate::items::Filter>,
    /// The scripts (`scriptsProvider`); each one's content is `scripts/<id>.js`.
    pub scripts: Vec<crate::items::Script>,
    /// `AppSettingProps.hideIp`: the outbound IP shown masked.
    pub hide_ip: bool,
    /// `AppSettingProps.serviceOrder`: service ids the user moved, the rest after them.
    pub service_order: Vec<String>,
    /// `AppSettingProps.disabledServices`.
    pub disabled_services: Vec<String>,
    /// `AppSettingProps.tableColumnWidths`: dragged column widths by table id.
    pub table_column_widths: BTreeMap<String, BTreeMap<String, f32>>,
    /// `Config.excludeSSIDs`: Wi-Fi networks a run is suspended on.
    pub exclude_ssids: Vec<String>,
    /// `AppSettingProps.floatingNavigationBar`: the phone's dock floats, else a docked bar.
    pub floating_navigation_bar: bool,
    /// `AppSettingProps.tabAnimation`: 0 slide, 1 fade.
    pub tab_animation: i32,
    /// `AppSettingProps.sidebarExpanded`: the side bar widened past the laptop width.
    pub sidebar_expanded: bool,
    pub font_family: Option<String>,
    pub text_scale: TextScale,
    pub editor_line_wrap: bool,
    /// `editorFontSize`, an index of `editor::FONT_SIZES`.
    pub editor_font_size: i32,
    /// `ClashProvider`s, in the page's order.
    pub rule_sets: Vec<crate::rule_sets::RuleSet>,
    /// `IconSet`s, in the page's order.
    pub icon_sets: Vec<crate::icon_sets::IconSet>,
    /// `CustomProxy`s, in the page's order.
    pub custom_proxies: Vec<crate::custom_proxies::CustomProxy>,
    pub mitm_modules: Vec<crate::mitm::MitmModule>,
    /// `Config.tailscale`: the tailnet joined under `mesh.tailscale`.
    pub tailscale: crate::tailscale::Tailscale,
}

/// `TextScale`: off follows the system's font scale.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TextScale {
    pub enable: bool,
    pub scale: f32,
}

impl Default for TextScale {
    fn default() -> Self {
        TextScale {
            enable: false,
            scale: 1.0,
        }
    }
}

/// The network page's settings: `VpnProps`, `NetworkProps` and the TUN part of
/// `PatchClashConfig` that Android uses.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Network {
    pub vpn: bool,
    pub system_proxy: bool,
    pub bypass_domain: Vec<String>,
    pub allow_bypass: bool,
    pub ipv6: bool,
    pub dns_hijacking: bool,
    pub mtu: i64,
    pub congestion_controller: String,
    pub bypass_private_route: bool,
    pub route_address: Vec<String>,
    pub route_exclude_address: Vec<String>,
}

/// `minTunMtu`, `maxTunMtu`, `defaultTunMtu` and `congestionControllers`.
/// FlClash: lib/models/clash_config.dart.
pub const TUN_MTU: (i64, i64, i64) = (1280, 65535, 9000);
pub const CONGESTION_CONTROLLERS: [&str; 3] = ["cubic", "reno", "bbr"];

impl Default for Network {
    fn default() -> Self {
        Network {
            vpn: true,
            system_proxy: true,
            bypass_domain: crate::profile::BYPASS_DOMAIN
                .iter()
                .map(|d| d.to_string())
                .collect(),
            allow_bypass: true,
            ipv6: false,
            dns_hijacking: false,
            mtu: TUN_MTU.2,
            congestion_controller: CONGESTION_CONTROLLERS[0].into(),
            bypass_private_route: true,
            route_address: Vec::new(),
            route_exclude_address: Vec::new(),
        }
    }
}

/// The `AppSettingProps`, `PatchClashConfig` and `NetworkProps` fields the general settings
/// set. FlClash: lib/views/config/general.dart.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct General {
    pub auto_run: bool,
    pub minimize_on_exit: bool,
    /// `hidden`: kept out of the recent tasks.
    pub hidden: bool,
    pub show_notification_stop_action: bool,
    /// `globalUa`; None sends the default.
    pub global_ua: Option<String>,
    /// The user agents offered beside the default (`userAgents`).
    pub user_agents: Vec<String>,
    pub check_certificate: bool,
    pub mixed_port: i64,
    /// `port`, `socksPort`, `redirPort` and `tproxyPort`; 0 is off.
    pub http_port: i64,
    pub socks_port: i64,
    pub redir_port: i64,
    pub tproxy_port: i64,
    pub allow_lan: bool,
    pub external_controller: bool,
    pub secret: String,
    pub external_controller_cors: bool,
    pub authentication: Authentication,
    /// Milliseconds.
    pub delay_test_timeout: i64,
    pub find_process_always: bool,
    pub close_connections: bool,
    pub only_statistics_proxy: bool,
    pub hosts: BTreeMap<String, String>,
    pub append_system_dns: bool,
    /// `openLogs`: the logs page and its entry.
    pub open_logs: bool,
    /// 请求捕获: the requests page, its entries, the dashboard's stats card and the
    /// connection and DNS streams they read.
    pub open_requests: bool,
    /// `logLevel`, as `LogLevel.name`.
    pub log_level: String,
    /// `keepAliveInterval` and `keepAliveIdle`, in seconds.
    pub keep_alive_interval: i64,
    pub keep_alive_idle: i64,
    pub disable_keep_alive: bool,
}

impl Default for General {
    fn default() -> Self {
        General {
            auto_run: false,
            minimize_on_exit: true,
            hidden: false,
            show_notification_stop_action: true,
            global_ua: None,
            user_agents: DEFAULT_USER_AGENTS.iter().map(|s| s.to_string()).collect(),
            check_certificate: true,
            mixed_port: 7890,
            http_port: 0,
            socks_port: 0,
            redir_port: 0,
            tproxy_port: 0,
            allow_lan: false,
            external_controller: false,
            secret: String::new(),
            external_controller_cors: true,
            authentication: Authentication::default(),
            delay_test_timeout: DEFAULT_DELAY_TEST_TIMEOUT,
            find_process_always: false,
            close_connections: true,
            only_statistics_proxy: false,
            hosts: BTreeMap::new(),
            append_system_dns: false,
            open_logs: false,
            open_requests: true,
            log_level: "error".into(),
            keep_alive_interval: 30,
            keep_alive_idle: 15,
            disable_keep_alive: false,
        }
    }
}

/// `AuthenticationProps`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Authentication {
    pub enable: bool,
    pub username: String,
    pub password: String,
}

/// FlClash: lib/models/config.dart (`defaultUserAgents`).
pub const DEFAULT_USER_AGENTS: [&str; 2] = ["clash-verge/v2.4.2", "ClashforWindows/0.19.23"];
/// FlClash: lib/common/constant.dart (`delayTestTimeoutOptions`, `defaultDelayTestTimeout`).
pub const DELAY_TEST_TIMEOUTS: [i64; 5] = [500, 1000, 2000, 5000, 8000];
pub const DEFAULT_DELAY_TEST_TIMEOUT: i64 = 8000;

impl Settings {
    pub fn migrate(&mut self) {
        if let Some(i) = self.legacy_accent.take() {
            let accents = crate::theme::ACCENTS;
            self.primary_color = Some(accents[i.min(accents.len() - 1)]);
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            primary_color: Some(crate::colors::DEFAULT_PRIMARY),
            primary_colors: crate::theme::ACCENTS.to_vec(),
            color_style: crate::colors::VIVID,
            legacy_accent: None,
            theme_mode: 0,
            mode: 0,
            proxies: ProxiesStyle::default(),
            dashboard: None,
            mitm: MitmSettings::default(),
            geo_auto_update: true,
            geo_update_interval: 24,
            geox_url: crate::resources::default_urls(),
            pure_black: false,
            developer_mode: false,
            auto_check_update: true,
            general: General::default(),
            access_control: Default::default(),
            dav: None,
            restore_override: false,
            network: Network::default(),
            dns_override: Default::default(),
            general_override: Default::default(),
            added_rules: Vec::new(),
            filters: Vec::new(),
            scripts: Vec::new(),
            hide_ip: false,
            service_order: Vec::new(),
            disabled_services: Vec::new(),
            table_column_widths: BTreeMap::new(),
            exclude_ssids: Vec::new(),
            floating_navigation_bar: true,
            tab_animation: 1,
            sidebar_expanded: true,
            font_family: None,
            text_scale: TextScale::default(),
            editor_line_wrap: false,
            editor_font_size: 0,
            rule_sets: Vec::new(),
            icon_sets: Vec::new(),
            custom_proxies: Vec::new(),
            mitm_modules: Vec::new(),
            tailscale: Default::default(),
        }
    }
}

/// FlClash: lib/models/clash_config.dart (`Mitm`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct MitmSettings {
    pub enable: bool,
    pub hostname: Vec<String>,
    pub capture: bool,
    /// None keeps the platform's limit.
    pub capture_entries: Option<i64>,
    pub skip_server_cert_verify: bool,
    pub auto_quic_block: bool,
    pub h2: bool,
    pub decrypt_untrusted: bool,
    pub trusted_fingerprint: Option<String>,
}

impl Default for MitmSettings {
    fn default() -> Self {
        MitmSettings {
            enable: false,
            hostname: Vec::new(),
            capture: false,
            capture_entries: None,
            skip_server_cert_verify: false,
            auto_quic_block: true,
            h2: false,
            decrypt_untrusted: false,
            trusted_fingerprint: None,
        }
    }
}

/// FlClash: lib/models/config.dart (`ProxiesStyleProps`).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ProxiesStyle {
    /// 0 tab, 1 list.
    pub kind: i32,
    /// 0 default, 1 delay, 2 name.
    pub sort: i32,
    /// 0 tight, 1 standard, 2 loose.
    pub layout: i32,
    /// 0 compact, 1 standard, 2 loose.
    pub card: i32,
    /// 0 filled, 1 plain, 2 hidden.
    pub icon: i32,
    pub hide_timeout: bool,
    /// Where releases up to rs.15 kept the unfolded groups, for every profile at once.
    #[serde(rename = "unfold", skip_serializing)]
    pub legacy_unfold: Vec<String>,
}

impl Default for ProxiesStyle {
    fn default() -> Self {
        ProxiesStyle {
            kind: 1,
            sort: 0,
            layout: 1,
            card: 1,
            icon: 0,
            hide_timeout: false,
            legacy_unfold: Vec::new(),
        }
    }
}

/// From the `subscription-userinfo` header. FlClash: lib/models/profile.dart (`SubscriptionInfo`).
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Subscription {
    pub upload: i64,
    pub download: i64,
    pub total: i64,
    /// Unix seconds, 0 for none.
    pub expire: i64,
}

impl Subscription {
    /// `SubscriptionInfo.formHString`.
    pub fn parse(header: &str) -> Subscription {
        let mut sub = Subscription::default();
        for field in header.split(';') {
            let Some((key, value)) = field.split_once('=') else {
                continue;
            };
            let value = value.trim();
            let Some(n) = value.parse::<i64>().ok().or_else(|| {
                value
                    .parse::<f64>()
                    .ok()
                    .filter(|f| f.is_finite())
                    .map(|f| f.trunc() as i64)
            }) else {
                continue;
            };
            match key.trim().to_ascii_lowercase().as_str() {
                "upload" => sub.upload = n,
                "download" => sub.download = n,
                "total" => sub.total = n,
                "expire" => sub.expire = n,
                _ => {}
            }
        }
        sub
    }
}

/// One day. FlClash: lib/common/constant.dart (`defaultUpdateDuration`).
pub const DEFAULT_UPDATE_MINUTES: u64 = 24 * 60;
/// One year, so the interval in seconds stays far from overflow.
pub const MAX_UPDATE_MINUTES: u64 = 365 * 24 * 60;

fn yes() -> bool {
    true
}

fn default_interval() -> u64 {
    DEFAULT_UPDATE_MINUTES
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Profile {
    pub id: String,
    /// The label as the user or the download named it; empty falls back to `default_label`.
    pub name: String,
    pub url: String,
    /// "url", "file" or "custom" (`ProfileType`); empty in files written before it existed,
    /// read as "url" when there is a url.
    pub kind: String,
    /// Unix seconds of the last successful download or save.
    pub updated: u64,
    #[serde(default = "yes")]
    pub auto_update: bool,
    #[serde(default = "default_interval")]
    pub interval_minutes: u64,
    pub age_key: String,
    pub subscription: Option<Subscription>,
    /// The proxy picked in each group, handed to `config.apply` as `selection`.
    pub selection: BTreeMap<String, String>,
    pub overrides: crate::custom_profile::ProfileOverrides,
    /// `exitTargets`: where each custom exit of the added rules and modules goes.
    pub exit_targets: BTreeMap<String, String>,
    /// `scriptId`: the script run over the profile before it is applied; never on a custom one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub script_id: Option<String>,
    /// `currentGroupName`: the tab open on the proxies page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_group: Option<String>,
    /// `unfoldSet`: the groups unfolded in the list style.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unfold: Vec<String>,
}

impl Default for Profile {
    fn default() -> Self {
        Profile {
            id: String::new(),
            name: String::new(),
            url: String::new(),
            kind: String::new(),
            updated: 0,
            auto_update: true,
            interval_minutes: DEFAULT_UPDATE_MINUTES,
            age_key: String::new(),
            subscription: None,
            selection: BTreeMap::new(),
            overrides: Default::default(),
            exit_targets: BTreeMap::new(),
            script_id: None,
            current_group: None,
            unfold: Vec::new(),
        }
    }
}

impl Profile {
    pub fn is_url(&self) -> bool {
        self.kind == "url" || (self.kind.is_empty() && !self.url.is_empty())
    }

    pub fn is_custom(&self) -> bool {
        self.kind == crate::custom_profile::KIND
    }

    /// `realLabel`: the label, else the url's host, else the id.
    pub fn label(&self) -> String {
        if !self.name.trim().is_empty() {
            return self.name.clone();
        }
        host_of(&self.url).unwrap_or_else(|| self.id.clone())
    }

    /// `exportFileName`.
    pub fn export_name(&self) -> String {
        let label = self.label();
        let lower = label.to_lowercase();
        if lower.ends_with(".yaml") || lower.ends_with(".yml") {
            label
        } else {
            format!("{label}.yaml")
        }
    }

    /// `realAutoUpdate` and the check in `autoUpdateProfiles`.
    pub fn due(&self, now: u64) -> bool {
        let every = self.interval_minutes.max(1).saturating_mul(60);
        self.is_url() && self.auto_update && self.updated.saturating_add(every) <= now
    }
}

pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit('@').next()?;
    let host = if host.starts_with('[') {
        host.split(']').next().map(|h| format!("{h}]"))?
    } else {
        host.split(':').next()?.to_string()
    };
    (!host.is_empty()).then_some(host)
}

/// `Migration.currentVersion` for `state.json`: a file with a higher one is a newer app's.
pub const STATE_VERSION: i64 = 1;

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct State {
    pub version: i64,
    pub settings: Settings,
    pub profiles: Vec<Profile>,
    pub active: Option<String>,
    pub proxy_groups: Vec<crate::custom_profile::ProxyGroupRow>,
    pub profile_rules: Vec<crate::custom_profile::ProfileRule>,
    pub proxy_dialers: Vec<crate::custom_profile::ProxyDialer>,
    pub disabled_rules: Vec<crate::custom_profile::DisabledRule>,
    pub icon_records: Vec<crate::icon_picker::IconRecord>,
    /// The new custom profile whose page is open, with the label it was created with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_custom: Option<(String, String)>,
}

impl State {
    pub fn migrate(&mut self) {
        self.settings.migrate();
        let unfold = std::mem::take(&mut self.settings.proxies.legacy_unfold);
        let active = self.active.as_deref();
        if let Some(p) = self
            .profiles
            .iter_mut()
            .find(|p| Some(p.id.as_str()) == active)
        {
            if p.unfold.is_empty() {
                p.unfold = unfold;
            }
        }
    }

    /// `optimizeLabel`: the name, else the default label, with a `(n)` suffix when taken.
    pub fn unique_profile_name(&self, id: &str, name: &str, url: &str) -> String {
        let fallback = host_of(url).unwrap_or_else(|| id.to_string());
        crate::rule_sets::unique_label(name, &fallback, |label| {
            self.profiles
                .iter()
                .any(|p| p.id != id && p.name.trim() == label)
        })
    }
}

/// Why `state.json` could not be taken as it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// Unreadable; `kept` when it was moved to `state.json.broken` before anything is saved.
    Broken {
        kept: bool,
    },
    Newer(i64),
}

impl Trouble {
    pub fn tip(&self) -> (&'static str, String) {
        match self {
            Trouble::Broken { kept: true } => (
                "数据已损坏",
                "无法读取保存的设置和配置列表，已改用默认设置。原文件已另存为 state.json.broken。"
                    .into(),
            ),
            Trouble::Broken { kept: false } => (
                "数据已损坏",
                "无法读取保存的设置和配置列表，也未能另存原文件。为免覆盖原文件，本次的改动不会保存。"
                    .into(),
            ),
            Trouble::Newer(version) => (
                "数据来自更新的版本",
                format!(
                    "保存的数据由更新版本的应用写入（数据版本 {version}，当前为 {STATE_VERSION}）。为免损坏，本次的改动不会保存，请更新应用。"
                ),
            ),
        }
    }
}

/// `state.json` as read, and why it could not be taken as it was.
fn read_state(dir: &Path) -> (State, Option<Trouble>) {
    let path = dir.join("state.json");
    let Ok(bytes) = std::fs::read(&path) else {
        return (State::default(), None);
    };
    let version = serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()
        .and_then(|v| v.get("version")?.as_i64())
        .unwrap_or(0);
    if version > STATE_VERSION {
        let state = serde_json::from_slice(&bytes).unwrap_or_default();
        return (state, Some(Trouble::Newer(version)));
    }
    match serde_json::from_slice(&bytes) {
        Ok(state) => (state, None),
        Err(_) => {
            let kept = std::fs::rename(&path, dir.join("state.json.broken")).is_ok();
            (State::default(), Some(Trouble::Broken { kept }))
        }
    }
}

pub struct Store {
    pub dir: PathBuf,
    pub state: State,
    pub trouble: Option<Trouble>,
    read_only: bool,
    generation: AtomicU64,
    written: Arc<Mutex<u64>>,
    /// Flushes what `save_later` wrote to the disk, off the caller's thread.
    syncer: OnceLock<Sender<()>>,
    /// `state.json` as this store last read or wrote it; another writer changes it.
    seen: Mutex<Option<FileStamp>>,
}

/// A serialized state and its generation, taken while the store was locked.
type Snapshot = (u64, Vec<u8>);

/// What tells one `state.json` from the next: every write renames a new file in.
type FileStamp = (u64, u64, i64, i64);

fn file_stamp(dir: &Path) -> Option<FileStamp> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(dir.join("state.json")).ok()?;
    Some((m.ino(), m.len(), m.mtime(), m.mtime_nsec()))
}

/// A write lagging behind a later save must not put the older state back. `sync` waits for
/// the disk; without it the file is in place for every reader at once and reaches the disk
/// later. False when nothing was written.
fn write_state(
    dir: &Path,
    written: &Mutex<u64>,
    (generation, bytes): Snapshot,
    sync: bool,
) -> bool {
    let mut last = written.locked();
    if generation <= *last {
        return false;
    }
    *last = generation;
    let tmp = dir.join("state.json.part");
    let target = dir.join("state.json");
    let result = if sync {
        write_synced(&tmp, &bytes, &target)
    } else {
        std::fs::write(&tmp, &bytes).and_then(|_| std::fs::rename(&tmp, &target))
    };
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        report_write_failure(format!("state.json write failed: {e}"));
        return false;
    }
    true
}

/// FlClash's `writeAsStringAtomically`: the temp file reaches the disk before it replaces the old one.
fn write_synced(tmp: &Path, bytes: &[u8], target: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = std::fs::File::create(tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(tmp, target)?;
    if let Some(dir) = target.parent() {
        let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
    }
    Ok(())
}

type FailureHook = Box<dyn Fn(String) + Send + Sync>;

static WRITE_FAILURE: OnceLock<FailureHook> = OnceLock::new();

pub fn on_write_failure(hook: impl Fn(String) + Send + Sync + 'static) {
    let _ = WRITE_FAILURE.set(Box::new(hook));
}

fn report_write_failure(text: String) {
    match WRITE_FAILURE.get() {
        Some(hook) => hook(text),
        None => eprintln!("{text}"),
    }
}

pub fn mode_name(mode: i32) -> &'static str {
    match mode {
        1 => "global",
        2 => "direct",
        _ => "rule",
    }
}

/// `checkCertificate` for every request the app makes itself, as FlClash's `HttpOverrides`.
static CHECK_CERTIFICATE: AtomicBool = AtomicBool::new(true);

pub fn check_certificate() -> bool {
    CHECK_CERTIFICATE.load(Ordering::Relaxed)
}

pub fn tls_config() -> ureq::tls::TlsConfig {
    tls_config_for(check_certificate())
}

pub fn tls_config_for(check: bool) -> ureq::tls::TlsConfig {
    let builder = ureq::tls::TlsConfig::builder().disable_verification(!check);
    if check {
        builder.root_certs(trusted_roots()).build()
    } else {
        builder.build()
    }
}

/// `trustCoreRoots`: the bundle the core embeds, filled only by release CI.
const CORE_ROOTS: &[u8] = include_bytes!("../../concord/assets/ca-certificates.crt");

/// `TrustedCertificateStore`: the system's CAs less those turned off, and the user's own.
fn root_dirs() -> ([PathBuf; 3], PathBuf) {
    let user = unsafe { libc::getuid() } / 100_000;
    let user_dir = PathBuf::from(format!("/data/misc/user/{user}"));
    (
        [
            "/apex/com.android.conscrypt/cacerts".into(),
            "/system/etc/security/cacerts".into(),
            user_dir.join("cacerts-added"),
        ],
        user_dir.join("cacerts-removed"),
    )
}

/// Mozilla's (`webpki-roots`) only when none of these holds a certificate.
fn trusted_roots() -> ureq::tls::RootCerts {
    static ROOTS: Mutex<Option<(Vec<Option<std::time::SystemTime>>, ureq::tls::RootCerts)>> =
        Mutex::new(None);
    let (dirs, removed) = root_dirs();
    let stamp: Vec<_> = dirs
        .iter()
        .chain([&removed])
        .map(|d| std::fs::metadata(d).and_then(|m| m.modified()).ok())
        .collect();
    let mut cached = ROOTS.locked();
    if let Some((at, roots)) = cached.as_ref() {
        if *at == stamp {
            return roots.clone();
        }
    }
    let turned_off: std::collections::HashSet<std::ffi::OsString> = std::fs::read_dir(&removed)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    let mut certs = certificates(CORE_ROOTS);
    for (i, dir) in dirs.iter().enumerate() {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let system = i < 2;
            if system && turned_off.contains(&entry.file_name()) {
                continue;
            }
            if let Ok(bytes) = std::fs::read(entry.path()) {
                certs.extend(certificates(&bytes));
            }
        }
    }
    let roots = if certs.is_empty() {
        ureq::tls::RootCerts::WebPki
    } else {
        ureq::tls::RootCerts::from(certs)
    };
    *cached = Some((stamp, roots.clone()));
    roots
}

/// PEM as the system keeps them, or DER as the user's are written.
fn certificates(bytes: &[u8]) -> Vec<ureq::tls::Certificate<'static>> {
    let pem: Vec<_> = ureq::tls::parse_pem(bytes)
        .map_while(Result::ok)
        .filter_map(|item| match item {
            ureq::tls::PemItem::Certificate(c) => Some(c),
            _ => None,
        })
        .collect();
    if pem.is_empty() && bytes.first() == Some(&0x30) {
        return vec![ureq::tls::Certificate::from_der(bytes).to_owned()];
    }
    pem
}

fn follow_certificate(state: &State) {
    let check = state.settings.general.check_certificate;
    CHECK_CERTIFICATE.store(check, Ordering::Relaxed);
}

impl Store {
    pub fn open(home: &Path) -> Store {
        let dir = home.join("ui");
        let _ = std::fs::create_dir_all(dir.join("profiles"));
        let (mut state, trouble) = read_state(&dir);
        let read_only = matches!(
            trouble,
            Some(Trouble::Newer(_) | Trouble::Broken { kept: false })
        );
        state.migrate();
        follow_certificate(&state);
        if !read_only {
            state.version = STATE_VERSION;
        }
        let mut store = Store {
            dir,
            state,
            trouble,
            read_only,
            generation: AtomicU64::new(0),
            written: Arc::default(),
            syncer: OnceLock::new(),
            seen: Mutex::new(None),
        };
        *store.seen.locked() = file_stamp(&store.dir);
        store.discard_new_custom();
        store
    }

    /// `open` without the new custom page's discard: the agent's, which must not drop a
    /// draft the window still shows.
    pub fn open_headless(home: &Path) -> Store {
        let dir = home.join("ui");
        let _ = std::fs::create_dir_all(dir.join("profiles"));
        let (mut state, trouble) = read_state(&dir);
        let read_only = matches!(
            trouble,
            Some(Trouble::Newer(_) | Trouble::Broken { kept: false })
        );
        state.migrate();
        follow_certificate(&state);
        if !read_only {
            state.version = STATE_VERSION;
        }
        let seen = Mutex::new(file_stamp(&dir));
        Store {
            dir,
            state,
            trouble,
            read_only,
            generation: AtomicU64::new(0),
            written: Arc::default(),
            syncer: OnceLock::new(),
            seen,
        }
    }

    /// Takes in what another writer saved since this store last read or wrote the file.
    /// True when the state in memory changed.
    pub fn refresh(&mut self) -> bool {
        if self.read_only {
            return false;
        }
        let now = file_stamp(&self.dir);
        let mut seen = self.seen.locked();
        if now.is_none() || *seen == now {
            return false;
        }
        *seen = now;
        drop(seen);
        let (mut state, trouble) = read_state(&self.dir);
        if trouble.is_some() {
            return false;
        }
        state.migrate();
        state.version = STATE_VERSION;
        follow_certificate(&state);
        self.state = state;
        true
    }

    /// The new custom page's discard on dispose, for a process that ended with it open.
    pub fn discard_new_custom(&mut self) {
        if self.read_only {
            return;
        }
        let Some((id, label)) = self.state.new_custom.take() else {
            return;
        };
        if crate::custom_profile::is_untouched(&self.state, &id, &label) {
            self.remove(&id);
        } else {
            self.save();
        }
    }

    fn snapshot(&self) -> Option<Snapshot> {
        follow_certificate(&self.state);
        if self.read_only {
            return None;
        }
        let bytes = serde_json::to_vec_pretty(&self.state).ok()?;
        Some((self.generation.fetch_add(1, Ordering::SeqCst) + 1, bytes))
    }

    /// Changes stay in memory: the saved state is broken or from a newer version.
    pub fn read_only(&self) -> bool {
        self.read_only
    }

    pub fn save(&self) {
        self.write(true);
    }

    /// `save` with the wait for the disk on the store's syncer thread, for callers on the UI
    /// thread. The file itself is replaced at once, so the agent reads the change.
    pub fn save_later(&self) {
        self.write(false);
    }

    fn write(&self, sync: bool) {
        let Some(snapshot) = self.snapshot() else {
            return;
        };
        if !write_state(&self.dir, &self.written, snapshot, sync) {
            return;
        }
        *self.seen.locked() = file_stamp(&self.dir);
        if sync {
            return;
        }
        let syncer = self.syncer.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<()>();
            let dir = self.dir.clone();
            let _ = std::thread::Builder::new()
                .name("state-sync".into())
                .spawn(move || {
                    while rx.recv().is_ok() {
                        while rx.try_recv().is_ok() {}
                        let _ =
                            std::fs::File::open(dir.join("state.json")).and_then(|f| f.sync_all());
                        let _ = std::fs::File::open(&dir).and_then(|d| d.sync_all());
                    }
                });
            tx
        });
        let _ = syncer.send(());
    }

    /// Before the data is cleared: waits out a write in progress, drops the queued ones and
    /// keeps every later change in memory.
    /// Returns what `resume_saving` puts back when the clear fails.
    pub fn stop_saving(&mut self) -> (bool, u64) {
        let mut written = self.written.locked();
        let previous = (self.read_only, *written);
        *written = u64::MAX;
        drop(written);
        self.read_only = true;
        previous
    }

    /// A clear that failed: saving resumes and the state in memory is written again.
    pub fn resume_saving(&mut self, (read_only, written): (bool, u64)) {
        *self.written.locked() = written;
        self.read_only = read_only;
        self.save();
    }

    pub fn profile_path(&self, id: &str) -> PathBuf {
        self.dir.join("profiles").join(format!("{id}.yaml"))
    }

    pub fn active(&self) -> Option<&Profile> {
        let id = self.state.active.as_ref()?;
        self.state.profiles.iter().find(|p| &p.id == id)
    }

    /// `recoverMissingProfile`: a current id no profile has moves to the first profile.
    pub fn recover_missing_profile(&mut self) -> bool {
        let missing = self.state.active.is_some() && self.active().is_none();
        let Some(first) = self.state.profiles.first().filter(|_| missing) else {
            return false;
        };
        self.state.active = Some(first.id.clone());
        true
    }

    pub fn profile_mut(&mut self, id: &str) -> Option<&mut Profile> {
        self.state.profiles.iter_mut().find(|p| p.id == id)
    }

    pub fn remove(&mut self, id: &str) {
        self.state.profiles.retain(|p| p.id != id);
        crate::custom_profile::remove_profile(&mut self.state, id);
        if !self.read_only {
            let _ = std::fs::remove_file(self.profile_path(id));
        }
        if self.state.active.as_deref() == Some(id) {
            self.state.active = self.state.profiles.first().map(|p| p.id.clone());
        }
        self.save();
    }
}

/// One `Store` shared by the threads of a process and, through `ui/state.lock`, with the
/// other process: each `locked` takes the file lock, reads what the other saved, and holds
/// the lock until the guard drops, so a change is made to the newest state and saved before
/// anyone else reads.
thread_local! {
    /// Store guards this thread holds: the lock is shared with the agent's process, so a call
    /// to the agent made under it can wait on itself (see `agent_link::AgentLink::call`).
    static HELD: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Whether this thread holds the store's lock now.
pub fn held_here() -> bool {
    HELD.with(|h| h.get() > 0)
}

pub struct SharedStore {
    store: Mutex<Store>,
    lock: Option<std::fs::File>,
}

pub struct StoreGuard<'a> {
    store: std::sync::MutexGuard<'a, Store>,
    held: Option<&'a std::fs::File>,
}

impl SharedStore {
    pub fn new(store: Store) -> SharedStore {
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(store.dir.join("state.lock"))
            .ok();
        SharedStore {
            store: Mutex::new(store),
            lock,
        }
    }

    pub fn locked(&self) -> StoreGuard<'_> {
        let mut store = self.store.locked();
        let held = self
            .lock
            .as_ref()
            .filter(|f| crate::flock::lock(f, libc::LOCK_EX).is_ok());
        store.refresh();
        HELD.with(|h| h.set(h.get() + 1));
        StoreGuard { store, held }
    }
}

impl Drop for StoreGuard<'_> {
    fn drop(&mut self) {
        HELD.with(|h| h.set(h.get().saturating_sub(1)));
        if let Some(file) = self.held {
            let _ = crate::flock::lock(file, libc::LOCK_UN);
        }
    }
}

impl std::ops::Deref for StoreGuard<'_> {
    type Target = Store;

    fn deref(&self) -> &Store {
        &self.store
    }
}

impl std::ops::DerefMut for StoreGuard<'_> {
    fn deref_mut(&mut self) -> &mut Store {
        &mut self.store
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guard_marks_its_thread_while_held() {
        let home = std::env::temp_dir().join(format!("seasoncat-held-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&home);
        let shared = SharedStore::new(Store::open_headless(&home));
        assert!(!held_here());
        {
            let _guard = shared.locked();
            assert!(held_here());
            let other = std::thread::spawn(held_here).join().unwrap();
            assert!(!other, "another thread holds nothing");
        }
        assert!(!held_here());
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn root_certificates_are_read_as_pem_or_der() {
        let der = [0x30, 0x03, 0x02, 0x01, 0x01];
        let pem = b"-----BEGIN CERTIFICATE-----\nMAMCAQE=\n-----END CERTIFICATE-----\nCertificate:\n  Data: 1\n";
        let read = certificates(pem);
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].der(), der);
        assert_eq!(certificates(&der)[0].der(), der);
        assert!(certificates(b"not a certificate").is_empty());
        assert!(certificates(b"").is_empty());
    }

    #[test]
    fn state_survives_a_round_trip() {
        let home = std::env::temp_dir().join(format!("sc-store-{}", std::process::id()));
        let mut store = Store::open(&home);
        store.state.settings.primary_color = None;
        store.state.settings.color_style = 2;
        store.state.profiles.push(Profile {
            id: "1".into(),
            name: "a".into(),
            ..Default::default()
        });
        store.state.active = Some("1".into());
        store.save();
        let again = Store::open(&home);
        assert!(again.state.profiles[0].auto_update);
        assert!(again.state.settings.geo_auto_update);
        assert_eq!(again.state.settings.geo_update_interval, 24);
        assert_eq!(again.state, store.state);
        assert_eq!(again.active().unwrap().name, "a");
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn a_missing_current_profile_falls_back_to_the_first() {
        let home = std::env::temp_dir().join(format!("sc-store-recover-{}", std::process::id()));
        let mut store = Store::open(&home);
        store.state.active = Some("gone".into());
        assert!(!store.recover_missing_profile());
        assert_eq!(store.state.active.as_deref(), Some("gone"));
        for id in ["a", "b"] {
            store.state.profiles.push(Profile {
                id: id.into(),
                ..Default::default()
            });
        }
        assert!(store.recover_missing_profile());
        assert_eq!(store.active().unwrap().id, "a");
        store.state.active = Some("b".into());
        assert!(!store.recover_missing_profile());
        store.state.active = None;
        assert!(!store.recover_missing_profile());
        assert_eq!(store.state.active, None);
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn a_broken_or_newer_state_is_not_written_over() {
        let home = std::env::temp_dir().join(format!("sc-store-trouble-{}", std::process::id()));
        let dir = home.join("ui");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("state.json"), b"{\"profiles\": 3").unwrap();
        let store = Store::open(&home);
        assert_eq!(store.trouble, Some(Trouble::Broken { kept: true }));
        assert_eq!(
            std::fs::read(dir.join("state.json.broken")).unwrap(),
            b"{\"profiles\": 3"
        );
        store.save();
        assert_eq!(Store::open(&home).trouble, None);
        let newer = format!(r#"{{"version": {}, "active": "9"}}"#, STATE_VERSION + 1);
        std::fs::write(dir.join("state.json"), &newer).unwrap();
        let mut store = Store::open(&home);
        assert_eq!(store.trouble, Some(Trouble::Newer(STATE_VERSION + 1)));
        assert_eq!(store.state.active.as_deref(), Some("9"));
        store.state.active = None;
        store.save();
        assert_eq!(
            std::fs::read_to_string(dir.join("state.json")).unwrap(),
            newer
        );
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn only_the_newest_snapshot_is_written() {
        let home = std::env::temp_dir().join(format!("sc-store-order-{}", std::process::id()));
        let store = Store::open(&home);
        let read = || std::fs::read(store.dir.join("state.json")).unwrap();
        assert!(write_state(
            &store.dir,
            &store.written,
            (2, b"new".to_vec()),
            true
        ));
        assert!(!write_state(
            &store.dir,
            &store.written,
            (1, b"old".to_vec()),
            false
        ));
        assert_eq!(read(), b"new");
        assert!(write_state(
            &store.dir,
            &store.written,
            (3, b"newer".to_vec()),
            false
        ));
        assert_eq!(read(), b"newer");
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn older_accent_index_becomes_the_primary_colour() {
        let mut s: Settings = serde_json::from_str(r#"{"accent":2}"#).unwrap();
        s.migrate();
        assert_eq!(s.primary_color, Some(crate::theme::ACCENTS[2]));
        assert!(!serde_json::to_string(&s).unwrap().contains("accent"));
        let mut s: Settings = serde_json::from_str(r#"{"primary_color":null}"#).unwrap();
        s.migrate();
        assert_eq!(s.primary_color, None);
        assert_eq!(s.primary_colors, crate::theme::ACCENTS);
    }

    #[test]
    fn older_settings_take_the_geo_defaults() {
        let s: Settings = serde_json::from_str(r#"{"accent":2}"#).unwrap();
        assert!(s.geo_auto_update && s.geox_url.len() == 3 && !s.mitm.capture);
    }

    #[test]
    fn older_settings_float_the_dock_and_fade_tabs() {
        let s: Settings = serde_json::from_str(r#"{"accent":2}"#).unwrap();
        assert!(s.floating_navigation_bar && s.sidebar_expanded);
        assert_eq!(s.tab_animation, 1);
        assert_eq!(s.font_family, None);
        assert_eq!(s.text_scale, TextScale::default());
    }

    #[test]
    fn the_general_overrides_start_empty_and_saved_keys_stay() {
        assert!(Settings::default().general_override.keys.is_empty());
        let saved = r#"{"general_override_legacy":true,"general_override":{"keys":["unified-delay","tcp-concurrent","ipv6"],"model":{"ipv6":true}}}"#;
        let mut s: Settings = serde_json::from_str(saved).unwrap();
        s.migrate();
        assert_eq!(s.general_override.keys.len(), 3);
        assert_eq!(s.general_override.model["ipv6"], true);
    }

    #[test]
    fn an_untouched_new_custom_profile_left_open_is_discarded() {
        let home = std::env::temp_dir().join(format!("sc-new-custom-{}", std::process::id()));
        let mut store = Store::open(&home);
        for id in ["1", "2"] {
            let p = crate::custom_profile::new_profile(id.into(), "未命名", 1);
            store.state.profiles.push(p);
        }
        store.state.profiles[1].name = "家".into();
        store.state.new_custom = Some(("1".into(), "未命名".into()));
        store.save();
        let again = Store::open(&home);
        let ids: Vec<&str> = again.state.profiles.iter().map(|p| p.id.as_str()).collect();
        assert_eq!((ids, &again.state.new_custom), (vec!["2"], &None));
        store.state.new_custom = Some(("2".into(), "未命名".into()));
        store.save();
        let again = Store::open(&home);
        assert_eq!(
            (again.state.profiles.len(), &again.state.new_custom),
            (2, &None)
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_stored_locale_is_ignored() {
        let s: Settings = serde_json::from_str(r#"{"locale":"en_US","mode":2}"#).unwrap();
        assert_eq!(s.mode, 2);
        assert!(!serde_json::to_string(&s).unwrap().contains("locale"));
    }

    #[test]
    fn older_settings_take_flclash_general_defaults() {
        let s: Settings = serde_json::from_str(r#"{"accent":2}"#).unwrap();
        let g = &s.general;
        assert!(!s.developer_mode && s.auto_check_update);
        assert!(g.check_certificate && g.close_connections && g.show_notification_stop_action);
        assert!(!g.open_logs && !g.allow_lan && !g.authentication.enable);
        assert!(g.open_requests);
        assert_eq!((g.mixed_port, g.delay_test_timeout), (7890, 8000));
        assert_eq!(g.user_agents.len(), 2);
    }

    #[test]
    fn request_capture_reads_and_keeps_its_switch() {
        let s: Settings = serde_json::from_str(r#"{"general":{"open_logs":true}}"#).unwrap();
        assert!(s.general.open_requests);
        let s: Settings = serde_json::from_str(r#"{"general":{"open_requests":false}}"#).unwrap();
        assert!(!s.general.open_requests);
        let again: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert!(!again.general.open_requests);
    }

    #[test]
    fn subscription_header_reads_like_flclash() {
        let s = Subscription::parse("upload=10; download=20.7;total=100; expire=1700000000; x=y");
        assert_eq!(
            s,
            Subscription {
                upload: 10,
                download: 20,
                total: 100,
                expire: 1700000000
            }
        );
    }

    #[test]
    fn older_files_read_as_url_profiles_with_auto_update() {
        let p: Profile =
            serde_json::from_str(r#"{"id":"1","url":"https://a.example.com:8443/x"}"#).unwrap();
        assert!(p.is_url() && p.auto_update);
        assert_eq!(p.interval_minutes, DEFAULT_UPDATE_MINUTES);
        assert_eq!(p.label(), "a.example.com");
        assert_eq!(p.export_name(), "a.example.com.yaml");
    }

    #[test]
    fn profile_names_stay_unique() {
        let mut s = State::default();
        s.profiles.push(Profile {
            id: "1".into(),
            name: "a".into(),
            ..Default::default()
        });
        assert_eq!(s.unique_profile_name("2", " a ", ""), "a(1)");
        assert_eq!(s.unique_profile_name("1", "a", ""), "a");
        assert_eq!(
            s.unique_profile_name("2", "", "https://h.example/x"),
            "h.example"
        );
        assert_eq!(s.unique_profile_name("2", "", ""), "2");
        s.profiles[0].name = "a(1)".into();
        assert_eq!(s.unique_profile_name("2", "a(1)", ""), "a(2)");
    }

    #[test]
    fn removing_the_active_profile_moves_on() {
        let home = std::env::temp_dir().join(format!("sc-store-rm-{}", std::process::id()));
        let mut store = Store::open(&home);
        for id in ["1", "2"] {
            store.state.profiles.push(Profile {
                id: id.into(),
                ..Default::default()
            });
        }
        store.state.active = Some("1".into());
        store.remove("1");
        assert_eq!(store.state.active.as_deref(), Some("2"));
        let _ = std::fs::remove_dir_all(home);
    }
    #[test]
    fn two_shared_stores_keep_each_others_changes() {
        let home = std::env::temp_dir().join(format!("sc-store-shared-{}", std::process::id()));
        let a = Arc::new(SharedStore::new(Store::open_headless(&home)));
        let b = Arc::new(SharedStore::new(Store::open_headless(&home)));
        let writer = |s: Arc<SharedStore>, prefix: &'static str| {
            std::thread::spawn(move || {
                for i in 0..100 {
                    let mut store = s.locked();
                    store.state.profiles.push(Profile {
                        id: format!("{prefix}{i}"),
                        ..Default::default()
                    });
                    if i % 2 == 0 {
                        store.save();
                    } else {
                        store.save_later();
                    }
                }
            })
        };
        let (ta, tb) = (writer(a.clone(), "a"), writer(b.clone(), "b"));
        ta.join().unwrap();
        tb.join().unwrap();
        let read = Store::open_headless(&home);
        assert_eq!(read.state.profiles.len(), 200);
        assert_eq!(a.locked().state.profiles.len(), 200);
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn a_headless_open_keeps_the_new_custom_draft() {
        let home = std::env::temp_dir().join(format!("sc-store-draft-{}", std::process::id()));
        let mut store = Store::open(&home);
        let p = crate::custom_profile::new_profile("1".into(), "未命名", 1);
        store.state.profiles.push(p);
        store.state.new_custom = Some(("1".into(), "未命名".into()));
        store.save();
        let headless = Store::open_headless(&home);
        assert_eq!(headless.state.profiles.len(), 1);
        assert!(headless.state.new_custom.is_some());
        let _ = std::fs::remove_dir_all(home);
    }
}
