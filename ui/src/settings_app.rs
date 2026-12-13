//! The tools page and the settings pages under it, on `App`'s side: what a tap or a switch
//! changes, saves and applies. FlClash: lib/views/tools.dart, lib/views/config/general.dart,
//! lib/views/developer.dart, lib/views/about.dart, lib/views/theme.dart.

use crate::panics::LockExt;
use crate::settings_view::{self, choices};
use crate::{
    overrides, store, ActionItem, Anchor, App, AppWindow, PageMeta, SetRow, SetSection, CALL,
};
use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// Files this young may belong to an import still under way, so the trim leaves them.
const PRUNE_GRACE: Duration = Duration::from_secs(5 * 60);

/// `shakeOrphanFiles`: the entries of `dir` whose name without its extension is not live.
fn orphan_paths(dir: &Path, live: &HashSet<String>, dirs: bool, now: SystemTime) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !(meta.is_file() || (dirs && meta.is_dir())) {
            continue;
        }
        let path = entry.path();
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned());
        if stem.is_some_and(|s| live.contains(&s)) {
            continue;
        }
        let fresh = meta
            .modified()
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .map_or(true, |age| age < PRUNE_GRACE);
        if !fresh {
            out.push(path);
        }
    }
    out
}

/// The settings pages built so far; the tools list leaves the others out.
pub const PAGES: &[&str] = &["access", "backup", "advanced"];

/// The list or map the list and map pages edit, each with the page it was opened from.
#[derive(Default)]
struct Targets {
    list: (String, String),
    map: (String, String),
}

fn targets() -> &'static std::sync::Mutex<Targets> {
    static T: std::sync::OnceLock<std::sync::Mutex<Targets>> = std::sync::OnceLock::new();
    T.get_or_init(Default::default)
}

/// The list a key names (a network list, or `<spec>:<path>` of an override), with its
/// title and the description its page shows.
pub(crate) fn list_get(
    s: &store::Settings,
    key: &str,
) -> Option<(Vec<String>, String, &'static str)> {
    let n = &s.network;
    match key {
        "bypass-domain" => Some((n.bypass_domain.clone(), "排除域名".into(), "")),
        "route-address" => Some((n.route_address.clone(), "路由地址".into(), "")),
        "route-exclude" => Some((n.route_exclude_address.clone(), "排除路由地址".into(), "")),
        _ => {
            let (spec, state, path) = override_of(s, key)?;
            let k = spec.key(path)?;
            let v = spec.value(state, path);
            match k.kind {
                overrides::Kind::List(_, desc) => {
                    Some((overrides::strings(&v), k.label.into(), desc))
                }
                _ => None,
            }
        }
    }
}

fn list_put(s: &mut store::Settings, key: &str, items: Vec<String>) {
    let n = &mut s.network;
    match key {
        "bypass-domain" => n.bypass_domain = items,
        "route-address" => n.route_address = items,
        "route-exclude" => n.route_exclude_address = items,
        _ => {
            if let Some((spec, state, path)) = override_mut(s, key) {
                spec.set(state, path, serde_json::json!(items));
            }
        }
    }
}

/// The map a key names (`hosts`, or `<spec>:<path>` of an override), with its title and
/// the description its page shows.
fn map_get(
    s: &store::Settings,
    key: &str,
) -> Option<(
    std::collections::BTreeMap<String, String>,
    String,
    &'static str,
)> {
    if key == "hosts" {
        return Some((s.general.hosts.clone(), "Hosts".into(), ""));
    }
    let (spec, state, path) = override_of(s, key)?;
    let k = spec.key(path)?;
    let overrides::Kind::Map(desc) = k.kind else {
        return None;
    };
    Some((
        overrides::pairs(&spec.value(state, path)),
        k.label.into(),
        desc,
    ))
}

fn map_put(s: &mut store::Settings, key: &str, map: std::collections::BTreeMap<String, String>) {
    if key == "hosts" {
        s.general.hosts = map;
    } else if let Some((spec, state, path)) = override_mut(s, key) {
        spec.set(state, path, serde_json::json!(map));
    }
}

/// The override state a spec id keeps in the settings.
pub(crate) fn override_state<'a>(
    s: &'a store::Settings,
    spec: &str,
) -> Option<&'a overrides::OverrideState> {
    match spec {
        "dns" => Some(&s.dns_override),
        "general" => Some(&s.general_override),
        _ => None,
    }
}

fn override_state_mut<'a>(
    s: &'a mut store::Settings,
    spec: &str,
) -> Option<&'a mut overrides::OverrideState> {
    match spec {
        "dns" => Some(&mut s.dns_override),
        "general" => Some(&mut s.general_override),
        _ => None,
    }
}

fn override_of<'a, 'k>(
    s: &'a store::Settings,
    key: &'k str,
) -> Option<(
    &'static overrides::Spec,
    &'a overrides::OverrideState,
    &'k str,
)> {
    let (id, path) = key.split_once(':')?;
    Some((overrides::spec(id)?, override_state(s, id)?, path))
}

fn override_mut<'a, 'k>(
    s: &'a mut store::Settings,
    key: &'k str,
) -> Option<(
    &'static overrides::Spec,
    &'a mut overrides::OverrideState,
    &'k str,
)> {
    let (id, path) = key.split_once(':')?;
    Some((overrides::spec(id)?, override_state_mut(s, id)?, path))
}

/// Points the list and map pages at a list and a map, each with its parent page.
#[doc(hidden)]
pub fn set_targets(list: (&str, &str), map: (&str, &str)) {
    let mut t = targets().locked();
    t.list = (list.0.into(), list.1.into());
    t.map = (map.0.into(), map.1.into());
}

/// What the page shell shows for a settings page; `known` false for the pages with their
/// own layout.
pub fn page_meta(settings: &store::Settings, page: &str) -> PageMeta {
    let meta = |title: &str, parent: &str| PageMeta {
        known: true,
        title: title.into(),
        parent: parent.into(),
        ..Default::default()
    };
    if let Some(meta) = crate::rules_app::page_meta(settings, page) {
        return meta;
    }
    if let Some(meta) = crate::items_app::page_meta(settings, page) {
        return meta;
    }
    if let Some(meta) = crate::mitm_app::page_meta(settings, page) {
        return meta;
    }
    if let Some(meta) = crate::rule_sets_app::page_meta(&settings.rule_sets, page) {
        return meta;
    }
    if let Some(meta) = crate::icon_sets_app::page_meta(&settings.icon_sets, page) {
        return meta;
    }
    if let Some(meta) = crate::custom_proxies_app::page_meta(&settings.custom_proxies, page) {
        return meta;
    }
    if let Some(meta) = crate::on_demand_app::page_meta(page) {
        return meta;
    }
    if let Some(meta) = crate::tailscale_app::page_meta(page) {
        return meta;
    }
    let t = targets().locked();
    match page {
        "general" => meta("常规", ""),
        "developer" => meta("开发者模式", ""),
        "backup" => meta("备份与恢复", ""),
        "advanced" => meta("进阶配置", ""),
        "network" => meta("网络", "advanced"),
        "user-agents" => PageMeta {
            action: "add-circle".into(),
            action2: if settings_view::visible_user_agents(&settings.general).len() > 1 {
                "sort".into()
            } else {
                "".into()
            },
            action_empty: true,
            long_press: true,
            ..meta("用户代理", "general")
        },
        "list" | "map" => {
            let (key, parent) = if page == "list" { &t.list } else { &t.map };
            let s = settings;
            let (title, desc) = if page == "list" {
                list_get(s, key).map(|l| (l.1, l.2))
            } else {
                map_get(s, key).map(|m| (m.1, m.2))
            }
            .unwrap_or_default();
            PageMeta {
                action: "add-circle".into(),
                action_empty: true,
                empty: "暂无数据".into(),
                empty_desc: desc.into(),
                empty_action: "添加".into(),
                ..meta(&title, parent)
            }
        }
        id => match overrides::spec(id) {
            Some(spec) => PageMeta {
                action: "add-circle".into(),
                action2: if crate::override_yaml::section_of(spec).is_some() {
                    "compose".into()
                } else {
                    "".into()
                },
                empty: format!("暂无{}", spec.entries).into(),
                empty_desc: spec.description.into(),
                empty_action: spec.add.into(),
                action_empty: true,
                ..meta(spec.title, "advanced")
            },
            None => PageMeta::default(),
        },
    }
}

