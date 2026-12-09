//! The Tailscale pages on `App`'s side: the settings under `mesh.tailscale`, the tailnet's
//! `mesh.watch` while it runs, and the `mesh.*` calls its rows make. FlClash:
//! lib/views/config/tailscale.dart, tailscale_devices.dart, lib/providers/tailnet.dart.

use crate::bridge::WatchId;
use crate::live_status;
use crate::panics::LockExt;
use crate::settings_app::Effect;
use crate::store::Settings;
use crate::tailscale::{self, Phase, Status, Tailscale};
use crate::{ActionItem, App, PageMeta, SetSection, CALL};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// `_pingTimeout`.
const PING_TIMEOUT_MS: u64 = 5000;

const SIGN_OUT_TIP: &str = "退出后本机将离开 tailnet，需重新登录才能连接。";

#[derive(Default)]
struct State {
    watch: Option<WatchId>,
    status: Option<Status>,
    /// The peer the peer page shows, by `id`.
    peer: String,
    ping: String,
    pinging: bool,
}

fn state() -> &'static Mutex<State> {
    static S: Mutex<State> = Mutex::new(State {
        watch: None,
        status: None,
        peer: String::new(),
        ping: String::new(),
        pinging: false,
    });
    &S
}

fn peer_title() -> String {
    let st = state().locked();
    st.status
        .as_ref()
        .and_then(|s| s.peers.iter().find(|p| p.id == st.peer))
        .map(|p| p.name.clone())
        .unwrap_or_default()
}

pub fn page_meta(page: &str) -> Option<PageMeta> {
    let meta = |title: &str, parent: &str| PageMeta {
        known: true,
        title: title.into(),
        parent: parent.into(),
        ..Default::default()
    };
    match page {
        "tailscale" => Some(meta("Tailscale", "advanced")),
        "tailscale-advanced" => Some(meta("高级", "tailscale")),
        "tailscale-devices" => Some(PageMeta {
            empty: "暂无设备".into(),
            ..meta("设备", "tailscale")
        }),
        "tailscale-peer" => Some(meta(&peer_title(), "tailscale-devices")),
        _ => None,
    }
}

/// The input checks of the page's text rows; an empty string passes.
pub fn check(key: &str, value: &str) -> Option<String> {
    let checked = match key {
        "ts-hostname" => tailscale::check_hostname(value),
        "ts-control-url" => tailscale::check_control_url(value),
        "ts-auth-key" => Ok(()),
        _ => return None,
    };
    Some(checked.err().unwrap_or_default())
}

fn time(ms: i64) -> String {
    crate::requests::full_time(ms, crate::requests_app::utc_offset(ms))
}

impl App {
    fn tailnet_started(&self) -> bool {
        self.run_state.locked().as_str() == "STARTED"
    }

    /// `tailnetPhaseProvider`.
    pub(crate) fn tailnet_phase(&self) -> Phase {
        let enable = self.store.locked().state.settings.tailscale.enable;
        let started = self.tailnet_started();
        tailscale::phase(enable, started, state().locked().status.as_ref())
    }

    pub(crate) fn tailscale_sections(
        &self,
        settings: &Settings,
        page: &str,
    ) -> Option<Vec<SetSection>> {
        let phase = self.tailnet_phase();
        let st = state().locked();
        let status = st.status.as_ref();
        match page {
            "tailscale" => Some(tailscale::sections(&tailscale::View {
                settings: &settings.tailscale,
                phase,
                status,
                tun_on: settings.network.vpn,
                bypass_private: settings.network.bypass_private_route,
                default_name: &tailscale::device_hostname(),
            })),
            "tailscale-advanced" => Some(tailscale::advanced_sections(&settings.tailscale)),
            "tailscale-devices" => Some(tailscale::devices_sections(status)),
            "tailscale-peer" => Some(
                status
                    .and_then(|s| s.peers.iter().find(|p| p.id == st.peer))
                    .map(|p| tailscale::peer_sections(p, &time, (st.ping.as_str(), st.pinging)))
                    .unwrap_or_default(),
            ),
            _ => None,
        }
    }

