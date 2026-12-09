//! A FlClash `config.json` read onto this app's settings. FlClash: lib/models/config.dart
//! (`Config`, `AppSettingProps`, `ThemeProps`, `VpnProps`, `NetworkProps`,
//! `ProxiesStyleProps`) and lib/models/clash_config.dart (`PatchClashConfig`).
//!
//! Only what the config carries is written; every other setting keeps its current value.

use crate::store::Settings;
use serde_json::{json, Map, Value};

/// Each mapped setting by its JSON pointer into [Settings], with the value it takes.
pub type Patch = Vec<(&'static str, Value)>;

pub const MIXED_PORT: &str = "/general/mixed_port";

struct Reader<'a> {
    patch: Patch,
    from: &'a Value,
}

impl<'a> Reader<'a> {
    fn get(&self, key: &str) -> Option<&'a Value> {
        self.from.get(key).filter(|v| !v.is_null())
    }

    fn put(&mut self, to: &'static str, value: impl Into<Value>) {
        self.patch.push((to, value.into()));
    }

    fn bool(&mut self, key: &str, to: &'static str) {
        if let Some(v) = self.get(key).and_then(Value::as_bool) {
            self.put(to, v);
        }
    }

    fn int(&mut self, key: &str, to: &'static str) {
        if let Some(v) = self.get(key).and_then(Value::as_i64) {
            self.put(to, v);
        }
    }

    fn text(&mut self, key: &str, to: &'static str) {
        if let Some(v) = self.get(key).and_then(Value::as_str) {
            self.put(to, v);
        }
    }

    fn strings(&mut self, key: &str, to: &'static str) {
        if let Some(v) = self.get(key).and_then(strings) {
            self.put(to, v);
        }
    }

    fn named(&mut self, key: &str, to: &'static str, names: &[&[&str]]) {
        let Some(name) = self.get(key).and_then(Value::as_str) else {
            return;
        };
        if let Some(i) = names.iter().position(|n| n.contains(&name)) {
            self.put(to, i as i64);
        }
    }

    /// A nullable key: present as null clears it, absent keeps the current value.
    fn optional_text(&mut self, key: &str, to: &'static str) {
        match self.from.get(key) {
            Some(Value::Null) => self.put(to, Value::Null),
            Some(Value::String(s)) => self.put(to, s.as_str()),
            _ => {}
        }
    }
}

fn strings(v: &Value) -> Option<Vec<String>> {
    v.as_array()?
        .iter()
        .map(|s| s.as_str().map(str::to_string))
        .collect()
}

fn section<'a>(config: &'a Value, key: &str) -> Reader<'a> {
    static EMPTY: Value = Value::Null;
    Reader {
        patch: Vec::new(),
        from: config.get(key).filter(|v| v.is_object()).unwrap_or(&EMPTY),
    }
}

/// `dashboardWidgetsFromJson`'s names, renamed ones included, as this app's cards.
fn dashboard_card(name: &str) -> Option<&'static str> {
    Some(match name {
        "currentOutbound" => "status",
        "networkSpeed" | "trafficUsage" => "speed",
        "outboundMode" | "outboundModeV2" => "mode",
        "vpnButton" => "vpn",
        "serviceStatus" => "service",
        "profiles" => "profile",
        "proxyGroups" => "groups",
        "connectionStats" | "connections" | "requests" | "dnsQueries" => "stats",
        "intranetIp" | "networkDetection" => "ip",
        "memoryInfo" => "memory",
        _ => return None,
    })
}