/// What a change to a general setting needs beyond saving it.
#[derive(PartialEq)]
pub(crate) enum Effect {
    None,
    /// The Core takes it with the next `config.apply`.
    Reapply,
    /// `updateParamsProvider`: the Core takes it live, with `config.patch`.
    Patch,
}

thread_local! {
    static SHOWN_PAGE: RefCell<HashMap<&'static str, String>> = RefCell::new(HashMap::new());
}

/// Changed in place while `slot` still shows `page`, so rows keep their instances and switches
/// slide; another page gets a fresh model, so nothing on it animates in from the last one.
pub(crate) fn sections_model(
    slot: &'static str,
    page: &str,
    current: ModelRc<SetSection>,
    sections: Vec<SetSection>,
) -> Option<ModelRc<SetSection>> {
    let last = SHOWN_PAGE.with(|s| s.borrow_mut().insert(slot, page.to_owned()));
    let same = last.as_deref() == Some(page);
    let vec = match current.as_any().downcast_ref::<VecModel<SetSection>>() {
        Some(vec) if same => vec,
        _ => return Some(ModelRc::new(VecModel::from(sections))),
    };
    if vec.row_count() != sections.len() {
        vec.set_vec(sections);
        return None;
    }
    for (i, new) in sections.into_iter().enumerate() {
        let Some(old) = vec.row_data(i) else { continue };
        let rows: Vec<SetRow> = new.rows.iter().collect();
        let fresh = crate::requests_app::set_rows(old.rows.clone(), rows);
        if fresh.is_some() || old.title != new.title || old.footer != new.footer {
            vec.set_row_data(
                i,
                SetSection {
                    rows: fresh.unwrap_or(old.rows),
                    ..new
                },
            );
        }
    }
    None
}

impl App {
    pub(crate) fn bind_settings(self: &Arc<Self>, ui: &AppWindow) {
        let a = self.clone();
        ui.on_tools_clicked(move |id| a.tools_clicked(&id));
        let a = self.clone();
        let w = ui.as_weak();
        ui.on_tools_page_changed(move || {
            if let Some(ui) = w.upgrade() {
                let page = ui.get_tools_page();
                a.rules_page_shown(&page);
                a.custom_proxies_page_shown(&page);
                a.mitm_page_shown(&page);
                a.items_page_shown(&page);
                a.logs_page_shown(&page);
                crate::rule_sets_app::rule_sets_page_shown(&page);
                if page != "access" {
                    a.access_left(&ui);
                }
                if page != "editor" {
                    a.override_yaml_left(true);
                }
            }
            a.publish_settings();
        });
        let a = self.clone();
        ui.on_set_clicked(move |page, id| a.set_clicked(&page, &id));
        let a = self.clone();
        ui.on_set_toggled(move |page, id, on| a.set_toggled(&page, &id, on));
        let a = self.clone();
        ui.on_choice_picked(move |id| a.choice_picked(&id));
        let a = self.clone();
        ui.on_page_meta(move |page, _| {
            let settings = a.store.locked().state.settings.clone();
            page_meta(&settings, &page)
        });
        let a = self.clone();
        ui.on_input_check(move |key, v1, v2| {
            if let Some(e) = a.items_check(&key, &v1, &v2) {
                return e.into();
            }
            if let Some(e) = a.rule_sets_check(&key, &v1, &v2) {
                return e.into();
            }
            if let Some(e) = a.icon_sets_check(&key, &v1, &v2) {
                return e.into();
            }
            if let Some(e) = a.custom_proxies_check(&key, &v1) {
                return e.into();
            }
            if let Some(e) = a.mitm_check(&key, &v1) {
                return e.into();
            }
            if let Some(e) = a.on_demand_check(&key, &v1) {
                return e.into();
            }
            if let Some(e) = a.custom_profile_check(&key, &v1) {
                return e.into();
            }
            if let Some(e) = a.groups_check(&key, &v1) {
                return e.into();
            }
            if let Some(e) = a.pm_check(&key, &v1, &v2) {
                return e.into();
            }
            if let Some(e) = crate::tailscale_app::check(&key, &v1) {
                return e.into();
            }
            if key.starts_with("map:") {
                return if v1.trim().is_empty() {
                    "键不能为空".into()
                } else if let Some(e) = a.taken_check(&key, &v1) {
                    e.into()
                } else if v2.trim().is_empty() {
                    "值不能为空".into()
                } else {
                    SharedString::new()
                };
            }
            match settings_view::check_input(&key, &v1) {
                Ok(v) => a.taken_check(&key, &v).unwrap_or_default().into(),
                Err(e) => e.into(),
            }
        });
        ui.on_ports_check(|m, h, s, r, t| {
            settings_view::check_ports([&m, &h, &s, &r, &t])
                .err()
                .unwrap_or_default()
                .into()
        });
        let a = self.clone();
        ui.on_ports_submit(move |m, h, s, r, t| {
            if let Ok(ports) = settings_view::check_ports([&m, &h, &s, &r, &t]) {
                a.save_ports(ports);
            }
        });
        let a = self.clone();
        ui.on_ports_reset(move || {
            a.confirm_labeled(
                "提示",
                "确定要重置吗？".into(),
                "ports-reset",
                String::new(),
                ("重置", "", true),
            )
        });
        let a = self.clone();
        ui.on_input_submit(move |key, v1, v2| a.input_submit(&key, &v1, &v2));
        let a = self.clone();
        ui.on_input_remove(move |key| {
            if a.pm_removed(&key) {
                return;
            }
            if key.starts_with("list:") {
                a.list_set(&key, None);
            }
            if key.starts_with("map:") {
                a.map_set(&key, None);
            }
            if let Some(i) = key
                .strip_prefix("ua-edit:")
                .and_then(|i| i.parse::<usize>().ok())
            {
                a.delete_user_agent(&i.to_string());
            }
        });
        let a = self.clone();
        ui.on_ctx_picked(move |kind, arg, b, id| {
            if kind == "node" && id == "add-local" {
                return a.add_to_local_proxies(&b);
            }
            if kind == "pg" {
                return a.group_menu_picked(&arg, &id);
            }
            if kind == "acc" {
                return a.access_menu_picked(&id);
            }
            if kind == "provider" {
                return a.provider_act(&id, &arg);
            }
            if kind == "pr" || kind == "pr-add" {
                return a.rules_menu_picked(&kind, &arg, &id);
            }
            // These menus name their row by id, not by its place in the list.
            match (kind.as_str(), id.as_str()) {
                ("rs", id) => return a.rule_set_menu_picked(&arg, id),
                ("is", id) => return a.icon_set_menu_picked(&arg, id),
                ("cp", id) => return a.custom_proxy_menu_picked(&arg, id),
                (k, id) if crate::mitm_app::MENU_KINDS.contains(&k) => {
                    return a.mitm_menu_picked(k, &arg, id)
                }
                _ => {}
            }
            let Ok(i) = arg.parse::<usize>() else { return };
            match (kind.as_str(), id.as_str()) {
                ("cp-add", id) => a.custom_proxies_add_picked(id),
                ("ua", "edit") => a.set_clicked("user-agents", &format!("edit:ua:{i}")),
                ("ua", "delete") => a.confirm(
                    "提示",
                    "确定删除当前用户代理吗？".into(),
                    "ua-delete",
                    i.to_string(),
                ),
                _ => {}
            }
        });
        let a = self.clone();
        ui.on_check_update(move || a.check_update(true));
        let a = self.clone();
        ui.on_od_clicked(move |id| a.on_demand_clicked(&id));
        let a = self.clone();
        ui.on_about_logo_tapped(move || a.logo_tapped());
        let a = self.clone();
        ui.on_close_app(move || a.close_app());
        self.publish_settings();
        self.publish_mitm_consent();
    }

