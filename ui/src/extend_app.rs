//! 扩展 on `App`'s side (FlClash: lib/views/profiles/extend): the page, 编辑全局规则, the added rules
//! pages it hosts for the profile's own rules and the app's, the exit picker (also under a
//! custom profile's 更多), 立即应用, and the MITM modules' exits read through the Core.

use crate::extend::{self, ExitRow, Outbounds};
use crate::mitm::{MitmModule, ModuleRead};
use crate::mitm_network::Network;
use crate::panics::LockExt;
use crate::rules_app::{self, PAGES};
use crate::settings_app::sections_model;
use crate::store::State;
use crate::{ActionItem, App, PageMeta, RuleRow, SetRow, SetSection};
use serde_json::{json, Value};
use slint::{ModelRc, SharedString, VecModel};
use std::collections::{BTreeSet, HashSet};
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Long enough that a quick apply still reads as one.
const MIN_APPLYING: Duration = Duration::from_millis(600);

struct ExtUi {
    profile: String,
    stack: Vec<String>,
    /// The inputs as last applied, or as they were on opening.
    applied: Value,
    outbounds: Option<Outbounds>,
    fallback: Option<String>,
    applying: bool,
    query: String,
    /// The outbounds are still being read from the Core.
    loading: bool,
    /// `scriptOutboundsProvider`'s error: the profile's script failed to run.
    script_error: Option<String>,
    read_error: Option<String>,
    /// `profile.inspect` failed: the outbounds stand, the fallback is unknown.
    rules_error: Option<String>,
}

/// The exit sheet waiting for the outbounds: its profile and exit.
static EXIT_SHEET: Mutex<Option<(String, String)>> = Mutex::new(None);
/// `_appliedInputs`: the profile and its inputs as the Core last took them.
static APPLIED: Mutex<Option<(String, Value)>> = Mutex::new(None);

static EXT: Mutex<ExtUi> = Mutex::new(ExtUi {
    profile: String::new(),
    stack: Vec::new(),
    applied: Value::Null,
    outbounds: None,
    fallback: None,
    applying: false,
    query: String::new(),
    loading: false,
    script_error: None,
    read_error: None,
    rules_error: None,
});

static MODULES: Mutex<Vec<(String, String, ModuleRead)>> = Mutex::new(Vec::new());

/// `profile.outbounds` of a profile file, by profile id and update time.
static OUTBOUNDS: Mutex<Option<(String, u64, Outbounds)>> = Mutex::new(None);

fn row(id: &str, kind: &str, title: &str, subtitle: &str) -> SetRow {
    SetRow {
        id: id.into(),
        kind: kind.into(),
        title: title.into(),
        subtitle: subtitle.into(),
        enabled: true,
        ..Default::default()
    }
}

fn section(title: &str, rows: Vec<SetRow>) -> SetSection {
    SetSection {
        title: title.into(),
        footer: "".into(),
        rows: ModelRc::new(VecModel::from(rows)),
    }
}

fn top() -> String {
    EXT.locked().stack.last().cloned().unwrap_or_default()
}

/// `_buildExit` rows as `ExitsSection` shows them.
pub fn exit_section(rows: &[ExitRow]) -> Option<SetSection> {
    if rows.is_empty() {
        return None;
    }
    let rows = rows
        .iter()
        .map(|r| SetRow {
            trailing: r.target.as_deref().unwrap_or("默认").into(),
            invalid: r.invalid,
            ..row(&format!("exit:{}", r.exit), "exit", &r.exit, &r.subtitle)
        })
        .collect();
    Some(section("出口", rows))
}

/// `_EditGlobalAddedRules`: 前往配置附加规则 while not searching, then each of the app's
/// added rules with its switch.
fn global_sections(state: &State, profile_id: &str, query: &str) -> Vec<SetSection> {
    let off = extend::disabled_ids(state, profile_id);
    let rows: Vec<SetRow> = state
        .settings
        .added_rules
        .iter()
        .filter(|r| crate::rules::matches(r, query))
        .map(|r| SetRow {
            on: !off.contains(&r.id),
            ..row(&format!("g:{}", r.id), "toggle", &r.line(), "")
        })
        .collect();
    if rows.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    if query.trim().is_empty() {
        out.push(section(
            "",
            vec![row("goto", "open", "前往配置附加规则", "")],
        ));
    }
    out.push(section("", rows));
    out
}

/// 编辑全局规则 as the page shell shows it.
pub fn global_view(state: &State, profile_id: &str, query: &str) -> (PageMeta, Vec<SetSection>) {
    (
        global_meta(!query.trim().is_empty()),
        global_sections(state, profile_id, query),
    )
}