fn app_settings(config: &Value) -> Patch {
    let mut r = section(config, "appSettingProps");
    r.bool("developerMode", "/developer_mode");
    r.bool("autoCheckUpdate", "/auto_check_update");
    r.bool("autoRun", "/general/auto_run");
    r.bool("minimizeOnExit", "/general/minimize_on_exit");
    r.bool("hidden", "/general/hidden");
    r.bool(
        "showNotificationStopAction",
        "/general/show_notification_stop_action",
    );
    r.bool("checkCertificate", "/general/check_certificate");
    r.int("delayTestTimeout", "/general/delay_test_timeout");
    r.bool("closeConnections", "/general/close_connections");
    r.bool("onlyStatisticsProxy", "/general/only_statistics_proxy");
    r.bool("openLogs", "/general/open_logs");
    if let Some(s @ ("compatible" | "override")) = r.get("restoreStrategy").and_then(Value::as_str)
    {
        r.put("/restore_override", s == "override");
    }
    r.bool("hideIp", "/hide_ip");
    r.strings("serviceOrder", "/service_order");
    r.strings("disabledServices", "/disabled_services");
    r.bool("floatingNavigationBar", "/floating_navigation_bar");
    r.bool("editorLineWrap", "/editor_line_wrap");
    r.named(
        "editorFontSize",
        "/editor_font_size",
        &[&["standard"], &["large"], &["extraLarge"]],
    );
    match r.get("userAgents").and_then(strings) {
        Some(agents) => r.put("/general/user_agents", agents),
        None => {
            let custom = r.get("customUserAgent").and_then(Value::as_str);
            let custom = custom
                .map(str::trim)
                .filter(|c| !c.is_empty() && !crate::store::DEFAULT_USER_AGENTS.contains(c));
            if let Some(custom) = custom {
                let mut agents: Vec<String> = crate::store::DEFAULT_USER_AGENTS
                    .iter()
                    .map(|s| s.to_string())
                    .collect();
                agents.push(custom.to_string());
                r.put("/general/user_agents", agents);
            }
        }
    }
    match r.get("tabAnimation") {
        Some(_) => r.named("tabAnimation", "/tab_animation", &[&["slide"], &["fade"]]),
        None => {
            if let Some(slide) = r.get("isAnimateToPage").and_then(Value::as_bool) {
                r.put("/tab_animation", if slide { 0 } else { 1 });
            }
        }
    }
    match r.get("sidebarExpanded") {
        Some(_) => r.bool("sidebarExpanded", "/sidebar_expanded"),
        None => r.bool("showLabel", "/sidebar_expanded"),
    }
    if let Some(list) = r.get("filters").and_then(Value::as_array) {
        let filters: Vec<Value> = list
            .iter()
            .filter_map(|f| {
                let label = f.get("label")?.as_str()?;
                let regex = f.get("regex")?.as_str()?;
                Some(json!({"label": label, "regex": regex}))
            })
            .collect();
        r.put("/filters", filters);
    }
    if let Some(tables) = r.get("tableColumnWidths").and_then(Value::as_object) {
        let widths: Map<String, Value> = tables
            .iter()
            .filter_map(|(table, columns)| {
                let columns: Map<String, Value> = columns
                    .as_object()?
                    .iter()
                    .filter_map(|(c, w)| Some((c.clone(), w.as_f64()?.into())))
                    .collect();
                Some((table.clone(), Value::Object(columns)))
            })
            .collect();
        r.put("/table_column_widths", widths);
    }
    if let Some(names) = r.get("dashboardWidgets").and_then(strings) {
        let mut cards: Vec<String> = Vec::new();
        for card in names.iter().filter_map(|n| dashboard_card(n)) {
            if !cards.iter().any(|c| c == card) {
                cards.push(card.to_string());
            }
        }
        r.put("/dashboard", crate::dashboard::normalize(&cards));
    }
    r.patch
}

fn theme(config: &Value) -> Patch {
    let mut r = section(config, "themeProps");
    match r.from.get("primaryColor") {
        Some(Value::Null) => r.put("/primary_color", Value::Null),
        Some(v) => {
            if let Some(c) = v.as_u64().and_then(|c| u32::try_from(c).ok()) {
                r.put("/primary_color", c);
            }
        }
        None => {}
    }
    if let Some(list) = r.get("primaryColors").and_then(Value::as_array) {
        let colors: Option<Vec<u32>> = list
            .iter()
            .map(|c| c.as_u64().and_then(|c| u32::try_from(c).ok()))
            .collect();
        if let Some(colors) = colors {
            r.put("/primary_colors", colors);
        }
    }
    match r.get("colorStyle") {
        Some(_) => r.named(
            "colorStyle",
            "/color_style",
            &[&["vivid"], &["tinted"], &["soft"], &["monochrome"]],
        ),
        None => match r.get("schemeVariant").and_then(Value::as_str) {
            Some("monochrome") => r.put("/color_style", 3),
            Some("tonalSpot" | "neutral") => r.put("/color_style", 2),
            _ => {}
        },
    }
    r.named(
        "themeMode",
        "/theme_mode",
        &[&["system"], &["light"], &["dark"]],
    );
    r.bool("pureBlack", "/pure_black");
    if let Some(scale) = r.get("textScale").filter(|s| s.is_object()) {
        let enable = scale
            .get("enable")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let size = scale.get("scale").and_then(Value::as_f64).unwrap_or(1.0);
        r.put("/text_scale", json!({"enable": enable, "scale": size}));
    }
    r.optional_text("systemFontFamily", "/font_family");
    r.patch
}