    /// The tools list and the open settings page, from the settings as they are.
    pub(crate) fn publish_settings(self: &Arc<Self>) {
        self.sync_download_route();
        self.sync_shared_state_soon();
        self.publish_dash_flags();
        let settings = self.store.locked().state.settings.clone();
        let app = self.clone();
        self.ui(move |ui| {
            let window = ui.window();
            let width = window.size().width as f32 / window.scale_factor().max(0.1);
            let mobile = width <= 600.0;
            let tools = settings_view::tools(&settings, mobile, PAGES);
            if let Some(m) = sections_model("tools", "", ui.get_tools_sections(), tools) {
                ui.set_tools_sections(m);
            }
            ui.set_captures_http(crate::http_capture::capturing(&settings.mitm));
            ui.set_requests_on(settings.general.open_requests);
            ui.set_pure_black(settings.pure_black);
            let page = ui.get_tools_page();
            let mut shown = page.to_string();
            let sections = match page.as_str() {
                "general" => settings_view::general_with(&settings, app.kernel_rows()),
                "developer" => {
                    settings_view::developer(&settings, crate::update::self_update_arch().is_some())
                }
                "about" => settings_view::about(&settings),
                "backup" => app.backup_sections(&settings),
                "advanced" => settings_view::advanced(
                    &settings,
                    app.mitm_invalid_hosts(&settings),
                    app.tailnet_phase().label(),
                ),
                "network" => settings_view::network(&settings),
                "on-demand" => Vec::new(),
                "user-agents" => settings_view::user_agents(&settings),
                "list" => {
                    let key = targets().locked().list.0.clone();
                    shown = format!("list:{key}");
                    list_get(&settings, &key)
                        .map(|(items, _, desc)| settings_view::list(&items, desc))
                        .unwrap_or_default()
                }
                "map" => {
                    let key = targets().locked().map.0.clone();
                    shown = format!("map:{key}");
                    map_get(&settings, &key)
                        .map(|(map, _, desc)| settings_view::map(&map, desc))
                        .unwrap_or_default()
                }
                id => match (overrides::spec(id), override_state(&settings, id)) {
                    (Some(spec), Some(state)) => spec.sections(state),
                    _ => match crate::rules_app::sections(&settings, id)
                        .or_else(|| crate::items_app::sections(&settings, id))
                        .or_else(|| {
                            crate::rule_sets_app::sections(
                                &settings.rule_sets,
                                &app.rule_sets_dir(),
                                id,
                            )
                        })
                        .or_else(|| app.mitm_sections(&settings, id))
                        .or_else(|| crate::icon_sets_app::sections(&settings.icon_sets, id))
                        .or_else(|| app.tailscale_sections(&settings, id))
                        .or_else(|| {
                            crate::custom_proxies_app::sections(&settings.custom_proxies, id)
                        }) {
                        Some(s) => s,
                        None => return,
                    },
                },
            };
            if let Some(m) = sections_model("page", &shown, ui.get_page_sections(), sections) {
                ui.set_page_sections(m);
            }
        });
    }

    pub(crate) fn open_page(self: &Arc<Self>, page: &str) {
        let page: SharedString = page.into();
        self.ui(move |ui| {
            if page == "about" && ui.get_app_icon().size().width == 0 {
                if let Some(icon) = settings_view::app_icon() {
                    ui.set_app_icon(icon);
                }
            }
            ui.set_tools_page(page);
        });
    }

    fn tools_clicked(self: &Arc<Self>, id: &str) {
        match id {
            "access" => {
                self.open_access();
                self.open_page(id);
            }
            "backup" => {
                self.open_page(id);
                self.ping_dav();
            }
            _ => self.open_page(id),
        }
    }

    fn open_choice(self: &Arc<Self>, key: &str, title: &str) {
        let settings = self.store.locked().state.settings.clone();
        let items: Vec<ActionItem> = choices(&settings, key)
            .into_iter()
            .map(|(id, label, checked)| ActionItem {
                id: format!("{key}:{id}").into(),
                label: label.into(),
                check: true,
                checked,
                enabled: true,
                ..Default::default()
            })
            .collect();
        self.show_menu(title, items);
    }