    /// `tailnetStatusProvider`: watched while enabled and started, on the link as it is.
    pub(crate) fn sync_tailnet(self: &Arc<Self>) {
        let wanted = self.store.locked().state.settings.tailscale.enable && self.tailnet_started();
        let watching = state().locked().watch;
        match (wanted, watching) {
            (true, None) => {
                let Ok(bridge) = self.bridge() else { return };
                let app = Arc::downgrade(self);
                let watched = bridge.watch(
                    "mesh.watch",
                    tailscale::params(),
                    Box::new(move |v| {
                        if let Some(app) = app.upgrade() {
                            app.on_tailnet(&v);
                        }
                    }),
                );
                match watched {
                    Ok(id) => state().locked().watch = Some(id),
                    Err(e) => self.app_log("warning", format!("mesh.watch: {e}")),
                }
            }
            (false, Some(id)) => {
                {
                    let mut st = state().locked();
                    st.watch = None;
                    st.status = None;
                }
                if let Ok(bridge) = self.bridge() {
                    bridge.unwatch(id);
                }
            }
            _ => {}
        }
        self.publish_tailnet();
    }

    /// The link went down or came up again: its subscriptions went with it.
    pub(crate) fn tailnet_link_changed(self: &Arc<Self>) {
        let mut st = state().locked();
        st.watch = None;
        st.status = None;
    }

    fn on_tailnet(self: &Arc<Self>, v: &Value) {
        let Some(status) = Status::parse(v) else {
            return;
        };
        state().locked().status = Some(status);
        self.publish_tailnet();
        self.publish_settings();
    }

    /// The dashboard's tailnet card.
    fn publish_tailnet(self: &Arc<Self>) {
        let phase = self.tailnet_phase();
        let shown = {
            let st = state().locked();
            live_status::Tailnet::shown(phase, st.status.as_ref())
        };
        if self.live.locked().tailnet == shown {
            return;
        }
        self.with_live(|l| l.tailnet = shown);
    }

    /// The card's button: sign in, or open the page.
    pub(crate) fn tailnet_card_action(self: &Arc<Self>, t: &live_status::Tailnet) {
        match t.phase {
            Phase::NeedsLogin | Phase::Connected | Phase::Failed => {
                self.with_live(|l| l.open = false)
            }
            _ => return,
        }
        if t.phase == Phase::NeedsLogin && !t.login_url.is_empty() {
            self.open_tailnet_url(t.login_url.clone());
        } else {
            self.ui(|ui| ui.invoke_open_tools("tailscale".into()));
        }
    }

    fn open_tailnet_url(self: &Arc<Self>, url: String) {
        self.spawn(move |app| {
            if let Err(e) = app
                .shell_bridge()
                .and_then(|b| b.shell("url.open", json!({"url": url}), CALL))
            {
                app.toast(format!("打开链接失败：{e}"));
            }
        });
    }

    fn update_tailscale(self: &Arc<Self>, f: impl FnOnce(&mut Tailscale)) {
        self.update_settings(Effect::Reapply, |s| f(&mut s.tailscale));
        self.sync_tailnet();
    }

    pub(crate) fn tailscale_toggled(self: &Arc<Self>, id: &str, on: bool) -> bool {
        match id {
            "ts-enable" => self.update_tailscale(|t| t.enable = on),
            "ts-accept-routes" => self.update_tailscale(|t| t.accept_routes = on),
            "ts-ephemeral" => self.update_tailscale(|t| t.ephemeral = on),
            "ts-lan" => self.update_tailscale(|t| t.exit_node_allow_lan_access = on),
            _ => return false,
        }
        true
    }

    pub(crate) fn tailscale_input(self: &Arc<Self>, key: &str, value: &str) -> bool {
        let value = value.trim().to_string();
        match key {
            "ts-hostname" => self.update_tailscale(|t| t.hostname = value),
            "ts-control-url" => self.update_tailscale(|t| t.control_url = value),
            "ts-auth-key" => self.update_tailscale(|t| t.auth_key = value),
            _ => return false,
        }
        true
    }

    pub(crate) fn tailscale_picked(self: &Arc<Self>, key: &str, value: &str) -> bool {
        if key != "ts-exit" {
            return false;
        }
        let exit = value.to_string();
        self.spawn(move |app| app.select_exit(exit));
        true
    }

    /// `_selectExitNode`: a running node moves its exit first, so the setting applied
    /// afterwards matches the node it already has.
    fn select_exit(self: &Arc<Self>, exit: String) {
        if self.tailnet_phase() == Phase::Connected {
            let mut params = tailscale::params();
            params["exitNode"] = exit.clone().into();
            let moved = self
                .bridge()
                .and_then(|b| b.call("mesh.setExitNode", params, CALL));
            if let Err(e) = moved {
                return self.toast(e);
            }
        }
        self.update_tailscale(|t| t.exit_node = exit);
    }

    fn tailnet_status(&self) -> Option<Status> {
        state().locked().status.clone()
    }

