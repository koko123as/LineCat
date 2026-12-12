//! The Tailscale pages on `App`'s side: the settings under `mesh.tailscale`, the tailnet's
//! `mesh.watch` while it runs, and the `mesh.*` calls its rows make. FlClash:
//! lib/views/config/tailscale.dart, tailscale_devices.dart, lib/providers/tailnet.dart.

use crate::bridge::{Bridge, CoreError, WatchId};
use crate::live_status;
use crate::panics::LockExt;
use crate::settings_app::Effect;
use crate::store::Settings;
use crate::tailscale::{self, Peer, Phase, Status, Tailscale};
use crate::{ActionItem, App, PageMeta, SetSection, CALL};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// `_pingTimeout`.
const PING_TIMEOUT_MS: u64 = 5000;

/// A `mesh.watch` the Core refused or ended is asked again after this, at most
/// `WATCH_RETRIES` times before an event arrives.
const WATCH_RETRY: Duration = Duration::from_secs(3);
const WATCH_RETRIES: u32 = 5;

/// `_linkTimeout`: the Core's own limit on a login request (`loginTimeout` in Concord's
/// crates/tsnet/go/login.go).
const SIGN_IN_WAIT: Duration = Duration::from_secs(30);

const SIGN_OUT_TIP: &str = "退出后本机将离开 tailnet，需重新登录才能连接。";

#[derive(Default)]
struct Ping {
    line: String,
    busy: bool,
    seq: u64,
}

struct State {
    /// Moves whenever the subscription opens, closes or is lost; an event or an end
    /// carrying an older one belongs to a subscription no longer wanted.
    seq: u64,
    opening: bool,
    watch: Option<WatchId>,
    status: Option<Status>,
    retries: u32,
    /// The peer the peer page shows, by `id`.
    peer: String,
    /// `_PeerSheet`'s `?? this.peer`: the peer as last seen, once the status lacks it.
    seen: Option<Peer>,
    pings: BTreeMap<String, Ping>,
    ping_seq: u64,
    /// `mesh.setExitNode` is under way.
    exit_busy: bool,
    /// `tailnetSignInProvider`: a sign-in was asked for and its link has not arrived.
    signing_in: bool,
}

fn state() -> &'static Mutex<State> {
    static S: Mutex<State> = Mutex::new(State {
        seq: 0,
        opening: false,
        watch: None,
        status: None,
        retries: 0,
        peer: String::new(),
        seen: None,
        pings: BTreeMap::new(),
        ping_seq: 0,
        exit_busy: false,
        signing_in: false,
    });
    &S
}

fn shown_peer(st: &State) -> Option<&Peer> {
    st.status
        .as_ref()
        .and_then(|s| s.peers.iter().find(|p| p.id == st.peer))
        .or_else(|| st.seen.as_ref().filter(|p| p.id == st.peer))
}