    pub(crate) fn open_input(self: &Arc<Self>, key: &str, title: &str, label: &str, value: &str) {
        self.open_input_with(key, title, label, value, "", "", false);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn open_input_with(
        self: &Arc<Self>,
        key: &str,
        title: &str,
        label: &str,
        value: &str,
        label2: &str,
        value2: &str,
        removable: bool,
    ) {
        let (key, title, label, value, label2, value2): (
            SharedString,
            SharedString,
            SharedString,
            SharedString,
            SharedString,
            SharedString,
        ) = (
            key.into(),
            title.into(),
            label.into(),
            value.into(),
            label2.into(),
            value2.into(),
        );
        self.ui(move |ui| {
            ui.set_input_number(key == "mtu");
            ui.set_input_secret(false);
            ui.set_input_hint("".into());
            ui.set_input_lines(0);
            ui.set_input_lines2(0);
            ui.set_input_holds(false);
            ui.set_input_busy(false);
            ui.set_input_fail("".into());
            ui.set_input_key(key);
            ui.set_input_title(title);
            ui.set_input_label(label);
            ui.set_input_value(value);
            ui.set_input_label2(label2);
            ui.set_input_value2(value2);
            ui.set_input_removable(removable);
            ui.set_input_default("".into());
            ui.set_input_open(true);
        });
    }

    pub(crate) fn update_settings(
        self: &Arc<Self>,
        effect: Effect,
        f: impl FnOnce(&mut store::Settings),
    ) {
        {
            let mut store = self.store.locked();
            f(&mut store.state.settings);
            store.save_later();
        }
        self.publish_settings();
        self.sync_download_route();
        match effect {
            Effect::Reapply => self.reapply(),
            Effect::Patch => self.patch_settings(),
            Effect::None => {}
        }
    }

    pub(crate) fn update_general(
        self: &Arc<Self>,
        effect: Effect,
        f: impl FnOnce(&mut store::General),
    ) {
        self.update_settings(effect, |s| f(&mut s.general));
    }

    fn save_ports(self: &Arc<Self>, [m, h, s, r, t]: [i64; 5]) {
        // `setupOnly` drops the mixed port: it alone goes live by `config.patch`.
        let effect = {
            let store = self.store.locked();
            let g = &store.state.settings.general;
            if [g.http_port, g.socks_port, g.redir_port, g.tproxy_port] == [h, s, r, t] {
                Effect::Patch
            } else {
                Effect::Reapply
            }
        };
        self.update_general(effect, |g| {
            g.mixed_port = m;
            g.http_port = h;
            g.socks_port = s;
            g.redir_port = r;
            g.tproxy_port = t;
        });
    }

    /// `_PortForm._handleReset`: saved at once; a cancel goes back to the form as it was.
    pub(crate) fn ports_reset_answer(self: &Arc<Self>, yes: bool) {
        if yes {
            self.save_ports([7890, 0, 0, 0, 0]);
        } else {
            self.ui(|ui| ui.set_ports_open(true));
        }
    }

    /// `_handleDelete`: the user agent goes, and the global one with it when it was that.
    pub(crate) fn delete_user_agent(self: &Arc<Self>, index: &str) {
        let Ok(i) = index.parse::<usize>() else {
            return;
        };
        self.update_general(Effect::Reapply, |g| {
            g.user_agents = settings_view::visible_user_agents(g);
            if i < g.user_agents.len() {
                let old = g.user_agents.remove(i);
                if g.global_ua.as_deref() == Some(old.as_str()) {
                    g.global_ua = None;
                }
            }
        });
        self.ui(|ui| ui.set_meta_rev(ui.get_meta_rev() + 1));
    }

    fn set_clicked(self: &Arc<Self>, page: &str, id: &str) {
        if self.mitm_clicked(page, id)
            || self.rules_clicked(page, id)
            || self.items_clicked(page, id)
            || self.rule_sets_clicked(page, id)
            || self.icon_sets_clicked(page, id)
            || self.custom_proxies_clicked(page, id)
            || self.tailscale_clicked(page, id)
        {
            return;
        }
        let g = self.store.locked().state.settings.general.clone();
        match (page, id) {
            ("general", "user-agent") => self.open_page("user-agents"),
            ("general", "on-demand") => {
                self.open_on_demand();
                self.open_page("on-demand");
            }
            ("user-agents", "action") => self.open_input("user-agent-add", "添加", "用户代理", ""),
            ("user-agents", "action2") => {
                let titles: Vec<SharedString> = settings_view::visible_user_agents(&g)
                    .iter()
                    .map(|u| u.as_str().into())
                    .collect();
                self.ui(move |ui| {
                    ui.set_set_sort_titles(ModelRc::new(VecModel::from(titles)));
                    ui.set_set_sorting(true);
                });
            }
            ("user-agents", id) if id.starts_with("sort-move:") => {
                let mut it = id["sort-move:".len()..]
                    .split(':')
                    .filter_map(|n| n.parse::<usize>().ok());
                if let (Some(from), Some(to)) = (it.next(), it.next()) {
                    self.update_general(Effect::None, |g| {
                        g.user_agents = settings_view::visible_user_agents(g);
                        crate::reorder::move_item(&mut g.user_agents, from, to)
                    });
                    let titles: Vec<SharedString> = self
                        .store
                        .locked()
                        .state
                        .settings
                        .general
                        .user_agents
                        .iter()
                        .map(|u| u.as_str().into())
                        .collect();
                    self.ui(move |ui| ui.set_set_sort_titles(ModelRc::new(VecModel::from(titles))));
                }
            }
            ("user-agents", id) if id.starts_with("long:ua:") => {
                if let Ok(i) = id["long:ua:".len()..].parse::<usize>() {
                    self.ui(move |ui| {
                        let anchor = ui.global::<Anchor>();
                        ui.set_ctx_names(ModelRc::default());
                        ui.set_ctx_items(ModelRc::new(VecModel::from(vec![
                            ActionItem {
                                id: "edit".into(),
                                glyph: "edit".into(),
                                label: "编辑".into(),
                                enabled: true,
                                ..Default::default()
                            },
                            ActionItem {
                                id: "delete".into(),
                                glyph: "delete".into(),
                                label: "删除".into(),
                                danger: true,
                                enabled: true,
                                ..Default::default()
                            },
                        ])));
                        ui.set_ctx_a(i.to_string().into());
                        ui.set_ctx_x(anchor.get_x());
                        ui.set_ctx_y(anchor.get_y());
                        ui.set_ctx_w(anchor.get_w());
                        ui.set_ctx_h(anchor.get_h());
                        ui.set_ctx_point(anchor.get_point());
                        ui.set_ctx_avoid(anchor.get_avoid());
                        ui.set_ctx_row_top(anchor.get_row_top());
                        ui.set_ctx_row_bottom(anchor.get_row_bottom());
                        ui.set_ctx_kind("ua".into());
                    });
                }
            }
            ("user-agents", id) => {
                if let Some(i) = id
                    .strip_prefix("edit:ua:")
                    .and_then(|i| i.parse::<usize>().ok())
                {
                    let value = settings_view::visible_user_agents(&g)
                        .get(i)
                        .cloned()
                        .unwrap_or_default();
                    self.open_input_with(
                        &format!("ua-edit:{i}"),
                        "编辑",
                        "用户代理",
                        &value,
                        "",
                        "",
                        false,
                    );
                } else if let Some(i) = id.strip_prefix("ua:") {
                    let ua = i
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| settings_view::visible_user_agents(&g).get(i).cloned());
                    self.update_general(Effect::Reapply, |g| g.global_ua = ua);
                }
            }
            ("general", "delay-timeout") => self.open_choice("delay-timeout", "延迟测试超时"),
            ("general", "port") => {
                let ports = [
                    g.mixed_port,
                    g.http_port,
                    g.socks_port,
                    g.redir_port,
                    g.tproxy_port,
                ]
                .map(|p| SharedString::from(p.to_string()));
                self.ui(move |ui| {
                    let [m, h, s, r, t] = ports;
                    ui.set_port_mixed(m);
                    ui.set_port_http(h);
                    ui.set_port_socks(s);
                    ui.set_port_redir(r);
                    ui.set_port_tproxy(t);
                    ui.set_ports_open(true);
                });
            }
            ("general", "secret") => self.open_input("secret", "外部控制器密钥", "", &g.secret),
            ("general", "auth-user") => {
                self.open_input("auth-user", "账号", "", &g.authentication.username)
            }
            ("general", "auth-pass") => {
                self.open_input("auth-pass", "密码", "", &g.authentication.password)
            }
            ("backup", id) => self.backup_clicked(id),
            ("advanced", "network") => self.open_page("network"),
            ("network", "mtu") => {
                let mtu = self.store.locked().state.settings.network.mtu;
                self.open_input("mtu", "MTU", "", &mtu.to_string());
            }
            ("network", "congestion") => self.open_choice("congestion", "TCP 拥塞控制"),
            ("network", key @ ("bypass-domain" | "route-address" | "route-exclude")) => {
                self.open_list(key, "network")
            }
            ("list", "action" | "empty-action") => {
                let key = targets().locked().list.0.clone();
                self.open_input(&format!("list:{key}:new"), "添加", "", "");
            }
            ("list", id) => {
                if let Some(i) = id
                    .strip_prefix("item:")
                    .and_then(|i| i.parse::<usize>().ok())
                {
                    let key = targets().locked().list.0.clone();
                    let s = self.store.locked().state.settings.clone();
                    let value = list_get(&s, &key)
                        .and_then(|(v, _, _)| v.get(i).cloned())
                        .unwrap_or_default();
                    self.open_input_with(
                        &format!("list:{key}:{i}"),
                        "编辑",
                        "",
                        &value,
                        "",
                        "",
                        true,
                    );
                }
            }
            ("general", "hosts") => self.open_map("hosts", "general"),
            ("general", "kernel") => self.kernel_tapped(),
            ("map", "action" | "empty-action") => {
                let key = targets().locked().map.0.clone();
                self.open_input_with(&format!("map:{key}\t"), "添加", "键", "", "值", "", false)
            }
            ("map", id) => {
                if let Some(name) = id.strip_prefix("entry:") {
                    let key = targets().locked().map.0.clone();
                    let s = self.store.locked().state.settings.clone();
                    let value = map_get(&s, &key)
                        .and_then(|(m, _, _)| m.get(name).cloned())
                        .unwrap_or_default();
                    self.open_input_with(
                        &format!("map:{key}\t{name}"),
                        "编辑",
                        "键",
                        name,
                        "值",
                        &value,
                        true,
                    );
                }
            }
            ("advanced", id) if advanced_opens(id) => self.open_page(id),
            (page, id) if overrides::spec(page).is_some() => self.override_clicked(page, id),
            ("developer", "message-test") => self.message_test(),
            ("developer", "logs-test") => self.logs_test(),
            ("developer", "live-status-test") => self.live_preview(),
            ("developer", "update-test") => self.test_update_download(),
            ("developer", "clear-data") => self.confirm(
                "提示",
                "确定要清除所有数据？".into(),
                "clear-data",
                String::new(),
            ),
            ("developer", "prune-cache") => self.prune_cache(),
            ("about", id) => {
                if let Some(url) = id.strip_prefix("link:") {
                    let url = url.to_string();
                    self.spawn(move |app| {
                        if let Err(e) = app
                            .shell_bridge()
                            .and_then(|b| b.shell("url.open", json!({"url": url}), CALL))
                        {
                            app.toast(e);
                        }
                    });
                }
            }
            _ => {}
        }
    }