fn global_meta(searching: bool) -> PageMeta {
    PageMeta {
        known: true,
        title: "编辑全局规则".into(),
        search: true,
        empty: if searching {
            "没有匹配的结果"
        } else {
            "暂无规则"
        }
        .into(),
        empty_action: if searching {
            ""
        } else {
            "前往配置附加规则"
        }
        .into(),
        ..Default::default()
    }
}

/// `AddedRulesSection`'s `RuleItem`: custom exits and built-in targets toned, the rest marked.
pub fn added_rule_row(r: &crate::custom_profile::ProfileRule, selected: bool) -> RuleRow {
    use crate::profile_rules as pr;
    let tone = if r.custom_exit {
        Some(3)
    } else if r.action == "SUB-RULE" {
        None
    } else {
        match r.target.to_uppercase().as_str() {
            "DIRECT" | "COMPATIBLE" => Some(1),
            "REJECT" | "REJECT-DROP" => Some(2),
            "PASS" | "PASS-RULE" | "GLOBAL" => Some(3),
            _ => None,
        }
    };
    RuleRow {
        id: r.id.to_string().into(),
        name: pr::name(&r.action).into(),
        content: pr::real_content(r).into(),
        target: pr::real_target(r).into(),
        tone: tone.unwrap_or(4),
        invalid: tone.is_none(),
        selected,
    }
}

/// `targetErrorTip`: what the info button on a marked rule says.
pub fn added_rule_issue(r: &crate::custom_profile::ProfileRule) -> String {
    if r.action == "SUB-RULE" {
        format!("{} 是一个无效的SUB_RULE", r.sub_rule)
    } else {
        format!("{} 是一个无效的策略", r.target)
    }
}

/// `ExtendView`'s sections: 脚本 (`ScriptContent`), the profile's own added rules as
/// `RuleItem`s (selected ones checked), then 控制全局附加规则 and 出口.
pub fn main_view(
    state: &State,
    profile_id: &str,
    selected: &BTreeSet<u64>,
    exits: &[ExitRow],
) -> (Vec<SetSection>, Vec<RuleRow>, Vec<SetSection>) {
    let script = state
        .profiles
        .iter()
        .find(|p| p.id == profile_id)
        .and_then(|p| p.script_id.as_deref())
        .and_then(|id| state.settings.scripts.iter().find(|s| s.id == id))
        .map_or("无", |s| s.label.as_str());
    let top = vec![section(
        "脚本",
        vec![
            SetRow {
                trailing: script.into(),
                ..row("script", "options", "扩展脚本", "")
            },
            row("script-go", "open", "前往配置脚本", ""),
        ],
    )];
    let rules = crate::custom_profile::rules(state, profile_id)
        .into_iter()
        .map(|r| added_rule_row(r, selected.contains(&r.id)))
        .collect();
    let (kept, all) = extend::enabled_count(state, profile_id);
    let mut bottom = vec![section(
        "",
        vec![SetRow {
            trailing: if all > 0 {
                format!("{kept}/{all}").into()
            } else {
                "".into()
            },
            ..row("global", "open", "控制全局附加规则", "")
        }],
    )];
    bottom.extend(exit_section(exits));
    (top, rules, bottom)
}

/// What the main page shows besides the store, gathered off the UI thread.
struct Main {
    selected: BTreeSet<u64>,
    exits: Vec<ExitRow>,
    apply: bool,
    applying: bool,
}

impl App {
    pub(crate) fn bind_extend(self: &Arc<Self>, ui: &crate::AppWindow) {
        let a = self.clone();
        ui.on_ext_open(move |id| a.open_extend(&id));
        let a = self.clone();
        ui.on_ext_clicked(move |id| a.ext_clicked(&id));
        let a = self.clone();
        ui.on_ext_toggled(move |id, on| a.ext_toggled(&id, on));
        let a = self.clone();
        ui.on_ext_back(move || a.ext_back());
        let a = self.clone();
        ui.on_ext_search(move |q| match top().as_str() {
            "rules" => {
                a.rules_clicked("rules", &format!("search:{q}"));
            }
            "global" => {
                EXT.locked().query = q.to_string();
                a.publish_ext();
            }
            _ => {}
        });
    }