fn vpn(config: &Value) -> Patch {
    let mut r = section(config, "vpnProps");
    r.bool("enable", "/network/vpn");
    r.bool("systemProxy", "/network/system_proxy");
    r.bool("ipv6", "/network/ipv6");
    r.bool("allowBypass", "/network/allow_bypass");
    r.bool("dnsHijacking", "/network/dns_hijacking");
    if let Some(access) = r.get("accessControlProps") {
        if serde_json::from_value::<crate::access::AccessControl>(access.clone()).is_ok() {
            r.put("/access_control", access.clone());
        }
    }
    r.patch
}

/// `_withLegacyRouteMode` too: `routeMode` before `bypassPrivateRoute` existed.
fn network(config: &Value) -> (Patch, bool) {
    let mut r = section(config, "networkProps");
    r.strings("bypassDomain", "/network/bypass_domain");
    r.bool("appendSystemDns", "/general/append_system_dns");
    let mut clear_routes = false;
    match r.get("bypassPrivateRoute") {
        Some(_) => r.bool("bypassPrivateRoute", "/network/bypass_private_route"),
        None => {
            if let Some(mode) = r.get("routeMode").and_then(Value::as_str) {
                clear_routes = mode == "bypassPrivate";
                r.put("/network/bypass_private_route", clear_routes);
            }
        }
    }
    if let Some(auth) = r.get("authentication").filter(|a| a.is_object()) {
        let text = |k: &str| auth.get(k).and_then(Value::as_str).unwrap_or_default();
        r.put(
            "/general/authentication",
            json!({
                "enable": auth.get("enable").and_then(Value::as_bool).unwrap_or(false),
                "username": text("username"),
                "password": text("password"),
            }),
        );
    }
    (r.patch, clear_routes)
}

fn proxies_style(config: &Value) -> Patch {
    let mut r = section(config, "proxiesStyleProps");
    r.named("type", "/proxies/kind", &[&["tab"], &["list"]]);
    r.named(
        "sortType",
        "/proxies/sort",
        &[&["none"], &["delay"], &["name"]],
    );
    r.named(
        "layout",
        "/proxies/layout",
        &[&["tight"], &["standard"], &["loose"]],
    );
    if r.get("cardType").is_some() {
        let names: &[&[&str]] = &[
            &["compact", "min"],
            &["standard", "shrink"],
            &["loose", "expand"],
        ];
        r.named("cardType", "/proxies/card", names);
        if r.patch.last().is_none_or(|(p, _)| *p != "/proxies/card") {
            r.put("/proxies/card", 1);
        }
    }
    if r.get("iconStyle").is_some() {
        let names: &[&[&str]] = &[
            &["filled", "standard"],
            &["plain", "icon"],
            &["hidden", "none"],
        ];
        r.named("iconStyle", "/proxies/icon", names);
        if r.patch.last().is_none_or(|(p, _)| *p != "/proxies/icon") {
            r.put("/proxies/icon", 0);
        }
    }
    r.bool("hideTimeoutProxies", "/proxies/hide_timeout");
    r.patch
}

/// `DnsOverrideKey`s a config saved before the key set existed overrode.
const LEGACY_DNS_KEYS: [&str; 20] = [
    "enable",
    "listen",
    "use-hosts",
    "use-system-hosts",
    "ipv6",
    "respect-rules",
    "prefer-h3",
    "enhanced-mode",
    "fake-ip-range",
    "fake-ip-filter",
    "default-nameserver",
    "nameserver-policy",
    "nameserver",
    "fallback",
    "proxy-server-nameserver",
    "fallback-filter.geoip",
    "fallback-filter.geoip-code",
    "fallback-filter.geosite",
    "fallback-filter.ipcidr",
    "fallback-filter.domain",
];