    fn set_toggled(self: &Arc<Self>, page: &str, id: &str, on: bool) {
        if self.mitm_toggled(page, id, on)
            || self.rules_toggled(page, id, on)
            || self.custom_proxies_toggled(page, id, on)
            || self.tailscale_toggled(id, on)
        {
            return;
        }
        match (page, id) {
            ("developer", "developer-mode") => {
                self.update_settings(Effect::None, |s| s.developer_mode = on)
            }
            ("about", "auto-check-update") => {
                self.update_settings(Effect::None, |s| s.auto_check_update = on)
            }
            ("general", "auto-run") => self.update_general(Effect::None, |g| g.auto_run = on),
            ("general", "minimize-on-exit") => {
                self.update_general(Effect::None, |g| g.minimize_on_exit = on)
            }
            ("general", "hidden") => {
                self.update_general(Effect::None, |g| g.hidden = on);
                self.toggle_hidden(on);
            }
            ("general", "stop-action") => {
                self.update_general(Effect::None, |g| g.show_notification_stop_action = on)
            }
            ("general", "check-certificate") => {
                self.update_general(Effect::Patch, |g| g.check_certificate = on);
                self.reping_dav();
            }
            ("general", "allow-lan") => self.update_general(Effect::Patch, |g| g.allow_lan = on),
            ("general", "external-controller") => self.update_general(Effect::Patch, |g| {
                g.external_controller = on;
                if !on {
                    g.secret.clear();
                } else if g.secret.is_empty() {
                    g.secret = settings_view::random_secret(32);
                }
            }),
            ("general", "controller-cors") => {
                self.update_general(Effect::Patch, |g| g.external_controller_cors = on)
            }
            ("general", "authentication") => self.update_general(Effect::Patch, |g| {
                g.authentication.enable = on;
                if on && g.authentication.username.is_empty() {
                    g.authentication.username = settings_view::random_secret(8);
                    g.authentication.password = settings_view::random_secret(16);
                }
            }),
            ("general", "find-process") => {
                self.update_general(Effect::Patch, |g| g.find_process_always = on)
            }
            ("general", "close-connections") => {
                self.update_general(Effect::None, |g| g.close_connections = on)
            }
            ("general", "only-proxy") => {
                self.update_general(Effect::None, |g| g.only_statistics_proxy = on);
                self.resubscribe_traffic();
            }
            ("general", "append-system-dns") => {
                self.update_general(Effect::Reapply, |g| g.append_system_dns = on)
            }
            ("network", id) => self.update_settings(Effect::None, |s| {
                let n = &mut s.network;
                match id {
                    "vpn" => n.vpn = on,
                    "system-proxy" => n.system_proxy = on,
                    "allow-bypass" => n.allow_bypass = on,
                    "ipv6" => n.ipv6 = on,
                    "dns-hijacking" => n.dns_hijacking = on,
                    "bypass-private" => n.bypass_private_route = on,
                    _ => {}
                }
            }),
            ("general", "open-logs") => {
                self.update_general(Effect::None, |g| g.open_logs = on);
                self.sync_log_feed();
                self.show_warnings();
            }
            ("general", "open-requests") => {
                self.update_general(Effect::None, |g| g.open_requests = on);
                self.sync_request_feed();
                self.publish_dashboard_widgets();
            }
            (page, id) if overrides::spec(page).is_some() => self.override_set(page, id, on.into()),
            _ => {}
        }
    }

    fn choice_picked(self: &Arc<Self>, id: &str) {
        let (key, value) = id.split_once(':').unwrap_or((id, ""));
        let value = value.to_string();
        if self.rules_picked(key, &value)
            || self.items_picked(key, &value)
            || self.mitm_picked(key, &value)
            || self.rule_sets_picked(key, &value)
            || self.icon_sets_picked(key, &value)
            || self.custom_proxies_picked(key, &value)
            || self.groups_picked(key, &value)
            || self.profile_rules_picked(key, &value)
            || self.theme_picked(key, &value)
            || self.logs_picked(key, &value)
            || self.pm_picked(key, &value)
            || self.ext_picked(key, &value)
            || self.tailscale_picked(key, &value)
        {
            return;
        }
        match key {
            "delay-timeout" => {
                if let Ok(ms) = value.parse::<i64>() {
                    self.update_general(Effect::Patch, |g| g.delay_test_timeout = ms);
                }
            }
            "acc" => self.access_menu_picked(&value),
            "congestion" => {
                self.update_settings(Effect::None, |s| s.network.congestion_controller = value)
            }
            "restore-option" => self.run_restore(if value == "all" {
                crate::backup::RestoreOption::All
            } else {
                crate::backup::RestoreOption::OnlyProfiles
            }),
            "restore-strategy" => self.set_restore_strategy(value == "override"),
            "kernel-menu" => self.kernel_menu_picked(&value),
            "ov" => {
                if let Some((target, option)) = value.rsplit_once(':') {
                    if let Some((id, path)) = target.split_once(':') {
                        self.override_set(id, path, option.into());
                    }
                }
            }
            "ovadd" => {
                if let Some((id, path)) = value.split_once(':') {
                    let (id, path) = (id.to_string(), path.to_string());
                    self.update_settings(Effect::Reapply, move |s| {
                        if let (Some(spec), Some(state)) =
                            (overrides::spec(&id), override_state_mut(s, &id))
                        {
                            spec.add(state, &path);
                        }
                    });
                }
            }
            _ => {}
        }
    }