    /// The profile long-press menu's 扩展.
    pub(crate) fn open_extend(self: &Arc<Self>, id: &str) {
        let path = self.store.locked().profile_path(id);
        // `_checkUnappliedOnOpen`: what the Core runs, not what the store holds now.
        let applied = APPLIED
            .locked()
            .as_ref()
            .filter(|(p, _)| p == id)
            .map(|(_, v)| v.clone())
            .unwrap_or(Value::Null);
        {
            let mut ext = EXT.locked();
            ext.profile = id.into();
            ext.stack = vec!["main".into()];
            ext.applied = applied;
            ext.outbounds = None;
            ext.fallback = None;
            ext.applying = false;
            ext.query.clear();
            ext.loading = true;
            ext.script_error = None;
            ext.read_error = None;
            ext.rules_error = None;
        }
        self.rules_unhost(true);
        self.ui(|ui| {
            ui.set_ext_query("".into());
            ui.set_ext_searching(false);
        });
        self.publish_ext();
        self.show_ext_page();
        let id = id.to_string();
        self.spawn(move |app| app.load_extend(&id, &path));
    }

    /// The profile's outbounds and where unmatched traffic goes, for the exits.
    fn load_extend(self: &Arc<Self>, id: &str, path: &Path) {
        self.read_extend(id, path);
        {
            let mut ext = EXT.locked();
            if ext.profile == id {
                ext.loading = false;
            }
        }
        let Some((pid, exit)) = EXIT_SHEET.locked().take() else {
            return;
        };
        let app = self.clone();
        self.ui(move |ui| {
            if ui.get_choice_open()
                && ui.get_choice_loading()
                && ui.get_choice_title() == exit.as_str()
            {
                app.open_exit_sheet(&pid, &exit);
            }
        });
    }

    fn read_extend(self: &Arc<Self>, id: &str, path: &Path) {
        match self.bridge() {
            Err(e) => {
                let mut ext = EXT.locked();
                if ext.profile == id {
                    ext.read_error = Some(format!("读取配置出口失败：{e}"));
                }
            }
            Ok(bridge) => self.read_extend_with(&bridge, id, path),
        }
        self.module_exits();
        self.publish_ext();
    }

    fn read_extend_with(self: &Arc<Self>, bridge: &crate::bridge::Bridge, id: &str, path: &Path) {
        if self.profile_script(id).is_some() {
            let (outbounds, fallback, error) = match self.scripted_profile(bridge, id, path) {
                Ok(Some((_, config))) => (
                    Some(extend::config_outbounds(&config)),
                    extend::match_target(&crate::script::match_lines(&config)),
                    None,
                ),
                Ok(None) => (None, None, None),
                Err(e) => (None, None, Some(e)),
            };
            let mut ext = EXT.locked();
            if ext.profile == id {
                ext.outbounds = outbounds;
                ext.fallback = fallback;
                ext.script_error = error;
                ext.read_error = None;
                ext.rules_error = None;
            }
            return;
        }
        let (outbounds, read_error) = match self.read_outbounds(bridge, id, path) {
            Ok(o) => (o, None),
            Err(e) => (None, Some(format!("读取配置出口失败：{e}"))),
        };
        let mut rules_error = None;
        let fallback = self
            .inspect_profile(bridge, path, Duration::from_secs(20))
            .inspect_err(|e| rules_error = Some(format!("读取配置规则失败：{e}")))
            .ok()
            .and_then(|i| {
                let lines: Vec<String> = i
                    .get("matchRules")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                extend::match_target(&lines)
            });
        let mut ext = EXT.locked();
        if ext.profile == id {
            ext.outbounds = outbounds;
            ext.fallback = fallback;
            ext.script_error = None;
            ext.read_error = read_error;
            ext.rules_error = rules_error;
        }
    }

    /// `profile.outbounds` of the profile's file, kept until the profile updates.
    pub(crate) fn profile_outbounds(
        &self,
        bridge: &crate::bridge::Bridge,
        id: &str,
        path: &Path,
    ) -> Option<Outbounds> {
        self.read_outbounds(bridge, id, path).ok().flatten()
    }

    /// `profile_outbounds` with the Core's error; `None` for a profile no longer listed.
    fn read_outbounds(
        &self,
        bridge: &crate::bridge::Bridge,
        id: &str,
        path: &Path,
    ) -> Result<Option<Outbounds>, String> {
        let updated = {
            let store = self.store.locked();
            match store.state.profiles.iter().find(|p| p.id == id) {
                Some(p) => p.updated,
                None => return Ok(None),
            }
        };
        if let Some((cid, cu, o)) = OUTBOUNDS.locked().as_ref() {
            if cid == id && *cu == updated {
                return Ok(Some(o.clone()));
            }
        }
        let answer = bridge.call(
            "profile.outbounds",
            json!({"profile": crate::profile_ref(path)}),
            Duration::from_secs(20),
        )?;
        let o = extend::outbounds_of(&answer);
        *OUTBOUNDS.locked() = Some((id.into(), updated, o.clone()));
        Ok(Some(o))
    }