    fn open_exit_picker(self: &Arc<Self>) {
        let saved = self
            .store
            .locked()
            .state
            .settings
            .tailscale
            .exit_node
            .clone();
        let status = self.tailnet_status();
        let current = tailscale::current_exit(&saved, status.as_ref());
        let items: Vec<ActionItem> = tailscale::exit_options(&saved, status.as_ref())
            .into_iter()
            .map(|(value, label)| ActionItem {
                id: format!("ts-exit:{value}").into(),
                label: label.into(),
                check: true,
                checked: value == current,
                enabled: true,
                ..Default::default()
            })
            .collect();
        self.show_menu("出口节点", items);
    }

    pub(crate) fn tailscale_clicked(self: &Arc<Self>, page: &str, id: &str) -> bool {
        match (page, id) {
            ("advanced", "tailscale") => self.open_page("tailscale"),
            ("tailscale", id) => return self.tailscale_page_clicked(id),
            ("tailscale-devices", id) => {
                let Some(peer) = id.strip_prefix("peer:") else {
                    return false;
                };
                {
                    let mut st = state().locked();
                    st.peer = peer.to_string();
                    st.ping.clear();
                    st.pinging = false;
                }
                self.open_page("tailscale-peer");
            }
            ("tailscale-peer", "ping") => self.ping_peer(),
            ("tailscale-peer", id) => {
                let st = state().locked();
                let text = st
                    .status
                    .as_ref()
                    .and_then(|s| s.peers.iter().find(|p| p.id == st.peer))
                    .and_then(|p| tailscale::peer_copy(p, id));
                drop(st);
                match text {
                    Some(text) => self.copy_to_clipboard(text),
                    None => return false,
                }
            }
            _ => return false,
        }
        true
    }

    fn tailscale_page_clicked(self: &Arc<Self>, id: &str) -> bool {
        let settings = self.store.locked().state.settings.tailscale.clone();
        let status = self.tailnet_status().unwrap_or_default();
        match id {
            "ts-address" => {
                let own = status.own.as_ref().and_then(|p| p.address());
                if let Some(address) = own {
                    self.copy_to_clipboard(address.to_string());
                }
            }
            "ts-sign-in" => self.open_tailnet_url(status.login_url),
            "ts-copy-link" => self.copy_to_clipboard(status.login_url),
            "ts-exit" => self.open_exit_picker(),
            "ts-devices" => self.open_page("tailscale-devices"),
            "ts-advanced" => self.open_page("tailscale-advanced"),
            "ts-hostname" => self.open_input("ts-hostname", "设备名称", "", &settings.hostname),
            "ts-control-url" => {
                self.open_input("ts-control-url", "控制服务器", "", &settings.control_url)
            }
            "ts-auth-key" => {
                // `_AuthKeyItem._edit`: hidden, with 可选 as its hint.
                self.open_input("ts-auth-key", "认证密钥", "", &settings.auth_key);
                self.ui(|ui| {
                    ui.set_input_hint("可选".into());
                    ui.set_input_secret(true);
                });
            }
            "ts-sign-out" => self.confirm_labeled(
                "退出登录",
                SIGN_OUT_TIP.into(),
                "ts-sign-out",
                String::new(),
                ("退出登录", "", true),
            ),
            _ => return false,
        }
        true
    }

    /// `ts-sign-out` confirmed.
    pub(crate) fn tailnet_sign_out(self: &Arc<Self>) {
        self.spawn(|app| {
            let out = app
                .bridge()
                .and_then(|b| b.call("mesh.logout", tailscale::params(), CALL));
            if let Err(e) = out {
                app.toast(e);
            }
        });
    }

    fn ping_peer(self: &Arc<Self>) {
        let address = {
            let mut st = state().locked();
            if st.pinging {
                return;
            }
            let address = st
                .status
                .as_ref()
                .and_then(|s| s.peers.iter().find(|p| p.id == st.peer))
                .and_then(|p| p.address().map(String::from));
            if address.is_some() {
                st.pinging = true;
            }
            address
        };
        let Some(address) = address else { return };
        self.publish_settings();
        self.spawn(move |app| {
            let mut params = tailscale::params();
            params["addr"] = address.into();
            params["timeoutMs"] = PING_TIMEOUT_MS.into();
            let wait = Duration::from_millis(PING_TIMEOUT_MS * 2);
            let line = match app.bridge().and_then(|b| b.call("mesh.ping", params, wait)) {
                Ok(reply) => tailscale::ping_label(&reply),
                Err(e) => e,
            };
            {
                let mut st = state().locked();
                st.pinging = false;
                st.ping = line;
            }
            app.publish_settings();
        });
    }
}