    fn input_submit(self: &Arc<Self>, key: &str, v1: &str, v2: &str) {
        if self.items_input(key, v1, v2)
            || self.rule_sets_input(key, v1, v2)
            || self.icon_sets_input(key, v1, v2)
            || self.share_links_input(key, v1)
            || self.custom_proxies_input(key, v1)
            || self.mitm_input(key, v1)
            || self.on_demand_input(key, v1)
            || self.custom_profile_input(key, v1)
            || self.groups_input(key, v1)
            || self.profile_rules_input(key, v1)
            || self.pm_input(key, v1, v2)
            || self.tailscale_input(key, v1)
        {
            return;
        }
        let value = match settings_view::check_input(key, v1) {
            Ok(value) => value,
            Err(e) => return self.toast(e),
        };
        if self.rules_input(key, &value) {
            return;
        }
        if let Some(e) = self.taken_check(key, &value) {
            return self.toast(e);
        }
        match key {
            "secret" => self.update_general(Effect::Patch, |g| g.secret = value),
            "dav-file" => self.set_dav_file(&value),
            "mtu" => {
                if let Ok(mtu) = value.parse::<i64>() {
                    self.update_settings(Effect::None, |s| s.network.mtu = mtu);
                }
            }
            "auth-user" => {
                self.update_general(Effect::Patch, |g| g.authentication.username = value)
            }
            "auth-pass" => {
                self.update_general(Effect::Patch, |g| g.authentication.password = value)
            }
            "user-agent-add" => {
                self.update_general(Effect::None, |g| {
                    g.user_agents = settings_view::visible_user_agents(g);
                    g.user_agents.push(value);
                });
                self.ui(|ui| ui.set_meta_rev(ui.get_meta_rev() + 1));
            }
            k if k.starts_with("list:") => self.list_set(k, Some(value)),
            k if k.starts_with("ua-edit:") => {
                if let Ok(i) = k["ua-edit:".len()..].parse::<usize>() {
                    // Saved unchanged: nothing to save or apply.
                    let unchanged = {
                        let store = self.store.locked();
                        settings_view::visible_user_agents(&store.state.settings.general).get(i)
                            == Some(&value)
                    };
                    if unchanged {
                        return;
                    }
                    self.update_general(Effect::Reapply, |g| {
                        g.user_agents = settings_view::visible_user_agents(g);
                        if i < g.user_agents.len() && !g.user_agents.contains(&value) {
                            let old = std::mem::replace(&mut g.user_agents[i], value.clone());
                            if g.global_ua.as_deref() == Some(old.as_str()) {
                                g.global_ua = Some(value);
                            }
                        }
                    });
                }
            }
            k if k.starts_with("map:") => {
                self.map_set(k, Some((value, v2.trim().to_string())));
            }
            k if k.starts_with("ov:") => {
                let (id, path) = k[3..].split_once(':').unwrap_or_default();
                if let Some(spec) = overrides::spec(id) {
                    if let Ok(v) = spec.check(path, &value) {
                        self.override_set(id, path, v);
                    }
                }
            }
            _ => {}
        }
    }

    /// A list page's add (`list:<key>:new`), edit (`list:<key>:<i>`) or removal (None).
    fn list_set(self: &Arc<Self>, key: &str, value: Option<String>) {
        let Some((list, at)) = key.strip_prefix("list:").and_then(|k| k.rsplit_once(':')) else {
            return;
        };
        let (list, at) = (list.to_string(), at.to_string());
        // `vpnOptions` alone reads the bypass domains; publishing the settings syncs the VPN.
        let effect = if list == "bypass-domain" {
            Effect::None
        } else {
            Effect::Reapply
        };
        self.update_settings(effect, move |s| {
            let Some((mut items, _, _)) = list_get(s, &list) else {
                return;
            };
            match (at.parse::<usize>().ok(), value) {
                (None, Some(v)) => {
                    if !items.contains(&v) {
                        items.push(v);
                    }
                }
                (Some(i), Some(v)) if i < items.len() => items[i] = v,
                (Some(i), None) if i < items.len() => {
                    items.remove(i);
                }
                _ => {}
            }
            list_put(s, &list, items);
        });
    }

    /// A map page's add (`map:<key>\t`), edit (`map:<key>\t<name>`) or removal (None).
    fn map_set(self: &Arc<Self>, key: &str, entry: Option<(String, String)>) {
        let Some((map, old)) = key.strip_prefix("map:").and_then(|k| k.split_once('\t')) else {
            return;
        };
        let (map, old) = (map.to_string(), old.to_string());
        self.update_settings(Effect::Reapply, move |s| {
            let Some((mut entries, _, _)) = map_get(s, &map) else {
                return;
            };
            if !old.is_empty() {
                entries.remove(&old);
            }
            if let Some((name, value)) = entry {
                entries.insert(name, value);
            }
            map_put(s, &map, entries);
        });
    }

    /// `existsTip`: a list item, map key or user agent the others already hold.
    fn taken_check(&self, key: &str, value: &str) -> Option<String> {
        let value = value.trim();
        let s = self.store.locked().state.settings.clone();
        let taken = |items: &[String], own: Option<&str>| {
            own != Some(value) && items.iter().any(|i| i == value)
        };
        if let Some((list, at)) = key.strip_prefix("list:").and_then(|k| k.rsplit_once(':')) {
            let (items, _, _) = list_get(&s, list)?;
            let own = at.parse::<usize>().ok().and_then(|i| items.get(i).cloned());
            return taken(&items, own.as_deref()).then(|| "值当前已存在".into());
        }
        if let Some((map, old)) = key.strip_prefix("map:").and_then(|k| k.split_once('\t')) {
            let (entries, _, _) = map_get(&s, map)?;
            let keys: Vec<String> = entries.into_keys().collect();
            return taken(&keys, Some(old)).then(|| "键当前已存在".into());
        }
        let uas = settings_view::visible_user_agents(&s.general);
        let own = match key {
            "user-agent-add" => None,
            k => Some(
                uas.get(k.strip_prefix("ua-edit:")?.parse::<usize>().ok()?)?
                    .as_str(),
            ),
        };
        taken(&uas, own).then(|| "用户代理当前已存在".into())
    }

    pub(crate) fn open_list(self: &Arc<Self>, key: &str, parent: &str) {
        targets().locked().list = (key.to_string(), parent.to_string());
        self.open_page("list");
    }

    fn open_map(self: &Arc<Self>, key: &str, parent: &str) {
        targets().locked().map = (key.to_string(), parent.to_string());
        self.open_page("map");
    }