    /// `enabledMitmModules`, each read once per version of its file, arguments and attachments.
    pub(crate) fn enabled_module_reads(&self) -> Vec<(MitmModule, ModuleRead)> {
        let settings = self.store.locked().state.settings.clone();
        if !settings.mitm.enable {
            return Vec::new();
        }
        settings
            .mitm_modules
            .iter()
            .filter(|m| m.enabled)
            .filter_map(|m| Some((m.clone(), self.module_read(m).ok()?)))
            .collect()
    }

    /// `mitmModuleContentProvider`: the module read once per version of its file, arguments
    /// and attachments.
    pub(crate) fn module_read(&self, m: &MitmModule) -> Result<ModuleRead, String> {
        let path = self.module_path(m);
        let stamp = std::fs::metadata(&path)
            .map(|md| {
                let at = md
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos());
                format!(
                    "{}:{}:{at}:{:?}:{:?}",
                    m.updated,
                    md.len(),
                    m.arguments,
                    m.attachments()
                )
            })
            .unwrap_or_default();
        let cached = MODULES
            .locked()
            .iter()
            .find(|(id, s, _)| *id == m.id && *s == stamp)
            .map(|(_, _, r)| r.clone());
        if let Some(r) = cached {
            return Ok(r);
        }
        let r = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|text| self.read_text(&text, &m.arguments, &m.attachments()))?;
        let kept: HashSet<String> = self
            .store
            .locked()
            .state
            .settings
            .mitm_modules
            .iter()
            .map(|k| k.id.clone())
            .collect();
        let mut cache = MODULES.locked();
        cache.retain(|(id, _, _)| *id != m.id && kept.contains(id));
        cache.push((m.id.clone(), stamp, r.clone()));
        Ok(r)
    }

    pub(crate) fn module_exits(&self) -> Vec<(String, Vec<String>)> {
        let read: Vec<(String, Vec<String>)> = self
            .enabled_module_reads()
            .into_iter()
            .map(|(m, r)| (m.name, r.named_policies))
            .collect();
        extend::module_exits(&read)
    }

    pub(crate) fn module_network(&self) -> Network {
        let read = self.enabled_module_reads();
        Network::merge(read.iter().map(|(_, r)| &r.network))
    }

    pub(crate) fn cached_module_reads(&self) -> Vec<(MitmModule, ModuleRead)> {
        let settings = self.store.locked().state.settings.clone();
        if !settings.mitm.enable {
            return Vec::new();
        }
        let cache = MODULES.locked();
        settings
            .mitm_modules
            .iter()
            .filter(|m| m.enabled)
            .filter_map(|m| {
                let (_, _, r) = cache.iter().find(|(id, _, _)| *id == m.id)?;
                Some((m.clone(), r.clone()))
            })
            .collect()
    }

    /// [module_exits] as last read, without asking the Core.
    fn cached_module_exits(&self) -> Vec<(String, Vec<String>)> {
        let read: Vec<(String, Vec<String>)> = self
            .cached_module_reads()
            .into_iter()
            .map(|(m, r)| (m.name, r.named_policies))
            .collect();
        extend::module_exits(&read)
    }

    /// Reads the modules again, then shows their exits under 更多 and on 扩展.
    pub(crate) fn refresh_module_exits(self: &Arc<Self>) {
        self.spawn(|app| {
            app.module_exits();
            app.publish_ext();
            app.publish_pm();
        });
    }

    /// The profile's outbounds and fallback: a custom profile's own, else what was loaded.
    fn outbounds_for(
        &self,
        state: &State,
        profile_id: &str,
    ) -> (Option<Outbounds>, Option<String>) {
        let Some(p) = state.profiles.iter().find(|p| p.id == profile_id) else {
            return (None, None);
        };
        if p.is_custom() {
            let lines: Vec<String> = crate::custom_profile::rules(state, profile_id)
                .iter()
                .map(|r| r.raw())
                .collect();
            return (
                Some(extend::custom_outbounds(state, profile_id)),
                extend::match_target(&lines),
            );
        }
        let ext = EXT.locked();
        if ext.profile == profile_id {
            (ext.outbounds.clone(), ext.fallback.clone())
        } else {
            (None, None)
        }
    }

    /// `ExitsSection`'s rows; a custom profile has only the modules' exits.
    pub(crate) fn exit_rows(&self, state: &State, profile_id: &str) -> Vec<ExitRow> {
        let Some(p) = state.profiles.iter().find(|p| p.id == profile_id) else {
            return Vec::new();
        };
        let modules = self.cached_module_exits();
        let custom = p.is_custom();
        let rules = if custom {
            Vec::new()
        } else {
            let mut all = extend::own_rules(state, profile_id);
            all.extend(extend::enabled_global(state, profile_id));
            all
        };
        let (outbounds, fallback) = self.outbounds_for(state, profile_id);
        // `_buildExit`'s `usable`: the tailnet's outbound counts while it is joined.
        let mesh = state.settings.tailscale.enable;
        let names = outbounds.map(|o| {
            let mut names = o.names();
            if mesh {
                names.insert(crate::tailscale::OUTBOUND.to_string());
            }
            names
        });
        extend::exits(&rules, &modules, custom)
            .iter()
            .map(|e| {
                extend::exit_row(
                    e,
                    p.exit_targets.get(e).map(String::as_str),
                    names.as_ref(),
                    fallback.as_deref(),
                    modules.iter().find(|(x, _)| x == e).map(|(_, m)| m),
                )
            })
            .collect()
    }

    /// `ExitsSection._handleSelect`: 默认 (where it goes now), 基础策略, 规则目标 and 代理.
    /// `ScriptContent`'s 扩展脚本: 无, then every script.
    fn open_script_sheet(self: &Arc<Self>, profile_id: &str) {
        let state = self.store.locked().state.clone();
        let Some(p) = state.profiles.iter().find(|p| p.id == profile_id) else {
            return;
        };
        let current = p
            .script_id
            .as_deref()
            .filter(|id| state.settings.scripts.iter().any(|s| s.id == *id))
            .unwrap_or("");
        let item = |id: &str, label: &str| ActionItem {
            id: format!("ext-script:{profile_id}\t{id}").into(),
            label: label.into(),
            check: true,
            checked: current == id,
            enabled: true,
            ..Default::default()
        };
        let mut items = vec![item("", "无")];
        items.extend(state.settings.scripts.iter().map(|s| item(&s.id, &s.label)));
        if let Some(first) = items.get_mut(1) {
            first.section = true;
        }
        self.show_menu("扩展脚本", items);
    }

    pub(crate) fn open_exit_sheet(self: &Arc<Self>, profile_id: &str, exit: &str) {
        let state = self.store.locked().state.clone();
        let Some(p) = state.profiles.iter().find(|p| p.id == profile_id) else {
            return;
        };
        let (outbounds, fallback) = self.outbounds_for(&state, profile_id);
        let (failed, rules_error) = {
            let ext = EXT.locked();
            if ext.profile == profile_id {
                let unread = ext
                    .read_error
                    .clone()
                    .filter(|_| outbounds.is_none())
                    .map(|e| ("读取出口失败", e));
                let script = ext.script_error.clone().map(|e| ("脚本运行失败", e));
                // A custom profile's fallback is its own rules', never the inspect's.
                let rules = ext.rules_error.clone().filter(|_| !p.is_custom());
                (script.or(unread), rules)
            } else {
                (None, None)
            }
        };
        if let Some((label, error)) = failed {
            *EXIT_SHEET.locked() = None;
            let title: SharedString = exit.into();
            let pick: SharedString = format!("ext-exit:{profile_id}\t{exit}\t").into();
            self.ui(move |ui| {
                ui.set_choice_title(title);
                ui.set_choice_items(ModelRc::default());
                ui.set_choice_loading(false);
                ui.set_choice_subtitle("".into());
                ui.set_choice_error_label(label.into());
                ui.set_choice_error(error.into());
                ui.set_choice_error_pick(pick);
                ui.set_choice_open(true);
            });
            return;
        }
        let current = p.exit_targets.get(exit).cloned().unwrap_or_default();
        let loading = outbounds.is_none() && {
            let ext = EXT.locked();
            ext.profile == profile_id && ext.loading
        };
        *EXIT_SHEET.locked() = loading.then(|| (profile_id.to_string(), exit.to_string()));
        let outbounds = outbounds.unwrap_or_default();
        let item = |target: &str, label: &str, subtitle: &str, heading: &str| ActionItem {
            id: format!("ext-exit:{profile_id}\t{exit}\t{target}").into(),
            label: label.into(),
            subtitle: subtitle.into(),
            heading: heading.into(),
            check: true,
            checked: current == target,
            enabled: true,
            ..Default::default()
        };
        let mut items = vec![item(
            "",
            "默认",
            &extend::default_target(exit, &outbounds, fallback.as_deref()),
            "",
        )];
        let groups: BTreeSet<&str> = outbounds.groups.iter().map(|(n, _)| n.as_str()).collect();
        let mesh: &[&str] = if state.settings.tailscale.enable {
            &[crate::tailscale::OUTBOUND]
        } else {
            &[]
        };
        let basic: Vec<&str> = crate::rules::TARGETS
            .iter()
            .copied()
            .filter(|t| !groups.contains(t))
            .chain(mesh.iter().copied())
            .collect();
        for (i, t) in basic.iter().enumerate() {
            items.push(item(t, t, "", if i == 0 { "基础策略" } else { "" }));
        }
        for (heading, list) in [
            ("规则目标", &outbounds.groups),
            ("代理", &outbounds.proxies),
        ] {
            for (i, (n, t)) in list.iter().enumerate() {
                items.push(item(n, n, t, if i == 0 { heading } else { "" }));
            }
        }
        let title: SharedString = exit.into();
        self.ui(move |ui| {
            ui.set_choice_title(title);
            ui.set_choice_items(ModelRc::new(VecModel::from(items)));
            ui.set_choice_loading(loading);
            ui.set_choice_error("".into());
            ui.set_choice_subtitle(rules_error.unwrap_or_default().into());
            ui.set_choice_open(true);
        });
    }

    /// A pick from the exit sheet; false when it is not one.
    pub(crate) fn ext_picked(self: &Arc<Self>, key: &str, value: &str) -> bool {
        if key == "ext-script" {
            let (pid, script) = value.split_once('\t').unwrap_or((value, ""));
            {
                let mut store = self.store.locked();
                if let Some(p) = store.state.profiles.iter_mut().find(|p| p.id == pid) {
                    p.script_id = (!script.is_empty()).then(|| script.to_string());
                }
                store.save();
            }
            let (id, path) = {
                let store = self.store.locked();
                (pid.to_string(), store.profile_path(pid))
            };
            self.publish_ext();
            self.spawn(move |app| app.load_extend(&id, &path));
            return true;
        }
        if key != "ext-exit" {
            return false;
        }
        let mut parts = value.splitn(3, '\t');
        let (Some(pid), Some(exit), Some(target)) = (parts.next(), parts.next(), parts.next())
        else {
            return true;
        };
        {
            let mut store = self.store.locked();
            if let Some(p) = store.state.profiles.iter_mut().find(|p| p.id == pid) {
                p.exit_targets =
                    extend::with_target(std::mem::take(&mut p.exit_targets), exit, target);
            }
            store.save();
        }
        self.publish_ext();
        self.publish_pm();
        true
    }

    fn has_changes(&self, state: &State, ext: &ExtUi) -> bool {
        state.active.as_deref() == Some(ext.profile.as_str())
            && self.configured.load(Ordering::SeqCst)
            && extend::inputs(state, &ext.profile) != ext.applied
    }

    fn show_ext_page(self: &Arc<Self>) {
        let page = if top() == "main" { "extend" } else { "ext" };
        self.ui(move |ui| ui.set_profiles_page(page.into()));
    }

    pub(crate) fn publish_ext(self: &Arc<Self>) {
        let (pid, page, query) = {
            let ext = EXT.locked();
            if ext.profile.is_empty() || ext.stack.is_empty() {
                return;
            }
            (
                ext.profile.clone(),
                ext.stack.last().cloned().unwrap_or_default(),
                ext.query.clone(),
            )
        };
        let state = self.store.locked().state.clone();
        if page == "main" {
            let scoped = rules_app::scope().as_deref() == Some(pid.as_str());
            let main = {
                let ext = EXT.locked();
                Main {
                    selected: if scoped {
                        rules_app::selected()
                    } else {
                        BTreeSet::new()
                    },
                    exits: Vec::new(),
                    apply: ext.profile == pid && self.has_changes(&state, &ext),
                    applying: ext.applying,
                }
            };
            let main = Main {
                exits: self.exit_rows(&state, &pid),
                ..main
            };
            self.ui(move |ui| {
                let (top, rules, bottom) = main_view(&state, &pid, &main.selected, &main.exits);
                let selecting = !main.selected.is_empty();
                if let Some(m) = sections_model("ext-top", &pid, ui.get_ext_top(), top) {
                    ui.set_ext_top(m);
                }
                ui.set_ext_rules(ModelRc::new(VecModel::from(rules)));
                if let Some(m) = sections_model("ext-bottom", &pid, ui.get_ext_bottom(), bottom) {
                    ui.set_ext_bottom(m);
                }
                ui.set_ext_selecting(selecting);
                ui.set_ext_apply(main.apply);
                ui.set_ext_applying(main.applying);
            });
            return;
        }
        let settings = state.settings.clone();
        self.ui(move |ui| {
            let (meta, sections) = if page == "global" {
                global_view(&state, &pid, &query)
            } else {
                (
                    rules_app::page_meta(&settings, &page).unwrap_or_default(),
                    rules_app::sections(&settings, &page).unwrap_or_default(),
                )
            };
            ui.set_ext_meta(meta);
            let shown = format!("{pid}/{page}");
            if let Some(m) = sections_model("ext", &shown, ui.get_ext_sections(), sections) {
                ui.set_ext_sections(m);
            }
        });
    }

    fn push_ext(self: &Arc<Self>, page: &str) {
        EXT.locked().stack.push(page.into());
        self.publish_ext();
        self.show_ext_page();
    }

    /// Where the hosted added rules pages go: over 扩展 for the profile's own rules, in place
    /// of one another for the app's.
    pub(crate) fn ext_rules_page(self: &Arc<Self>, page: &str) {
        let scoped = rules_app::scope().is_some();
        {
            let mut ext = EXT.locked();
            let stack = &mut ext.stack;
            match page {
                "rules" if scoped => stack.truncate(1),
                "rules-select" if scoped => {}
                p if scoped => stack.push(p.into()),
                p => match stack.last_mut() {
                    Some(t) if PAGES.contains(&t.as_str()) => *t = p.into(),
                    _ => stack.push(p.into()),
                },
            }
        }
        self.publish_ext();
        self.show_ext_page();
    }

    fn ext_clicked(self: &Arc<Self>, id: &str) {
        let page = top();
        let pid = EXT.locked().profile.clone();
        match page.as_str() {
            "main" => {
                let own = Some(pid.clone());
                let selecting = rules_app::scope() == own && !rules_app::selected().is_empty();
                match id {
                    "apply" => self.apply_extend(),
                    "global" => self.push_ext("global"),
                    "script" => self.open_script_sheet(&pid),
                    "script-go" => self.ui(|ui| ui.invoke_open_tools("scripts".into())),
                    "hdr-add" | "hdr-presets" | "hdr-delete" | "hdr-select-all" => {
                        self.host_rules(own);
                        let (p, a) = match id {
                            "hdr-add" => ("rules", "action"),
                            "hdr-presets" => ("rules", "action2"),
                            "hdr-delete" => ("rules-select", "action"),
                            _ => ("rules-select", "action2"),
                        };
                        self.rules_clicked(p, a);
                    }
                    _ if id.starts_with("ar:") => {
                        self.added_rule_act(&pid, own, selecting, &id[3..])
                    }
                    _ => {
                        if let Some(exit) = id.strip_prefix("exit:") {
                            self.open_exit_sheet(&pid, exit);
                        }
                    }
                }
            }
            "global" => {
                if id == "goto" || id == "action" {
                    self.host_rules(None);
                    self.clear_rules_selection();
                    self.clear_rules_query();
                    EXT.locked().query.clear();
                    self.ui(|ui| {
                        ui.set_ext_query("".into());
                        ui.set_ext_searching(false);
                    });
                    self.push_ext("rules");
                }
            }
            p if PAGES.contains(&p) => {
                self.rules_clicked(p, id);
            }
            _ => {}
        }
    }

    /// An `AddedRulesSection` row's tap, select, info button or drag (`move:<from>:<to>`).
    fn added_rule_act(
        self: &Arc<Self>,
        pid: &str,
        own: Option<String>,
        selecting: bool,
        act: &str,
    ) {
        let (kind, arg) = act.split_once(':').unwrap_or((act, ""));
        match kind {
            "open" | "select" => {
                self.host_rules(own);
                let p = if selecting { "rules-select" } else { "rules" };
                let id = if kind == "open" {
                    format!("rule:{arg}")
                } else {
                    format!("long:rule:{arg}")
                };
                self.rules_clicked(p, &id);
            }
            "info" => {
                let found = {
                    let store = self.store.locked();
                    crate::custom_profile::rules(&store.state, pid)
                        .into_iter()
                        .find(|r| r.id.to_string() == arg)
                        .map(added_rule_issue)
                };
                if let Some(text) = found {
                    self.alert("提示", text);
                }
            }
            "move" => {
                let (from, to) = arg.split_once(':').unwrap_or_default();
                if let (Ok(from), Ok(to)) = (from.parse::<usize>(), to.parse::<usize>()) {
                    self.host_rules(own);
                    self.update_rules(|list| crate::rules::reorder(list, from, to));
                }
            }
            _ => {}
        }
    }

    fn ext_toggled(self: &Arc<Self>, id: &str, on: bool) {
        let page = top();
        if page == "global" {
            let Some(rid) = id.strip_prefix("g:").and_then(|i| i.parse::<u64>().ok()) else {
                return;
            };
            let pid = EXT.locked().profile.clone();
            {
                let mut store = self.store.locked();
                extend::set_disabled(&mut store.state, &pid, rid, !on);
                store.save();
            }
            self.publish_ext();
        } else if PAGES.contains(&page.as_str()) {
            self.rules_toggled(&page, id, on);
        }
    }

    pub(crate) fn ext_back(self: &Arc<Self>) {
        let page = top();
        let scoped = rules_app::scope().is_some();
        match page.as_str() {
            "main" => {
                if scoped && !rules_app::selected().is_empty() {
                    self.clear_rules_selection();
                    self.publish_ext();
                    return;
                }
                self.leave_extend();
                return;
            }
            "global" => {
                EXT.locked().query.clear();
                self.ui(|ui| {
                    ui.set_ext_query("".into());
                    ui.set_ext_searching(false);
                });
                EXT.locked().stack.pop();
            }
            "rules" => {
                self.clear_rules_selection();
                self.clear_rules_query();
                self.ui(|ui| {
                    ui.set_ext_query("".into());
                    ui.set_ext_searching(false);
                });
                EXT.locked().stack.pop();
            }
            "rules-select" => {
                self.clear_rules_selection();
                if let Some(t) = EXT.locked().stack.last_mut() {
                    *t = "rules".into();
                }
            }
            _ => {
                let mut ext = EXT.locked();
                if scoped {
                    ext.stack.pop();
                } else if let Some(t) = ext.stack.last_mut() {
                    *t = "rules".into();
                }
            }
        }
        self.publish_ext();
        self.show_ext_page();
    }

    /// Records what an apply that went through gave the Core.
    pub(crate) fn note_applied(&self, id: &str) {
        let inputs = extend::inputs(&self.store.locked().state, id);
        *APPLIED.locked() = Some((id.to_string(), inputs));
    }

    /// Leaving applies what changed, as `autoApplyProfile` on the page's dispose.
    fn leave_extend(self: &Arc<Self>) {
        let changed = {
            let state = self.store.locked().state.clone();
            let mut ext = EXT.locked();
            let changed = self.has_changes(&state, &ext);
            ext.profile.clear();
            ext.stack.clear();
            changed
        };
        self.rules_unhost(true);
        self.ui(|ui| ui.set_profiles_page("".into()));
        if changed {
            self.reapply();
        }
    }

    /// `_handleApplyNow`.
    fn apply_extend(self: &Arc<Self>) {
        {
            let mut ext = EXT.locked();
            if ext.applying {
                return;
            }
            ext.applying = true;
        }
        self.publish_ext();
        self.spawn(|app| {
            let started = Instant::now();
            let res = app.apply_active();
            if let Some(rest) = MIN_APPLYING.checked_sub(started.elapsed()) {
                std::thread::sleep(rest);
            }
            {
                let state = app.store.locked().state.clone();
                let mut ext = EXT.locked();
                ext.applying = false;
                if res.is_ok() {
                    ext.applied = extend::inputs(&state, &ext.profile);
                }
            }
            match res {
                Ok(()) => app.toast("已应用"),
                Err(e) => app.toast(e),
            }
            app.publish_ext();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::custom_profile::ProfileRule;

    fn rule(action: &str, target: &str, custom_exit: bool) -> ProfileRule {
        ProfileRule {
            id: 7,
            action: action.into(),
            content: "example.com".into(),
            target: target.into(),
            custom_exit,
            ..Default::default()
        }
    }

    #[test]
    fn added_rules_mark_what_is_not_a_built_in_target() {
        let tones = |r: &ProfileRule| {
            let row = added_rule_row(r, false);
            (row.tone, row.invalid)
        };
        assert_eq!(tones(&rule("DOMAIN", "direct", false)), (1, false));
        assert_eq!(tones(&rule("DOMAIN", "REJECT-DROP", false)), (2, false));
        assert_eq!(tones(&rule("DOMAIN", "GLOBAL", false)), (3, false));
        assert_eq!(tones(&rule("DOMAIN", "落地", true)), (3, false));
        let group = rule("DOMAIN-SUFFIX", "节点选择", false);
        assert_eq!(tones(&group), (4, true));
        assert_eq!(added_rule_row(&group, true).name.as_str(), "DOMAIN-SUFFIX");
        assert_eq!(added_rule_issue(&group), "节点选择 是一个无效的策略");
        let sub = ProfileRule {
            sub_rule: "sub".into(),
            ..rule("SUB-RULE", "", false)
        };
        assert_eq!(tones(&sub), (4, true));
        assert_eq!(added_rule_issue(&sub), "sub 是一个无效的SUB_RULE");
    }
}