/// `_withLegacyDnsOverrideKeys` and `_withLegacyOverrideDns`, then the picked DNS keys.
fn dns_override(config: &Value, clash: &Value) -> Option<Value> {
    let mut clash = clash.clone();
    let has_keys = clash.get("dns-override-keys").is_some_and(Value::is_array);
    if !has_keys && clash.get("dns").is_none() {
        return None;
    }
    if !has_keys {
        clash["dns-override-keys"] = json!(LEGACY_DNS_KEYS);
    }
    let on = config.get("overrideDns").map(|on| on == &Value::Bool(true));
    let keys = strings(&clash["dns-override-keys"]).unwrap_or_default();
    let kept: Vec<String> = keys
        .into_iter()
        .filter(|k| crate::overrides::DNS_KEYS.iter().any(|d| d.path == k))
        .filter(|k| on.is_none_or(|on| on && crate::overrides::DNS.allowed.contains(&k.as_str())))
        .collect();
    clash["dns-override-keys"] = json!(kept);
    Some(crate::flclash_db::overrides(&clash)["dns"].clone())
}

/// `_withLegacyGeneralOverrideKeys` and `_withLegacyTestUrl`, then the picked general keys.
fn general_override(config: &Value, clash: &Value) -> Value {
    let legacy_url = config
        .pointer("/appSettingProps/testUrl")
        .and_then(Value::as_str)
        .filter(|u| !u.is_empty() && clash.get("test-url").is_none());
    let test_url = clash.get("test-url").and_then(Value::as_str).or(legacy_url);
    let keys = match clash.get("general-override-keys").and_then(strings) {
        Some(keys) => keys,
        None => {
            let mut keys: Vec<String> = ["unified-delay", "tcp-concurrent", "ipv6"]
                .iter()
                .map(|k| k.to_string())
                .collect();
            if test_url.is_some_and(|u| u != crate::profile::DEFAULT_TEST_URL) {
                keys.push("test-url".into());
            }
            keys
        }
    };
    let keys: Vec<String> = keys
        .into_iter()
        .filter(|k| crate::overrides::GENERAL_KEYS.iter().any(|g| g.path == k))
        .collect();
    let mut model = Map::new();
    for key in &keys {
        let value = match key.as_str() {
            "test-url" => test_url.map(Value::from),
            other => clash.get(other).filter(|v| v.is_boolean()).cloned(),
        };
        if let Some(value) = value {
            model.insert(key.clone(), value);
        }
    }
    json!({"keys": keys, "model": model})
}

fn mitm(clash: &Value) -> Option<Value> {
    let m = clash.get("mitm").filter(|m| m.is_object())?;
    let flag = |k: &str, default: bool| m.get(k).and_then(Value::as_bool).unwrap_or(default);
    let hostname = m.get("hostname").and_then(strings).unwrap_or_default();
    Some(json!({
        "enable": flag("enable", false),
        "hostname": hostname,
        "capture": flag("capture", false),
        "capture_entries": m.get("capture-entries").and_then(Value::as_i64),
        "skip_server_cert_verify": flag("skip-server-cert-verify", false),
        "auto_quic_block": flag("auto-quic-block", true),
        "h2": flag("h2", false),
        "decrypt_untrusted": flag("decrypt-untrusted", false),
        "trusted_fingerprint": m.get("trusted-fingerprint").and_then(Value::as_str),
    }))
}