    pub(crate) fn override_set(self: &Arc<Self>, id: &str, path: &str, value: Value) {
        let (id, path) = (id.to_string(), path.to_string());
        self.update_settings(Effect::Reapply, move |s| {
            if let (Some(spec), Some(state)) = (overrides::spec(&id), override_state_mut(s, &id)) {
                spec.set(state, &path, value);
            }
        });
    }

    fn override_clicked(self: &Arc<Self>, page: &str, id: &str) {
        self.override_clicked_in(page, page, id);
    }

    /// A tap on an override's rows on [page]: the add row or the bar's add, a row's remove
    /// button, or the row itself.
    pub(crate) fn override_clicked_in(self: &Arc<Self>, page: &str, parent: &str, id: &str) {
        let Some(spec) = overrides::spec(page) else {
            return;
        };
        let settings = self.store.locked().state.settings.clone();
        let Some(state) = override_state(&settings, page) else {
            return;
        };
        if id == "action2" {
            self.open_override_yaml(page, false);
            return;
        }
        if id == "action" || id == "empty-action" {
            if !spec.can_add(state) {
                return;
            }
            let mut last = "";
            let items: Vec<ActionItem> = spec
                .addable(state)
                .into_iter()
                .map(|(section, k)| {
                    let heading = if section != last { section } else { "" };
                    last = section;
                    ActionItem {
                        id: format!("ovadd:{page}:{}", k.path).into(),
                        heading: heading.into(),
                        label: k.label.into(),
                        enabled: true,
                        ..Default::default()
                    }
                })
                .collect();
            self.show_menu(spec.add, items);
            return;
        }
        if let Some(path) = id.strip_prefix("remove:") {
            let (page, path) = (page.to_string(), path.to_string());
            self.update_settings(Effect::Reapply, move |s| {
                if let Some(state) = override_state_mut(s, &page) {
                    spec.remove(state, &path);
                }
            });
            return;
        }
        let Some(k) = spec.key(id) else {
            return;
        };
        let key = format!("{page}:{id}");
        match k.kind {
            overrides::Kind::List(..) => self.open_list(&key, parent),
            overrides::Kind::Map(_) => self.open_map(&key, parent),
            overrides::Kind::Sniff => {}
            overrides::Kind::Options(options) => {
                let current = spec.text(state, id);
                let items: Vec<ActionItem> = options
                    .iter()
                    .map(|o| ActionItem {
                        id: format!("ov:{key}:{o}").into(),
                        label: (*o).into(),
                        check: true,
                        checked: *o == current,
                        enabled: true,
                        ..Default::default()
                    })
                    .collect();
                self.show_menu(k.label, items);
            }
            overrides::Kind::Number { .. } | overrides::Kind::Text(_) => {
                let number = matches!(k.kind, overrides::Kind::Number { .. });
                self.open_input(&format!("ov:{key}"), k.label, "", &spec.text(state, id));
                if number {
                    self.ui(|ui| ui.set_input_number(true));
                }
            }
            overrides::Kind::Toggle => {}
        }
    }

    /// `updateExcludeFromRecents`.
    pub(crate) fn apply_hidden(self: &Arc<Self>, hidden: bool) {
        self.spawn(move |app| {
            if let Err(e) = app.send_hidden(hidden) {
                app.app_log("warning", format!("app.hidden({hidden}) failed: {e}"));
            }
        });
    }

    /// The switch goes back when the shell could not change the task.
    fn toggle_hidden(self: &Arc<Self>, hidden: bool) {
        self.spawn(move |app| {
            let Err(e) = app.send_hidden(hidden) else {
                return;
            };
            app.app_log("warning", format!("app.hidden({hidden}) failed: {e}"));
            if app.store.locked().state.settings.general.hidden == hidden {
                app.update_general(Effect::None, |g| g.hidden = !hidden);
            }
            app.toast(format!("设置从最近任务中隐藏失败：{e}"));
        });
    }

    fn send_hidden(&self, hidden: bool) -> Result<Value, String> {
        self.shell_bridge()
            .and_then(|b| b.shell("app.hidden", json!({"value": hidden}), CALL))
    }

    /// `handleClose`: 退出时最小化 sends the task back (`system.back`), else it ends.
    pub(crate) fn close_app(self: &Arc<Self>) {
        let minimize = self.store.locked().state.settings.general.minimize_on_exit;
        self.spawn(move |app| {
            // Offline or still connecting: any open bridge, else the activity itself.
            let open = |b: Option<crate::bridge::Bridge>| b.filter(|b| !b.is_closed());
            let bridge = app
                .bridge()
                .ok()
                .or_else(|| open(app.pending_bridge.locked().clone()))
                .or_else(|| open(app.init_bridge.locked().clone()));
            let closed = bridge
                .map(|b| b.shell("app.close", json!({"minimize": minimize}), CALL))
                .is_some_and(|r| r.is_ok());
            if !closed {
                crate::activity::leave(minimize);
            }
        });
    }

    /// `messageTest`: one banner for each level, in turn.
    fn message_test(self: &Arc<Self>) {
        let app = self.clone();
        std::thread::spawn(move || {
            for (name, level) in [
                ("info", crate::ToastLevel::Info),
                ("success", crate::ToastLevel::Success),
                ("warning", crate::ToastLevel::Warning),
                ("error", crate::ToastLevel::Error),
            ] {
                app.show_toast(format!("{name}: 这是一条消息。"), level, None);
                std::thread::sleep(std::time::Duration::from_millis(1500));
            }
        });
    }