fn peer_title() -> String {
    let st = state().locked();
    match shown_peer(&st) {
        Some(p) => p.name.clone(),
        None => String::new(),
    }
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

/// `DateTime.show`: the local date alone.
fn time(ms: i64) -> String {
    let full = crate::requests::full_time(ms, crate::requests_app::utc_offset(ms));
    full.get(..10).unwrap_or(&full).to_string()
}

enum Step {
    Open(Bridge, u64),
    Close(Option<WatchId>),
    Keep,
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
                exit_busy: st.exit_busy,
                signing_in: st.signing_in,
            })),
            "tailscale-advanced" => Some(tailscale::advanced_sections(&settings.tailscale)),
            "tailscale-devices" => Some(tailscale::devices_sections(status)),
            "tailscale-peer" => {
                let ping = match st.pings.get(&st.peer) {
                    Some(p) => (p.line.as_str(), p.busy),
                    None => ("", false),
                };
                let sections = match shown_peer(&st) {
                    Some(p) => tailscale::peer_sections(p, &time, ping),
                    None => Vec::new(),
                };
                Some(sections)
            }
            _ => None,
        }
    }

    /// `tailnetStatusProvider`: watched while enabled and started, on the link as it is.
    pub(crate) fn sync_tailnet(self: &Arc<Self>) {
        let wanted = self.store.locked().state.settings.tailscale.enable && self.tailnet_started();
        let bridge = self.bridge().ok();
        let step = {
            let mut st = state().locked();
            let held = st.watch.is_some() || st.opening;
            match (wanted, held, bridge) {
                (true, false, Some(bridge)) => {
                    st.seq += 1;
                    st.opening = true;
                    Step::Open(bridge, st.seq)
                }
                (false, true, _) => {
                    st.seq += 1;
                    st.opening = false;
                    st.status = None;
                    Step::Close(st.watch.take())
                }
                _ => Step::Keep,
            }
        };
        match step {
            Step::Open(bridge, seq) => self.open_tailnet_watch(&bridge, seq),
            Step::Close(Some(id)) => {
                if let Ok(bridge) = self.bridge() {
                    bridge.unwatch(id);
                }
            }
            Step::Close(None) | Step::Keep => {}
        }
        self.tailnet_changed();
    }

    fn open_tailnet_watch(self: &Arc<Self>, bridge: &Bridge, seq: u64) {
        let events = Arc::downgrade(self);
        let ends = Arc::downgrade(self);
        let watched = bridge.watch_ending(
            "mesh.watch",
            tailscale::params(),
            Box::new(move |v| {
                if let Some(app) = events.upgrade() {
                    app.on_tailnet(&v, seq);
                }
            }),
            Box::new(move || {
                if let Some(app) = ends.upgrade() {
                    app.tailnet_ended(seq);
                }
            }),
        );
        let current = {
            let mut st = state().locked();
            let current = st.seq == seq;
            if current {
                st.opening = false;
                st.watch = watched.as_ref().ok().copied();
            }
            current
        };
        match watched {
            Ok(id) if !current => bridge.unwatch(id),
            Ok(id) => {
                if self.in_background.load(Ordering::SeqCst) {
                    bridge.pause(id);
                }
            }
            Err(e) => {
                self.app_log("warning", format!("mesh.watch: {e}"));
                if current {
                    self.retry_tailnet();
                }
            }
        }
    }

    /// The Core refused the watch, or ended it: asked again while still wanted.
    fn tailnet_ended(self: &Arc<Self>, seq: u64) {
        let retry = {
            let mut st = state().locked();
            if st.seq != seq {
                return;
            }
            st.seq += 1;
            st.opening = false;
            st.watch = None;
            st.status = None;
            st.retries += 1;
            st.retries <= WATCH_RETRIES
        };
        self.tailnet_changed();
        if retry {
            self.retry_tailnet();
        }
    }

    fn retry_tailnet(self: &Arc<Self>) {
        self.spawn(|app| {
            std::thread::sleep(WATCH_RETRY);
            app.sync_tailnet();
        });
    }

    /// The link went down or came up again: its subscriptions went with it.
    pub(crate) fn tailnet_link_changed(self: &Arc<Self>) {
        {
            let mut st = state().locked();
            st.seq += 1;
            st.opening = false;
            st.watch = None;
            st.status = None;
            st.retries = 0;
        }
        self.tailnet_changed();
    }

    pub(crate) fn tailnet_away(self: &Arc<Self>, bridge: &Bridge, away: bool) {
        let watch = state().locked().watch;
        if let Some(id) = watch {
            if away {
                bridge.pause(id);
            } else {
                bridge.resume(id);
            }
        }
        if !away {
            self.publish_tailnet_page();
        }
    }

    fn on_tailnet(self: &Arc<Self>, v: &Value, seq: u64) {
        let Some(status) = Status::parse(v) else {
            return;
        };
        {
            let mut st = state().locked();
            if st.seq != seq {
                return;
            }
            st.retries = 0;
            let seen = status.peers.iter().find(|p| p.id == st.peer).cloned();
            if seen.is_some() {
                st.seen = seen;
            }
            if st.status.as_ref() == Some(&status) {
                return;
            }
            st.status = Some(status);
        }
        self.tailnet_changed();
    }

    /// The phase or the status moved: the dashboard's card, and the page that shows them.
    fn tailnet_changed(self: &Arc<Self>) {
        self.publish_tailnet();
        self.publish_tailnet_page();
    }

    /// Only a Tailscale page, or 进阶配置 with its Tailscale row, while the app is in front.
    fn publish_tailnet_page(self: &Arc<Self>) {
        if self.in_background.load(Ordering::SeqCst) {
            return;
        }
        let app = self.clone();
        self.ui(move |ui| {
            let page = ui.get_tools_page();
            if page == "advanced" || page.starts_with("tailscale") {
                app.publish_settings();
            }
        });
    }

    /// The dashboard's tailnet card.
    fn publish_tailnet(self: &Arc<Self>) {
        let phase = self.tailnet_phase();
        let shown = {
            let st = state().locked();
            live_status::Tailnet::shown(phase, st.status.as_ref(), st.signing_in)
        };
        if self.live.locked().tailnet == shown {
            return;
        }
        self.with_live(|l| l.tailnet = shown);
    }

    /// The card's button: sign in, or open the page. A sign-in keeps the card in front, so
    /// its wait and the reason it failed show there; the card closes once the link opens.
    pub(crate) fn tailnet_card_action(self: &Arc<Self>, t: &live_status::Tailnet) {
        match t.phase {
            Phase::NeedsLogin => self.tailnet_sign_in(),
            Phase::Connected | Phase::Failed => {
                self.with_live(|l| l.open = false);
                self.ui(|ui| ui.invoke_open_tools("tailscale".into()));
            }
            _ => {}
        }
    }

    /// `TailnetSignIn.signIn`: `mesh.login` asks the Core for a fresh link, which is opened
    /// once the status carries it. A refused auth key can report the request as failed and
    /// the link still follows, so only the Core's own 30 s limit ends the wait.
    pub(crate) fn tailnet_sign_in(self: &Arc<Self>) {
        {
            let mut st = state().locked();
            if st.signing_in {
                return;
            }
            st.signing_in = true;
        }
        self.tailnet_changed();
        self.spawn(|app| {
            // The node fetches a link by itself once it needs a login, so the cached status
            // can still hold that older link when `mesh.login` answers.
            let before = app
                .tailnet_status()
                .map(|s| s.login_url().to_string())
                .unwrap_or_default();
            let asked = app
                .bridge()
                .map_err(CoreError::local)
                .and_then(|b| b.call_coded("mesh.login", tailscale::params(), CALL));
            let url = match asked {
                Ok(_) => {
                    let until = std::time::Instant::now() + SIGN_IN_WAIT;
                    let mut moved = before.is_empty();
                    loop {
                        let status = app.tailnet_status();
                        if let Some(s) = status.as_ref() {
                            if matches!(s.login.state.as_str(), "fetching" | "failed") {
                                moved = true;
                            }
                            let url = s.login_url();
                            if s.state != "needsLogin" {
                                break url.to_string();
                            }
                            if !url.is_empty() && (moved || url != before) {
                                break url.to_string();
                            }
                        }
                        if std::time::Instant::now() >= until {
                            // The wait gave up: say why, as the sign-in row's subtitle does.
                            let status = app.tailnet_status();
                            if status.as_ref().is_some_and(|s| s.state == "needsLogin") {
                                let error = status.as_ref().map(Status::login_error);
                                app.toast_error(match error.filter(|e| !e.is_empty()) {
                                    Some(e) => format!("Tailscale 登录失败：{e}"),
                                    None => "未能获取 Tailscale 登录链接，请重试".to_string(),
                                });
                            }
                            break String::new();
                        }
                        std::thread::sleep(Duration::from_millis(200));
                    }
                }
                Err(e) => {
                    // `_loginIsOver`: the status can still ask for a login the Core has just
                    // finished, and the Core then refuses a request for another.
                    let idle = app
                        .tailnet_status()
                        .is_some_and(|s| s.login.state.is_empty() || s.login.state == "idle");
                    if !(idle && e.kind == "unavailable") {
                        app.toast_error(format!("Tailscale 登录失败：{}", e.message));
                    }
                    String::new()
                }
            };
            state().locked().signing_in = false;
            app.tailnet_changed();
            if !url.is_empty() && app.live.locked().open {
                app.with_live(|l| l.open = false);
            }
            // The control server chooses the link, so only a web page opens unasked.
            if url.starts_with("https://") || url.starts_with("http://") {
                app.open_tailnet_url(url);
            } else if !url.is_empty() {
                app.copy_to_clipboard(url);
            }
        });
    }

    fn open_tailnet_url(self: &Arc<Self>, url: String) {
        self.spawn(move |app| {
            if let Err(e) = app
                .shell_bridge()
                .and_then(|b| b.shell("url.open", json!({"url": url}), CALL))
            {
                app.toast_error(format!("打开链接失败：{e}"));
            }
        });
    }

    /// A value that did not change is not written, so the node is not rebuilt for it.
    fn update_tailscale(self: &Arc<Self>, f: impl FnOnce(&mut Tailscale)) {
        let current = self.store.locked().state.settings.tailscale.clone();
        let mut next = current.clone();
        f(&mut next);
        if next == current {
            return;
        }
        self.update_settings(Effect::Reapply, |s| s.tailscale = next);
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
        let saved = self
            .store
            .locked()
            .state
            .settings
            .tailscale
            .exit_node
            .clone();
        let status = self.tailnet_status();
        if value == tailscale::current_exit(&saved, status.as_ref()) {
            return true;
        }
        {
            let mut st = state().locked();
            if st.exit_busy {
                return true;
            }
            st.exit_busy = true;
        }
        self.publish_tailnet_page();
        let exit = value.to_string();
        self.spawn(move |app| {
            app.select_exit(exit);
            state().locked().exit_busy = false;
            app.publish_tailnet_page();
        });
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
        if state().locked().exit_busy {
            return;
        }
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
                    st.seen = st
                        .status
                        .as_ref()
                        .and_then(|s| s.peers.iter().find(|p| p.id == peer))
                        .cloned();
                    st.pings.remove(peer);
                }
                self.open_page("tailscale-peer");
            }
            ("tailscale-peer", "ping") => self.ping_peer(),
            ("tailscale-peer", id) => {
                let st = state().locked();
                let text = shown_peer(&st).and_then(|p| tailscale::peer_copy(p, id));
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
            "ts-sign-in" => self.tailnet_sign_in(),
            "ts-copy-link" => self.copy_to_clipboard(status.login_url().to_string()),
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

    /// `_PingItem._ping`: a result lands only on the ping of the peer that asked, and only
    /// while that ping is the latest one shown for it.
    fn ping_peer(self: &Arc<Self>) {
        let job = {
            let mut st = state().locked();
            let peer = st.peer.clone();
            if st.pings.get(&peer).is_some_and(|p| p.busy) {
                return;
            }
            let address = shown_peer(&st)
                .filter(|p| p.online)
                .and_then(|p| p.address().map(String::from));
            let Some(address) = address else { return };
            st.ping_seq += 1;
            let seq = st.ping_seq;
            let ping = st.pings.entry(peer.clone()).or_default();
            ping.busy = true;
            ping.seq = seq;
            (peer, address, seq)
        };
        let (peer, address, seq) = job;
        self.publish_tailnet_page();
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
                match st.pings.get_mut(&peer).filter(|p| p.seq == seq) {
                    Some(ping) => {
                        ping.busy = false;
                        ping.line = line;
                    }
                    None => return,
                }
            }
            app.publish_tailnet_page();
        });
    }
}