fn clash_config(config: &Value, clear_routes: bool) -> Patch {
    let mut r = section(config, "patchClashConfig");
    let clash = r.from;
    if let Some(port) = r.get("mixed-port") {
        r.put(MIXED_PORT, port.clone());
    }
    r.int("port", "/general/http_port");
    r.int("socks-port", "/general/socks_port");
    r.int("redir-port", "/general/redir_port");
    r.int("tproxy-port", "/general/tproxy_port");
    r.named("mode", "/mode", &[&["rule"], &["global"], &["direct"]]);
    r.bool("allow-lan", "/general/allow_lan");
    if let Some(level) = r.get("log-level").and_then(Value::as_str) {
        if ["debug", "info", "warning", "error", "silent"].contains(&level) {
            r.put("/general/log_level", level);
        }
    }
    if let Some(find) = r.get("find-process-mode").and_then(Value::as_str) {
        r.put("/general/find_process_always", find == "always");
    }
    r.int("keep-alive-interval", "/general/keep_alive_interval");
    r.int("keep-alive-idle", "/general/keep_alive_idle");
    r.bool("disable-keep-alive", "/general/disable_keep_alive");
    r.optional_text("global-ua", "/general/global_ua");
    if let Some(status) = r.get("external-controller").and_then(Value::as_str) {
        r.put("/general/external_controller", !status.is_empty());
    }
    r.text("secret", "/general/secret");
    r.bool(
        "external-controller-cors",
        "/general/external_controller_cors",
    );
    if let Some(hosts) = r.get("hosts").and_then(Value::as_object) {
        let hosts: Map<String, Value> = hosts
            .iter()
            .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.into())))
            .collect();
        r.put("/general/hosts", hosts);
    }
    r.bool("geo-auto-update", "/geo_auto_update");
    r.int("geo-update-interval", "/geo_update_interval");
    if let Some(urls) = r.get("geox-url").and_then(Value::as_object) {
        let mut merged = crate::resources::default_urls();
        for (key, url) in urls {
            let key = if key == "geo-site" {
                "geosite"
            } else {
                key.as_str()
            };
            if let (true, Some(url)) = (merged.contains_key(key), url.as_str()) {
                merged.insert(key.to_string(), url.to_string());
            }
        }
        r.put("/geox_url", json!(merged));
    }
    if let Some(m) = mitm(clash) {
        r.put("/mitm", m);
    }
    if let Some(tun) = r.get("tun").filter(|t| t.is_object()) {
        if let Some(mtu) = tun.get("mtu").and_then(Value::as_i64) {
            let (min, max, default) = crate::store::TUN_MTU;
            r.put(
                "/network/mtu",
                if mtu > 0 {
                    mtu.clamp(min, max)
                } else {
                    default
                },
            );
        }
        if let Some(cc) = tun.get("congestion-controller").and_then(Value::as_str) {
            let known = crate::store::CONGESTION_CONTROLLERS.contains(&cc);
            let cc = if known {
                cc
            } else {
                crate::store::CONGESTION_CONTROLLERS[0]
            };
            r.put("/network/congestion_controller", cc);
        }
        let routes = if clear_routes {
            Some(Vec::new())
        } else {
            tun.get("route-address").and_then(strings)
        };
        if let Some(routes) = routes {
            r.put("/network/route_address", routes);
        }
        if let Some(routes) = tun.get("route-exclude-address").and_then(strings) {
            r.put("/network/route_exclude_address", routes);
        }
    }
    if let Some(dns) = dns_override(config, clash) {
        r.put("/dns_override", dns);
    }
    if !clash.is_null() {
        r.put("/general_override", general_override(config, clash));
    }
    r.patch
}

/// `Config.tailscale` but `authKey`: a backup carries none, so the one entered here stays.
fn tailscale(config: &Value) -> Patch {
    let mut r = section(config, "tailscale");
    r.bool("enable", "/tailscale/enable");
    r.text("hostname", "/tailscale/hostname");
    r.text("controlUrl", "/tailscale/control_url");
    r.bool("ephemeral", "/tailscale/ephemeral");
    r.bool("acceptRoutes", "/tailscale/accept_routes");
    r.text("exitNode", "/tailscale/exit_node");
    r.bool(
        "exitNodeAllowLanAccess",
        "/tailscale/exit_node_allow_lan_access",
    );
    r.patch
}

/// `Config.fromJson` onto this app's settings.
pub fn settings_patch(config: &Value) -> Patch {
    let mut patch = app_settings(config);
    patch.extend(theme(config));
    patch.extend(vpn(config));
    let (net, clear_routes) = network(config);
    patch.extend(net);
    patch.extend(proxies_style(config));
    patch.extend(clash_config(config, clear_routes));
    patch.extend(tailscale(config));
    if let Some(dav) = config.get("davProps").filter(|d| d.is_object()) {
        patch.push(("/dav", dav.clone()));
    }
    if let Some(ssids) = config.get("excludeSSIDs").and_then(strings) {
        patch.push(("/exclude_ssids", json!(ssids)));
    }
    patch
}

fn put(root: &mut Value, pointer: &str, value: Value) {
    let Some((parent, key)) = pointer.rsplit_once('/') else {
        return;
    };
    if let Some(Value::Object(map)) = root.pointer_mut(parent) {
        map.insert(key.to_string(), value);
    }
}