    fn logs_test(self: &Arc<Self>) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        for i in 0..1000 {
            let text = format!("[{i}]{}", settings_view::random_secret(20 + i % 180));
            self.push_log(&json!({"level": "info", "time": now, "text": text}));
        }
    }

    /// `shakingStore`: profile, provider, rule set and script files nothing names any more go.
    fn prune_cache(self: &Arc<Self>) {
        static PRUNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let Some(busy) = crate::panics::Busy::take(&PRUNING) else {
            return;
        };
        self.spawn(move |app| {
            let _busy = busy;
            let core_home = app.core_home.locked().clone();
            let scans = {
                let store = app.store.locked();
                let s = &store.state;
                let profiles: HashSet<String> = s.profiles.iter().map(|p| p.id.clone()).collect();
                let rule_sets = s.settings.rule_sets.iter().map(|r| r.file_name()).collect();
                let scripts = s.settings.scripts.iter().map(|sc| sc.id.clone()).collect();
                let mut scans = vec![
                    (store.dir.join("profiles"), profiles.clone(), false),
                    (store.dir.join(crate::backup::SCRIPTS_DIR), scripts, false),
                ];
                // Before the Core's hello its home is unknown.
                if !core_home.as_os_str().is_empty() {
                    scans.push((core_home.join("profiles").join("providers"), profiles, true));
                    scans.push((
                        core_home.join(crate::backup::RULE_SETS_DIR),
                        rule_sets,
                        false,
                    ));
                }
                scans
            };
            let mut removed = 0;
            for (dir, live, dirs) in &scans {
                for path in orphan_paths(dir, live, *dirs, SystemTime::now()) {
                    let gone = if path.is_dir() {
                        std::fs::remove_dir_all(&path)
                    } else {
                        std::fs::remove_file(&path)
                    };
                    if gone.is_ok() {
                        removed += 1;
                    }
                }
            }
            app.toast(if removed == 0 {
                "没有需要修剪的缓存".to_string()
            } else {
                format!("已修剪 {removed} 个文件")
            });
        });
    }

    /// `handleClear`: the provider files of every profile, gone ones too, then `clearAppData`.
    pub(crate) fn clear_data(self: &Arc<Self>) {
        // Held until the exit: a second confirm meanwhile is ignored.
        static CLEARING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let Some(busy) = crate::panics::Busy::take(&CLEARING) else {
            return self.toast("正在清除数据…");
        };
        self.mitm_loading("正在清除数据…");
        self.spawn(move |app| {
            let _busy = busy;
            let mut ids: Vec<i64> = {
                let store = app.store.locked();
                store
                    .state
                    .profiles
                    .iter()
                    .filter_map(|p| p.id.parse().ok())
                    .collect()
            };
            let home = app.core_home_or_home();
            let providers = home.join("profiles").join("providers");
            for entry in std::fs::read_dir(&providers)
                .into_iter()
                .flatten()
                .flatten()
            {
                match entry.file_name().to_string_lossy().parse::<i64>() {
                    Ok(id) if id > 0 => ids.push(id),
                    _ => {}
                }
            }
            ids.sort_unstable();
            ids.dedup();
            // Offline as in `init_clear`: the Core's clears are logged, the rest goes on.
            let core = app.bridge();
            let clears: Vec<_> = ids
                .into_iter()
                .map(|id| {
                    let core = core.clone();
                    let app = app.clone();
                    std::thread::spawn(move || {
                        let cleared = core.and_then(|b| {
                            b.call("profile.clearEffect", json!({ "profileId": id }), CALL)
                        });
                        if let Err(e) = cleared {
                            app.app_log("warning", format!("clearEffect({id}) failed: {e}"));
                        }
                    })
                })
                .collect();
            for clear in clears {
                let _ = clear.join();
            }
            match app.shell_bridge().ok() {
                Some(b) => {
                    let _ = b.shell("vpn.stop", json!({}), Duration::from_secs(20));
                    let _ = b.shell("app.clearPreferences", json!({}), CALL);
                }
                None => app.app_log("warning", "clearData: no shell to stop the VPN"),
            }
            let _ = std::fs::remove_dir_all(&providers);
            let (dir, saving) = {
                let mut store = app.store.locked();
                let saving = store.stop_saving();
                (store.dir.clone(), saving)
            };
            match std::fs::remove_dir_all(&dir) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    app.store.locked().resume_saving(saving);
                    app.mitm_loading("");
                    app.toast(format!("清除数据失败：{e}"));
                }
                _ => std::process::exit(0),
            }
        });
    }

    /// `_DeveloperModeDetector`: five taps, each within a second of the last.
    fn logo_tapped(self: &Arc<Self>) {
        let enough = {
            let mut taps = self.logo_taps.locked();
            let now = Instant::now();
            if taps
                .1
                .is_some_and(|t| now.duration_since(t) > Duration::from_secs(1))
            {
                taps.0 = 0;
            }
            taps.0 += 1;
            taps.1 = Some(now);
            let enough = taps.0 >= 5;
            if enough {
                *taps = (0, None);
            }
            enough
        };
        if enough {
            self.update_settings(Effect::None, |s| s.developer_mode = true);
            self.toast("开发者模式已启用。");
        }
    }

    /// What the shell's hello says about the app, and what runs once it is connected.
    pub(crate) fn on_connected(self: &Arc<Self>, hello: &Value) {
        self.sync_bars();
        if let Some(v) = hello.get("versionName").and_then(Value::as_str) {
            *self.app_version.locked() = v.to_string();
            let label: SharedString = format!("v{}", v.trim_start_matches('v')).into();
            self.ui(move |ui| ui.set_app_version(label));
        }
        let (general, auto_check) = {
            let s = &self.store.locked().state.settings;
            (s.general.clone(), s.auto_check_update)
        };
        if general.hidden {
            self.apply_hidden(true);
        }
        if !self
            .started_once
            .swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            self.clear_update_downloads();
            if auto_check {
                self.check_update(false);
            }
            let trouble = self.store.locked().trouble.clone();
            match trouble {
                Some(trouble) => {
                    let (title, text) = trouble.tip();
                    self.alert(title, text);
                }
                None => self.show_boot_tip(),
            }
            let running = self.run_state.locked().as_str() == "STARTED";
            if general.auto_run
                && !running
                && !self.kernel_resume_pending()
                && !self.boot_degraded()
            {
                self.start_requested();
            }
        }
    }
}

/// Whether a 进阶配置 row opens a page of its own.
fn advanced_opens(id: &str) -> bool {
    overrides::spec(id).is_some()
        || matches!(
            id,
            "rules" | "scripts" | "filters" | "rule-sets" | "icon-sets" | "custom-proxies"
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_custom_row_opens_its_page() {
        let s = store::Settings::default();
        for id in ["rule-sets", "filters", "icon-sets", "custom-proxies"] {
            assert!(advanced_opens(id), "{id}");
            assert!(page_meta(&s, id).known, "{id}");
        }
    }

    #[test]
    fn empty_lists_add_from_the_bar_and_the_empty_state() {
        let s = store::Settings::default();
        for page in [
            "filters",
            "scripts",
            "rule-sets",
            "icon-sets",
            "rules",
            "user-agents",
            "mitm-hosts",
            "mitm-modules",
        ] {
            let m = page_meta(&s, page);
            assert!(m.known, "{page}");
            assert_eq!(m.action, "add-circle", "{page}");
            assert!(m.action_empty, "{page}");
            // 用户代理 always lists the built-in ones, so it never shows an empty state.
            let add = if page == "user-agents" { "" } else { "添加" };
            assert_eq!(m.empty_action, add, "{page}");
        }
    }

    #[test]
    fn list_pages_add_from_the_bar_and_the_empty_state() {
        let s = store::Settings::default();
        for page in ["list", "map"] {
            let m = page_meta(&s, page);
            assert!(m.known, "{page}");
            assert_eq!(m.action, "add-circle", "{page}");
            assert!(m.action_empty, "{page}");
            assert_eq!(m.empty, "暂无数据", "{page}");
            assert_eq!(m.empty_action, "添加", "{page}");
        }
    }

    #[test]
    fn selecting_rules_drops_the_add_button() {
        let m = page_meta(&store::Settings::default(), "rules-select");
        assert_ne!(m.action, "add-circle");
    }

    #[test]
    fn trim_keeps_live_and_fresh_files() {
        let dir = std::env::temp_dir().join(format!("sc-prune-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("9")).unwrap();
        for name in ["1.yaml", "2.yaml", "abc.mrs"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let live: HashSet<String> = ["1".to_string(), "abc".to_string()].into();
        assert!(orphan_paths(&dir, &live, true, SystemTime::now()).is_empty());
        let later = SystemTime::now() + PRUNE_GRACE * 2;
        let mut gone = orphan_paths(&dir, &live, false, later);
        assert_eq!(gone, vec![dir.join("2.yaml")]);
        gone = orphan_paths(&dir, &live, true, later);
        gone.sort();
        assert_eq!(gone, vec![dir.join("2.yaml"), dir.join("9")]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