/// [settings] with the patch written over it; a value its setting cannot take is left out.
pub fn apply(settings: &Settings, patch: &Patch) -> Settings {
    let Ok(base) = serde_json::to_value(settings) else {
        return settings.clone();
    };
    let mut all = base.clone();
    for (pointer, value) in patch {
        put(&mut all, pointer, value.clone());
    }
    if let Ok(done) = serde_json::from_value(all) {
        return done;
    }
    let mut kept = base;
    for (pointer, value) in patch {
        let mut tried = kept.clone();
        put(&mut tried, pointer, value.clone());
        if serde_json::from_value::<Settings>(tried.clone()).is_ok() {
            kept = tried;
        }
    }
    serde_json::from_value(kept).unwrap_or_else(|_| settings.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unmapped_settings_keep_their_values() {
        let config = json!({
            "appSettingProps": {"autoRun": true, "restoreStrategy": "override",
                "dashboardWidgets": ["currentOutbound", "memoryInfo", "networkTakeover"]},
            "themeProps": {"primaryColor": null, "themeMode": "dark", "pureBlack": true},
            "vpnProps": {"ipv6": true, "dnsHijacking": true},
            "networkProps": {"routeMode": "bypassPrivate"},
            "proxiesStyleProps": {"cardType": "expand", "layout": "tight"},
            "patchClashConfig": {
                "mixed-port": 7891, "mode": "direct", "external-controller": "127.0.0.1:9090",
                "tun": {"mtu": 100, "route-address": ["1.0.0.0/8"]},
                "dns": {"enable": true, "ipv6": true}, "ipv6": true,
            },
            "overrideDns": true,
            "excludeSSIDs": ["home"],
            "tailscale": {"enable": true, "hostname": "phone", "authKey": "tskey-x",
                "controlUrl": "https://hs.example.com", "acceptRoutes": true,
                "exitNode": "100.64.0.2", "exitNodeAllowLanAccess": true},
        });
        let mut current = Settings::default();
        current.developer_mode = true;
        current.hide_ip = true;
        current.tailscale.auth_key = "local".into();
        let done = apply(&current, &settings_patch(&config));
        assert!(done.developer_mode && done.hide_ip);
        assert!(done.general.auto_run && done.restore_override);
        let cards = vec!["status".to_string(), "memory".to_string()];
        assert_eq!(done.dashboard, Some(cards));
        assert_eq!(done.primary_color, None);
        assert_eq!((done.theme_mode, done.pure_black), (2, true));
        assert!(done.network.ipv6 && done.network.dns_hijacking);
        assert!(done.network.bypass_private_route && done.network.route_address.is_empty());
        assert_eq!(done.network.mtu, 1280);
        assert_eq!((done.proxies.card, done.proxies.layout), (2, 0));
        assert_eq!((done.general.mixed_port, done.mode), (7891, 2));
        assert!(done.general.external_controller);
        let dns = &done.dns_override;
        assert!(dns.keys.iter().any(|k| k == "ipv6") && !dns.keys.iter().any(|k| k == "enable"));
        assert_eq!(dns.model["ipv6"], true);
        assert_eq!(
            done.general_override.keys,
            ["unified-delay", "tcp-concurrent", "ipv6"]
        );
        assert_eq!(done.general_override.model["ipv6"], true);
        assert_eq!(done.exclude_ssids, ["home"]);
        let ts = &done.tailscale;
        assert!(ts.enable && ts.accept_routes && ts.exit_node_allow_lan_access && !ts.ephemeral);
        assert_eq!(
            (ts.hostname.as_str(), ts.auth_key.as_str()),
            ("phone", "local")
        );
        assert_eq!(ts.control_url, "https://hs.example.com");
        assert_eq!(ts.exit_node, "100.64.0.2");
    }

    #[test]
    fn a_value_of_the_wrong_shape_is_skipped() {
        let mut current = Settings::default();
        current.general.secret = "s".into();
        let patch: Patch = vec![("/general/secret", json!(5)), ("/hide_ip", json!(true))];
        let done = apply(&current, &patch);
        assert_eq!(done.general.secret, "s");
        assert!(done.hide_ip);
    }
}
