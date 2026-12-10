//! The dashboard cards added to match FlClash's (FlClash: lib/views/dashboard): service status, connection
//! stats, the intranet IP card's LAN switch, the IP quality sheet and the card editor.

use crate::dash_table::{self, Feed};
use crate::dashboard;
use crate::drag;
use crate::panics::LockExt;
use crate::requests_app::set_rows;
use crate::settings_app::Effect;
use crate::streams_app::Stale;
use crate::{
    App, AppWindow, DashAdd, DashCell, DashCol, DashProfileDetail, DashRow, DashService, DashStats,
    DashStatus, MemoryDetail, MemoryRow, ProviderRow, ServiceManageRow,
};
use serde_json::{json, Value};
use slint::{ModelRc, VecModel};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// `_defaultTimeout`, which a service probe's call keeps.
const SERVICE_PROBE_GUARD: Duration = Duration::from_secs(180);

/// The newest `engine.state` faults: their count and the sheet's text.
static FAULTS: Mutex<(i32, String)> = Mutex::new((0, String::new()));

/// One service's last answer: the Core's status, delay, where it saw the request from and
/// the node it left through; `failed` when the call failed.
#[derive(Clone, Default)]
pub(crate) struct ServiceState {
    pub status: Option<String>,
    pub delay: i64,
    pub region: String,
    pub ip: String,
    pub node: String,
    pub failed: bool,
}

#[derive(Default)]
pub(crate) struct Services {
    pub checks: std::collections::HashMap<String, ServiceState>,
    /// `_inFlight`: the round of the check out for each service; only this dedupes.
    pub in_flight: std::collections::HashMap<String, u64>,
    /// `ProbePhase.probing`: what the card shows as loading, checks waiting included.
    pub loading: std::collections::HashSet<String>,
    /// `_due`: checks asked for while in the background, sent on return.
    pub due: std::collections::HashSet<String>,
    pub round: u64,
    /// `outboundIpProbeProvider` by node: where a service with no address of its own leaves.
    pub node_ips: std::collections::HashMap<String, (String, String)>,
    pub node_probing: std::collections::HashSet<String>,
}

use dashboard::service_shown as shown_count;

static MEMORY_SHOWN: AtomicBool = AtomicBool::new(false);
static MEMORY_BUSY: AtomicBool = AtomicBool::new(false);
static MEMORY_POLLED: Mutex<Option<Instant>> = Mutex::new(None);
/// Whether the dashboard holds the memory card: the Core's process is asked for its
/// figures only while the card (or its sheet) is there to show them.
pub(crate) static MEMORY_CARD: AtomicBool = AtomicBool::new(true);
/// Whether the last `proc.memory` came from this very process (`-Psplit-process=false`).
static CORE_IN_PROCESS: AtomicBool = AtomicBool::new(false);

/// What `proc.memory` says: the Core's process apart from this one, the same process, or no
/// answer (no Core's side, or a shell without the op).
enum CoreProcess {
    Apart(Option<dashboard::ProcessMemory>),
    Same,
}

fn core_process(bridge: Result<crate::bridge::Bridge, String>) -> CoreProcess {
    let answer = bridge.and_then(|b| b.shell("proc.memory", json!({}), Duration::from_secs(5)));
    match answer {
        Ok(a) if a.get("pid").and_then(Value::as_u64) == Some(u64::from(std::process::id())) => {
            CORE_IN_PROCESS.store(true, Ordering::SeqCst);
            CoreProcess::Same
        }
        Ok(a) => {
            CORE_IN_PROCESS.store(false, Ordering::SeqCst);
            let text = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            CoreProcess::Apart(dashboard::ProcessMemory::parse_whole(
                &text("status"),
                &text("rollup"),
            ))
        }
        // The last answer tells the build: one process stays on its own card.
        Err(_) if CORE_IN_PROCESS.load(Ordering::SeqCst) => CoreProcess::Same,
        Err(_) => CoreProcess::Apart(None),
    }
}

fn split_card(m: &dashboard::SplitMemory) -> crate::DashMemory {
    let total = crate::size(m.total());
    let (total_value, total_unit) = dashboard::split_unit(&total);
    crate::DashMemory {
        total: total.clone().into(),
        total_value: total_value.into(),
        total_unit: total_unit.into(),
        app: crate::size(m.ui_bytes()).into(),
        shared: false,
        core: match m.core {
            Some(_) => crate::size(m.core_bytes()),
            None => "未运行".to_string(),
        }
        .into(),
        core_shown: true,
        app_ratio: m.ui_ratio(),
        app_label: dashboard::UI_PART.into(),
        core_label: dashboard::CORE_PART.into(),
    }
}

fn split_detail(m: &dashboard::SplitMemory) -> MemoryDetail {
    let core_total = m.core_bytes();
    let rows: Vec<MemoryRow> = m
        .core
        .map(|c| c.figure_rows())
        .unwrap_or_default()
        .into_iter()
        .map(|(label, bytes)| MemoryRow {
            label: label.into(),
            value: crate::size(bytes).into(),
            ratio: if core_total > 0 {
                (bytes as f64 / core_total as f64).clamp(0.0, 1.0) as f32
            } else {
                0.0
            },
        })
        .collect();
    MemoryDetail {
        total: crate::size(m.total()).into(),
        app: crate::size(m.ui_bytes()).into(),
        shared: false,
        app_ratio: m.ui_ratio(),
        estimate: m.estimate_text().into(),
        app_row: "界面进程".into(),
        app_label: dashboard::UI_PART.into(),
        core_label: dashboard::CORE_PART.into(),
        core_shown: true,
        core_running: m.core.is_some(),
        core_total: crate::size(core_total).into(),
        core_rows: ModelRc::new(VecModel::from(rows)),
        ready: true,
    }
}

/// Whether the card splits the process by kind of memory: the Core shares the process and
/// reports nothing that is its own.
fn by_kind(
    snap: &dashboard::MemorySnapshot,
    process: Option<dashboard::ProcessMemory>,
) -> Option<dashboard::ProcessMemory> {
    process.filter(|p| snap.core_in_process && snap.core_total == 0 && p.rss > 0)
}

fn dash_memory(
    snap: &dashboard::MemorySnapshot,
    process: Option<dashboard::ProcessMemory>,
) -> crate::DashMemory {
    if let Some(p) = by_kind(snap, process) {
        let total = crate::size(p.rss);
        let (total_value, total_unit) = dashboard::split_unit(&total);
        return crate::DashMemory {
            total: total.clone().into(),
            total_value: total_value.into(),
            total_unit: total_unit.into(),
            app: crate::size(p.working()).into(),
            shared: true,
            core: crate::size(p.file).into(),
            core_shown: p.file > 0,
            app_ratio: (p.working() as f64 / p.rss as f64).clamp(0.0, 1.0) as f32,
            app_label: "应用与内核".into(),
            core_label: "代码与资源".into(),
        };
    }
    let (core_shown, app_ratio) = snap.summary_parts();
    let size = |bytes: i64| {
        if snap.total() > 0 {
            crate::size(bytes)
        } else {
            String::new()
        }
    };
    let total = size(snap.total());
    let (total_value, total_unit) = dashboard::split_unit(&total);
    crate::DashMemory {
        total: total.into(),
        total_value: total_value.into(),
        total_unit: total_unit.into(),
        app: size(snap.app).into(),
        shared: snap.core_in_process,
        core: size(snap.core_total).into(),
        core_shown,
        app_ratio,
        app_label: if snap.core_in_process {
            "应用及共享"
        } else {
            "应用"
        }
        .into(),
        core_label: "内核".into(),
    }
}

fn memory_detail(
    snap: &dashboard::MemorySnapshot,
    process: Option<dashboard::ProcessMemory>,
) -> MemoryDetail {
    if let Some(p) = by_kind(snap, process) {
        let rows: Vec<MemoryRow> = p
            .rows()
            .into_iter()
            .map(|(label, bytes)| MemoryRow {
                label: label.into(),
                value: crate::size(bytes).into(),
                ratio: (bytes as f64 / p.rss as f64).clamp(0.0, 1.0) as f32,
            })
            .collect();
        return MemoryDetail {
            total: crate::size(p.rss).into(),
            app: crate::size(p.working()).into(),
            shared: true,
            app_ratio: (p.working() as f64 / p.rss as f64).clamp(0.0, 1.0) as f32,
            estimate: p.estimate_text().into(),
            app_row: "堆、栈与共享内存".into(),
            app_label: "应用与内核".into(),
            core_label: "按类型".into(),
            core_shown: true,
            core_running: true,
            core_total: crate::size(p.rss).into(),
            core_rows: ModelRc::new(VecModel::from(rows)),
            ready: true,
        };
    }
    let total = snap.total();
    let ratio = |bytes: i64| {
        if total > 0 {
            (bytes as f64 / total as f64) as f32
        } else {
            0.0
        }
    };
    let core_rows = snap.core_rows();
    let core_total = snap.core_total;
    let rows: Vec<MemoryRow> = core_rows
        .clone()
        .unwrap_or_default()
        .into_iter()
        .map(|(label, bytes)| MemoryRow {
            label: label.into(),
            value: crate::size(bytes).into(),
            ratio: if core_total > 0 {
                bytes as f32 / core_total as f32
            } else {
                0.0
            },
        })
        .collect();
    MemoryDetail {
        total: crate::size(total).into(),
        app: crate::size(snap.app).into(),
        shared: snap.core_in_process,
        app_ratio: ratio(snap.app),
        estimate: snap.estimate_text().into(),
        app_row: "常驻内存".into(),
        app_label: if snap.core_in_process {
            "应用及共享"
        } else {
            "应用"
        }
        .into(),
        core_label: "内核".into(),
        core_shown: core_rows.as_ref().is_none_or(|r| !r.is_empty()),
        core_running: core_rows.is_some(),
        core_total: crate::size(core_total).into(),
        core_rows: ModelRc::new(VecModel::from(rows)),
        ready: true,
    }
}

/// `ConnectionsTableCard`'s state: its feed, the header sort, the table's width, whether
/// the dashboard shows it, and a column drag's starting widths and overrides.
pub(crate) struct DashTable {
    pub feed: Feed,
    pub sort: Option<(String, bool)>,
    pub width: f32,
    pub shown: bool,
    pub resize: Option<(usize, Vec<f32>, BTreeMap<String, f32>)>,
    /// The widths while a drag moves, saved when it ends.
    pub live: Option<BTreeMap<String, f32>>,
}

impl Default for DashTable {
    fn default() -> Self {
        DashTable {
            feed: Feed::Connections,
            sort: None,
            width: 0.0,
            shown: false,
            resize: None,
            live: None,
        }
    }
}

impl App {
    pub(crate) fn bind_dashboard(self: &Arc<Self>, ui: &AppWindow) {
        let a = self.clone();
        ui.on_provider_act(move |action, name| a.provider_act(&action, &name));
        let a = self.clone();
        ui.on_provider_editor_back(move |text| a.provider_editor_back(text.into()));
        let a = self.clone();
        ui.on_dash_move(move |from, to| a.move_dashboard(from as usize, to as usize));
        let a = self.clone();
        ui.on_dash_table_select(move |feed| {
            {
                let mut t = a.dash_table.locked();
                let feed = Feed::from_index(feed);
                if t.feed == feed {
                    return;
                }
                t.feed = feed;
                t.sort = None;
            }
            a.publish_table();
        });
        let a = self.clone();
        ui.on_dash_table_sort(move |id| {
            {
                let mut t = a.dash_table.locked();
                let cols = dash_table::columns(t.feed, t.width);
                if let Some(col) = cols.iter().find(|c| c.id == id.as_str()) {
                    t.sort = dash_table::next_sort(t.sort.take(), col);
                }
            }
            a.publish_table();
        });
        let a = self.clone();
        ui.on_dash_table_width(move |w| {
            a.dash_table.locked().width = w;
            a.publish_table();
        });
        let a = self.clone();
        ui.on_dash_table_resize_start(move |boundary| {
            let base = a.table_overrides();
            let mut t = a.dash_table.locked();
            let cols = dash_table::columns(t.feed, t.width);
            let widths = dash_table::widths(&cols, t.width, &base);
            t.resize = Some((boundary.max(0) as usize, widths, base));
        });
        let a = self.clone();
        ui.on_dash_table_resize(move |delta| {
            {
                let mut t = a.dash_table.locked();
                let cols = dash_table::columns(t.feed, t.width);
                let Some((b, widths, base)) = &t.resize else {
                    return;
                };
                t.live = Some(dash_table::resized(&cols, widths, base, *b, delta));
            }
            a.publish_table();
        });
        let a = self.clone();
        ui.on_dash_table_resize_end(move || {
            let (feed, live) = {
                let mut t = a.dash_table.locked();
                t.resize = None;
                (t.feed, t.live.take())
            };
            if let Some(live) = live {
                a.save_table_widths(feed, live);
            }
        });
        let a = self.clone();
        ui.on_dash_table_reset(move || {
            let feed = {
                let mut t = a.dash_table.locked();
                t.resize = None;
                t.live = None;
                t.feed
            };
            a.save_table_widths(feed, BTreeMap::new());
            a.publish_table();
        });
        let a = self.clone();
        ui.on_dash_table_shown(move |shown| {
            a.dash_table.locked().shown = shown;
            a.publish_table();
        });
        let a = self.clone();
        ui.on_open_service_ip(move |ip, region| a.open_service_ip(ip.into(), region.into()));
        let a = self.clone();
        ui.on_requery_ip_quality(move || a.requery_ip_quality());
        let a = self.clone();
        ui.on_dash_card_height(move |i, h| {
            let Ok(i) = usize::try_from(i) else { return };
            let mut heights = a.dash_heights.locked();
            if heights.len() <= i {
                heights.resize(i + 1, 0.0);
            }
            heights[i] = h;
        });
        let a = self.clone();
        ui.on_dash_drag_target(move |from, shift, gap, count| {
            let heights = a.dash_column(count);
            drag::target(&heights, gap, from.max(0) as usize, shift) as i32
        });
        let a = self.clone();
        ui.on_dash_drag_offset(move |from, to, i, gap| {
            let heights = a.dash_heights.locked();
            drag::offset(
                &heights,
                gap,
                from.max(0) as usize,
                to.max(0) as usize,
                i.max(0) as usize,
            )
        });
        let a = self.clone();
        ui.on_dash_probe_services(move || a.probe_shown(false));
        let a = self.clone();
        ui.on_dash_check_service(move |id| {
            let names: Vec<String> = if id.is_empty() {
                a.enabled_services()
                    .iter()
                    .map(|(i, _)| i.to_string())
                    .collect()
            } else {
                vec![id.to_string()]
            };
            a.check_services(names, false);
        });
        let a = self.clone();
        ui.on_dash_service_move(move |from, to| {
            let order: Vec<String> = a
                .ordered_services()
                .iter()
                .map(|(i, _)| i.to_string())
                .collect();
            a.update_settings(Effect::None, move |s| {
                let mut order = order;
                crate::reorder::move_item(&mut order, from as usize, to as usize);
                s.service_order = order;
            });
            a.publish_services();
            a.probe_shown(false);
        });
        let a = self.clone();
        ui.on_dash_service_toggle(move |id, on| {
            let id = id.to_string();
            a.update_settings(Effect::None, move |s| {
                s.disabled_services.retain(|d| *d != id);
                if !on {
                    s.disabled_services.push(id);
                }
            });
            a.publish_services();
            a.probe_shown(false);
        });
        let a = self.clone();
        ui.on_dash_set_lan(move |on| {
            a.update_general(Effect::Patch, |g| g.allow_lan = on);
            a.publish_dash_flags();
        });
        let a = self.clone();
        ui.on_dash_set_vpn(move |on| {
            a.update_settings(Effect::None, |s| s.network.vpn = on);
            a.publish_dash_flags();
        });
        let a = self.clone();
        ui.on_dash_set_hide_ip(move |on| {
            a.update_settings(Effect::None, |s| s.hide_ip = on);
            a.publish_dash_flags();
        });
        let a = self.clone();
        ui.on_release_memory(move || a.release_memory());
        let a = self.clone();
        ui.on_open_memory(move || a.publish_memory());
        let a = self.clone();
        ui.on_memory_shown(move |shown| a.memory_shown(shown));
        let a = self.clone();
        ui.on_open_profile_detail(move || {
            let custom = a
                .store
                .locked()
                .active()
                .filter(|p| p.is_custom())
                .map(|p| p.id.clone());
            match custom {
                Some(id) => a.open_custom(id, false),
                None => {
                    a.ui(|ui| ui.set_profile_sheet_open(true));
                    a.load_profile_detail();
                }
            }
        });
        self.publish_dash_flags();
        self.publish_services();
    }

    /// `watchEngineStatus`: the services that did not start, for the bar's badge.
    pub(crate) fn watch_engine(
        self: &Arc<Self>,
        bridge: &crate::bridge::Bridge,
    ) -> Result<crate::bridge::WatchId, String> {
        let weak = Arc::downgrade(self);
        bridge.watch(
            "engine.state",
            json!({}),
            Box::new(move |status| {
                let Some(app) = weak.upgrade() else { return };
                let faults = dashboard::service_faults(&status);
                *FAULTS.locked() = (faults.len() as i32, faults.join("\n\n"));
                if !app.defer_while_away(Stale::Faults) {
                    app.publish_faults();
                }
            }),
        )
    }

    pub(crate) fn publish_faults(&self) {
        let (count, text) = FAULTS.locked().clone();
        self.ui(move |ui| {
            ui.set_dash_fault_count(count);
            ui.set_dash_faults_text(text.into());
        });
    }

    /// `MemorySnapshot.resolve` on Android: the Core shares the process, so the process
    /// RSS is the app and shared total.
    /// `MemoryInfo.poll`, and `MemoryDetailSheet.poll` while it shows.
    pub(crate) fn publish_memory(self: &Arc<Self>) {
        // Asked only while the window is in front with the card or its sheet to show it.
        if self.in_background.load(Ordering::SeqCst)
            || !(MEMORY_CARD.load(Ordering::SeqCst) || MEMORY_SHOWN.load(Ordering::SeqCst))
        {
            return;
        }
        {
            let mut last = MEMORY_POLLED.locked();
            if last.is_some_and(|t| t.elapsed() < Duration::from_secs(2))
                || MEMORY_BUSY.swap(true, Ordering::SeqCst)
            {
                return;
            }
            *last = Some(Instant::now());
        }
        self.spawn(|app| {
            // With the Core in `:core`, each process reads its own figures.
            if let CoreProcess::Apart(core) = core_process(app.bridge()) {
                MEMORY_BUSY.store(false, Ordering::SeqCst);
                let Some(ui) = dashboard::ProcessMemory::read_whole() else {
                    return;
                };
                let split = dashboard::SplitMemory { ui, core };
                let card = split_card(&split);
                let detail = MEMORY_SHOWN.load(Ordering::SeqCst);
                app.ui(move |ui| {
                    ui.set_dash_mem(card);
                    if detail {
                        ui.set_mem_detail(split_detail(&split));
                    }
                });
                return;
            }
            let core = match app.bridge() {
                Err(_) => Some(None),
                Ok(b) => b
                    .call("core.stats", json!({}), Duration::from_secs(5))
                    .ok()
                    .map(|v| Some(dashboard::CoreMemory::parse(&v))),
            };
            MEMORY_BUSY.store(false, Ordering::SeqCst);
            let rss = dashboard::resident_memory().unwrap_or(0);
            let snap = dashboard::MemorySnapshot::resolve(rss, core.flatten(), true);
            let process = dashboard::ProcessMemory::read();
            let card = dash_memory(&snap, process);
            let detail = core
                .filter(|_| MEMORY_SHOWN.load(Ordering::SeqCst))
                .map(|_| snap);
            app.ui(move |ui| {
                ui.set_dash_mem(card);
                if let Some(snap) = detail {
                    ui.set_mem_detail(memory_detail(&snap, process));
                }
            });
        });
    }

    /// `serviceStartTime`: a UI joining a running VPN counts from the service's start.
    pub(crate) fn sync_run_time(self: &Arc<Self>) {
        self.spawn(|app| {
            let Ok(answer) = app
                .bridge()
                .and_then(|b| b.shell("vpn.runTime", json!({}), Duration::from_secs(10)))
            else {
                return;
            };
            let now = crate::requests_app::now_ms();
            let Some(at) = answer
                .get("startedAt")
                .and_then(Value::as_i64)
                .filter(|&ms| dashboard::run_elapsed(ms, now).is_some())
            else {
                return;
            };
            let mut started = app.started_at.locked();
            if started.is_some() {
                *started = Some(at);
            }
        });
    }

    fn memory_shown(self: &Arc<Self>, shown: bool) {
        MEMORY_SHOWN.store(shown, Ordering::SeqCst);
        if shown {
            MEMORY_POLLED.locked().take();
            self.publish_memory();
        }
    }

    /// `_handleRelease`: `core.releaseMemory`, then the banner with what was freed.
    fn release_memory(self: &Arc<Self>) {
        let app = self.clone();
        self.ui(|ui| ui.set_mem_releasing(true));
        std::thread::spawn(move || {
            // What the card shows: both processes when the Core runs apart, and this one's
            // heap goes back too, as only the Core's is released by the call.
            let shown = |app: &Arc<App>| match core_process(app.bridge()) {
                CoreProcess::Apart(core) => dashboard::ProcessMemory::read_whole()
                    .map(|ui| dashboard::SplitMemory { ui, core }.total())
                    .unwrap_or(0),
                CoreProcess::Same => dashboard::resident_memory().unwrap_or(0),
            };
            let before = shown(&app);
            let result = app
                .bridge()
                .and_then(|b| b.call("core.releaseMemory", json!({}), Duration::from_secs(10)));
            if !CORE_IN_PROCESS.load(Ordering::SeqCst) {
                crate::heap::purge();
            }
            std::thread::sleep(Duration::from_millis(500));
            let after = shown(&app);
            MEMORY_POLLED.locked().take();
            app.publish_memory();
            app.ui(|ui| ui.set_mem_releasing(false));
            match result {
                Ok(_) => app.toast(dashboard::released_text(before, after)),
                Err(e) => app.toast(format!("释放内存失败：{e}")),
            }
        });
    }

    /// `ProfileDetailSheet`: the current profile's counts from `profile.inspect` and its
    /// providers from `provider.list`.
    pub(crate) fn load_profile_detail(self: &Arc<Self>) {
        let (path, updated, script) = {
            let store = self.store.locked();
            match store.active() {
                Some(p) => (
                    Some(store.profile_path(&p.id)),
                    crate::dash_profile(p, false)
                        .updated
                        .trim_start_matches("更新于 ")
                        .to_string(),
                    dashboard::script_label(&store.state.settings.scripts, p.script_id.as_deref()),
                ),
                None => (None, String::new(), dashboard::script_label(&[], None)),
            }
        };
        let blank = DashProfileDetail {
            updated: updated.clone().into(),
            script: script.clone().into(),
            ..Default::default()
        };
        self.ui(move |ui| {
            ui.set_profile_detail(blank);
            ui.set_profile_providers(ModelRc::new(VecModel::<ProviderRow>::default()));
            ui.set_providers_error("".into());
        });
        let app = self.clone();
        std::thread::spawn(move || {
            type Read = (Arc<Value>, Result<Vec<Value>, String>);
            let read = || -> Result<Read, String> {
                let bridge = app.bridge()?;
                let path = path.ok_or_else(|| "配置不存在".to_string())?;
                let inspect = app.inspect_profile(&bridge, &path, Duration::from_secs(20))?;
                let providers = bridge
                    .call("provider.list", json!({}), Duration::from_secs(10))
                    .map(|r| {
                        r.get("providers")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default()
                    });
                Ok((inspect, providers))
            };
            // A failed read keeps the shared list as it was and says why.
            let counts = match read() {
                Ok((inspect, Ok(providers))) => {
                    app.set_ext_providers(&providers);
                    dashboard::profile_stats(&inspect, &providers).map(|n| n.to_string())
                }
                // The list failed, not the profile: its count is unknown, not zero.
                Ok((inspect, Err(e))) => {
                    app.providers_failed(&e);
                    let mut counts = dashboard::profile_stats(&inspect, &[]).map(|n| n.to_string());
                    counts[3] = "-".to_string();
                    counts
                }
                Err(e) => {
                    let text = format!("读取配置失败：{e}");
                    app.ui(move |ui| ui.set_providers_error(text.into()));
                    std::array::from_fn(|_| "-".to_string())
                }
            };
            app.ui(move |ui| {
                let [groups, proxies, rules, providers] = counts;
                ui.set_profile_detail(DashProfileDetail {
                    groups: groups.into(),
                    proxies: proxies.into(),
                    rules: rules.into(),
                    providers: providers.into(),
                    updated: updated.into(),
                    script: script.into(),
                });
            });
        });
    }

    /// `showIpQualitySheet` for a service's address: its region at once, then the lookup.
    fn open_service_ip(self: &Arc<Self>, ip: String, region: String) {
        let shown = ip.clone();
        self.ui(move |ui| {
            ui.set_ipq_ip(shown.clone().into());
            ui.set_ipq_other(DashStatus {
                ip: shown.into(),
                country: region.into(),
                probing: true,
                ..Default::default()
            });
            ui.set_ip_sheet_open(true);
        });
        self.lookup_sheet_quality(ip, false);
    }

    /// The sheet's ⟳: `ref.invalidate(ipQualityProvider(ip))` for the address it shows.
    fn requery_ip_quality(self: &Arc<Self>) {
        let a = self.clone();
        self.ui(move |ui| {
            let ipq_ip = ui.get_ipq_ip();
            if ipq_ip.is_empty() {
                let mut s = ui.get_dash_status();
                if s.ip.is_empty() || s.probing {
                    return;
                }
                s.probing = true;
                let ip = s.ip.to_string();
                ui.set_dash_status(s);
                a.lookup_dash_quality(ip);
            } else {
                let mut s = ui.get_ipq_other();
                if s.probing {
                    return;
                }
                s.probing = true;
                ui.set_ipq_other(s);
                a.lookup_sheet_quality(ipq_ip.to_string(), true);
            }
        });
    }

    fn lookup_sheet_quality(self: &Arc<Self>, ip: String, refresh: bool) {
        self.spawn(move |app| {
            let file = app.store.locked().dir.join(dashboard::QUALITY_FILE);
            let quality = dashboard::cached_quality(&ip, refresh, &file);
            app.ui(move |ui| {
                if ui.get_ipq_ip().as_str() != ip {
                    return;
                }
                let mut s = ui.get_ipq_other();
                crate::set_quality(&mut s, quality);
                ui.set_ipq_other(s);
            });
        });
    }

    /// The editor column's card heights, as many as it shows.
    fn dash_column(&self, count: i32) -> Vec<f32> {
        let mut heights = self.dash_heights.locked().clone();
        heights.resize(count.max(0) as usize, 0.0);
        heights
    }

    /// `_reorder` in the card editor.
    fn move_dashboard(self: &Arc<Self>, from: usize, to: usize) {
        {
            let mut store = self.store.locked();
            let mut list = dashboard::normalize(
                &store
                    .state
                    .settings
                    .dashboard
                    .clone()
                    .unwrap_or_else(dashboard::default_widgets),
            );
            let requests = store.state.settings.general.open_requests;
            dashboard::edit_shown(&mut list, requests, |list| {
                dashboard::reorder(list, from, to);
                true
            });
            store.state.settings.dashboard = Some(list);
            store.save();
        }
        self.publish_dashboard_widgets();
    }

    /// The cards the editor can add, each with its label and description.
    pub(crate) fn dash_addable(list: &[String], requests: bool) -> Vec<DashAdd> {
        dashboard::WIDGETS
            .iter()
            .filter(|w| !list.iter().any(|l| l == *w))
            .filter(|w| requests || **w != dashboard::REQUESTS_WIDGET)
            .map(|w| DashAdd {
                id: (*w).into(),
                label: dashboard::widget_label(w).into(),
                desc: dashboard::widget_description(w).into(),
            })
            .collect()
    }

    pub(crate) fn publish_dash_flags(self: &Arc<Self>) {
        let (lan, hide, port, vpn) = {
            let s = &self.store.locked().state.settings;
            (
                s.general.allow_lan,
                s.hide_ip,
                s.general.mixed_port,
                s.network.vpn,
            )
        };
        self.ui(move |ui| {
            ui.set_dash_allow_lan(lan);
            ui.set_dash_vpn_enabled(vpn);
            ui.set_dash_port(port.to_string().into());
            ui.set_dash_hide_ip(hide);
        });
    }

    fn ordered_services(&self) -> Vec<(&'static str, &'static str)> {
        let st = self.store.locked();
        dashboard::ordered_services(&st.state.settings.service_order)
    }

    fn enabled_services(&self) -> Vec<(&'static str, &'static str)> {
        let st = self.store.locked();
        let s = &st.state.settings;
        dashboard::enabled_services(&s.service_order, &s.disabled_services)
    }

    fn shown_services(&self) -> Vec<(&'static str, &'static str)> {
        let (wide, columns, _) = *self.dash_layout.locked();
        let mut v = self.enabled_services();
        v.truncate(shown_count(wide, columns));
        v
    }

    /// `ServiceStatus.probe`: the services the card shows, checked through the rules while
    /// running, directly otherwise; a check still out is overtaken.
    pub(crate) fn probe_services(self: &Arc<Self>) {
        self.probe_shown(true);
    }

    pub(crate) fn probe_shown(self: &Arc<Self>, supersede: bool) {
        if !self.dash_layout.locked().2 {
            return;
        }
        let names = self
            .shown_services()
            .iter()
            .map(|(i, _)| i.to_string())
            .collect();
        self.check_services(names, supersede);
    }

    /// The services shown, loading, out or waiting: everything a route move invalidates.
    pub(crate) fn watched_services(self: &Arc<Self>) -> Vec<String> {
        let mut names: Vec<String> = if self.dash_layout.locked().2 {
            self.shown_services()
                .iter()
                .map(|(i, _)| i.to_string())
                .collect()
        } else {
            Vec::new()
        };
        let s = self.services.locked();
        for n in s
            .loading
            .iter()
            .chain(s.in_flight.keys())
            .chain(s.due.iter())
        {
            if !names.contains(n) {
                names.push(n.clone());
            }
        }
        names
    }

    /// `_schedule`: checks the named services. Without `supersede` one already out is left
    /// to land; with it a new round is sent and the old answer is dropped.
    pub(crate) fn check_services(self: &Arc<Self>, names: Vec<String>, supersede: bool) {
        let background = self.in_background.load(Ordering::SeqCst);
        let sent: Vec<(String, u64)> = {
            let mut s = self.services.locked();
            let mut sent = Vec::new();
            for n in names {
                if !supersede && s.in_flight.contains_key(&n) {
                    continue;
                }
                s.loading.insert(n.clone());
                if background {
                    s.in_flight.remove(&n);
                    s.due.insert(n);
                    continue;
                }
                s.due.remove(&n);
                s.round += 1;
                let round = s.round;
                s.in_flight.insert(n.clone(), round);
                sent.push((n, round));
            }
            sent
        };
        self.publish_services();
        if sent.is_empty() {
            return;
        }
        let proxy =
            if self.run_state.locked().as_str() == "STARTED" && !crate::on_demand_app::parked() {
                ""
            } else {
                "DIRECT"
            };
        // `RoutedProbe`: one call per service, so a slow one holds back no other.
        for (name, round) in sent {
            self.spawn(move |app| {
                let result = app.bridge().and_then(|b| {
                    b.call(
                        "probe.services",
                        json!({"proxy": proxy, "names": [name], "timeout": 10_000}),
                        SERVICE_PROBE_GUARD,
                    )
                });
                app.take_service_answer(&name, round, result);
            });
        }
    }

    /// `_resume`: checks asked for in the background, failures waiting for their next
    /// attempt, and any loading entry nothing is left to settle.
    pub(crate) fn resume_services(self: &Arc<Self>, failing: &[String]) {
        let names: Vec<String> = {
            let mut s = self.services.locked();
            let mut names: Vec<String> = s.due.drain().collect();
            for n in failing.iter().chain(s.loading.iter()) {
                if !s.in_flight.contains_key(n) && !names.contains(n) {
                    names.push(n.clone());
                }
            }
            names
        };
        if !names.is_empty() {
            self.check_services(names, false);
        }
    }

    fn take_service_answer(
        self: &Arc<Self>,
        name: &str,
        round: u64,
        result: Result<Value, String>,
    ) {
        let app = self;
        {
            let mut s = app.services.locked();
            // An answer overtaken by a newer round lands nowhere.
            if s.in_flight.get(name) != Some(&round) {
                return;
            }
            s.in_flight.remove(name);
            s.loading.remove(name);
            let item = result.as_ref().ok().and_then(|r| {
                let items = r.get("items")?.as_array()?;
                items
                    .iter()
                    .find(|i| i.get("name").and_then(Value::as_str) == Some(name))
                    .or(items.first())
                    .cloned()
            });
            match item {
                Some(item) => {
                    let text = |k: &str| {
                        item.get(k)
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string()
                    };
                    let node = item
                        .get("chains")
                        .and_then(Value::as_array)
                        .and_then(|c| c.first())
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let status = text("status");
                    let failed = matches!(status.as_str(), "timeout" | "failed" | "");
                    let verdict =
                        app.route_answer(name, &item, "hits", failed, status == "timeout");
                    if !verdict.show {
                        s.loading.insert(name.to_string());
                    } else {
                        s.checks.insert(
                            name.to_string(),
                            ServiceState {
                                status: item.get("status").and_then(Value::as_str).map(Into::into),
                                delay: item.get("delay").and_then(Value::as_i64).unwrap_or(0),
                                region: text("region"),
                                ip: text("ip"),
                                node,
                                failed: false,
                            },
                        );
                    }
                }
                None => {
                    if !app
                        .route_answer(name, &Value::Null, "hits", true, false)
                        .show
                    {
                        s.loading.insert(name.to_string());
                    } else {
                        let e = s.checks.entry(name.to_string()).or_default();
                        e.failed = true;
                        e.status = None;
                    }
                }
            }
        }
        if app.defer_while_away(Stale::Services) {
            return;
        }
        app.publish_services();
        app.probe_node_ips();
    }

    /// `_NodeAddressWatch`: the exit address of each node a service named without an address.
    pub(crate) fn probe_node_ips(self: &Arc<Self>) {
        let nodes: Vec<String> = {
            let mut s = self.services.locked();
            let wanted: std::collections::BTreeSet<String> = s
                .checks
                .values()
                .filter(|c| c.ip.is_empty() && !c.node.is_empty())
                .map(|c| c.node.clone())
                .filter(|n| !s.node_probing.contains(n))
                .collect();
            s.node_probing.extend(wanted.iter().cloned());
            wanted.into_iter().collect()
        };
        for node in nodes {
            self.spawn(move |app| {
                let found = app
                    .bridge()
                    .and_then(|b| {
                        b.call(
                            "probe.outboundIp",
                            json!({"proxy": node, "urls": dashboard::IP_SOURCES, "timeout": 6000}),
                            Duration::from_secs(12),
                        )
                    })
                    .ok()
                    .and_then(|r| {
                        let url = r.get("url").and_then(Value::as_str).unwrap_or("");
                        let body = r.get("body").and_then(Value::as_str).unwrap_or("");
                        dashboard::parse_ip(url, body)
                    });
                {
                    let mut s = app.services.locked();
                    s.node_probing.remove(&node);
                    match found {
                        Some(ip) => {
                            s.node_ips.insert(node, ip);
                        }
                        None => {
                            s.node_ips.remove(&node);
                        }
                    }
                }
                app.publish_services();
            });
        }
    }

    pub(crate) fn publish_services(self: &Arc<Self>) {
        if self.defer_while_away(Stale::Services) {
            return;
        }
        let (wide, columns, _) = *self.dash_layout.locked();
        let shown = shown_count(wide, columns);
        let ordered = self.ordered_services();
        let enabled = self.enabled_services();
        let (cells, rows, verdict, checking) = {
            let s = self.services.locked();
            let cell = |id: &str, label: &str| {
                let mut c = s.checks.get(id).cloned().unwrap_or_default();
                if c.ip.is_empty() {
                    if let Some((ip, cc)) = s.node_ips.get(&c.node) {
                        c.ip = ip.clone();
                        if !cc.is_empty() {
                            c.region = cc.clone();
                        }
                    }
                }
                let probing = s.loading.contains(id);
                let (text, tone) =
                    dashboard::service_status(c.status.as_deref(), c.delay, probing, c.failed);
                DashService {
                    id: id.into(),
                    label: label.into(),
                    status: text.into(),
                    tone,
                    dot: dashboard::service_dot(c.status.as_deref(), c.failed),
                    place: dashboard::service_where(&c.region, &c.ip, &c.node).into(),
                    loading: probing,
                    ip: c.ip.clone().into(),
                    region: c.region.clone().into(),
                }
            };
            let cells: Vec<DashService> = enabled
                .iter()
                .take(shown)
                .map(|(i, l)| cell(i, l))
                .collect();
            let answers: Vec<(Option<String>, bool)> = enabled
                .iter()
                .take(shown)
                .map(|(i, _)| {
                    let c = s.checks.get(*i).cloned().unwrap_or_default();
                    (c.status, c.failed)
                })
                .collect();
            let rows: Vec<DashService> = enabled
                .iter()
                .map(|(i, l)| {
                    let mut r = cell(i, l);
                    if r.loading {
                        r.status = "加载中…".into();
                        r.tone = 0;
                    }
                    r
                })
                .collect();
            let checking = enabled.iter().any(|(i, _)| s.loading.contains(*i));
            (cells, rows, dashboard::service_verdict(&answers), checking)
        };
        let manage: Vec<ServiceManageRow> = ordered
            .iter()
            .map(|(id, label)| {
                let pos = enabled.iter().position(|(e, _)| e == id);
                ServiceManageRow {
                    id: (*id).into(),
                    label: (*label).into(),
                    enabled: pos.is_some(),
                    shown: pos.is_some_and(|p| p < shown),
                    locked: pos.is_some() && enabled.len() == 1,
                }
            })
            .collect();
        let problems = verdict.ends_with("项异常");
        self.ui(move |ui| {
            if let Some(m) = set_rows(ui.get_dash_services(), cells) {
                ui.set_dash_services(m);
            }
            if let Some(m) = set_rows(ui.get_dash_service_rows(), rows) {
                ui.set_dash_service_rows(m);
            }
            if let Some(m) = set_rows(ui.get_dash_service_manage(), manage) {
                ui.set_dash_service_manage(m);
            }
            ui.set_dash_services_checking(checking);
            ui.set_dash_service_verdict(verdict.into());
            ui.set_dash_service_warn(problems);
        });
    }

    /// The current feed's saved column widths.
    fn table_overrides(self: &Arc<Self>) -> BTreeMap<String, f32> {
        let feed = self.dash_table.locked().feed;
        let store = self.store.locked();
        let saved = &store.state.settings.table_column_widths;
        saved
            .get(dash_table::table_id(feed))
            .cloned()
            .unwrap_or_default()
    }

    /// `saveColumnWidths`: kept by table id, an empty set removed.
    fn save_table_widths(self: &Arc<Self>, feed: Feed, widths: BTreeMap<String, f32>) {
        self.update_settings(Effect::None, move |s| {
            let id = dash_table::table_id(feed).to_string();
            if widths.is_empty() {
                s.table_column_widths.remove(&id);
            } else {
                s.table_column_widths.insert(id, widths);
            }
        });
    }

    /// The table's columns and rows, while the dashboard shows it.
    pub(crate) fn publish_table(self: &Arc<Self>) {
        let (feed, sort, width, live) = {
            let t = self.dash_table.locked();
            if !t.shown {
                return;
            }
            (t.feed, t.sort.clone(), t.width, t.live.clone())
        };
        let overrides = live.unwrap_or_else(|| self.table_overrides());
        let now = crate::requests_app::now_ms();
        let offset = crate::requests_app::utc_offset(now);
        let cols = dash_table::columns(feed, width);
        let widths = dash_table::widths(&cols, width, &overrides);
        let (rows, counts, tcp, udp) = {
            let req = self.req.locked();
            let rows = dash_table::rows(
                feed,
                &req.conns,
                &req.dns,
                &cols,
                sort.as_ref(),
                now,
                offset,
            );
            let active: Vec<_> = req.conns.conns.values().filter(|c| c.is_active()).collect();
            let tcp = active
                .iter()
                .filter(|c| c.network.eq_ignore_ascii_case("tcp"))
                .count();
            let counts =
                [active.len(), req.conns.conns.len(), req.dns.queries.len()].map(dashboard::count);
            (rows, counts, tcp, active.len() - tcp)
        };
        let mut x = 0.0;
        let heads: Vec<DashCol> = cols
            .iter()
            .zip(widths)
            .map(|(c, w)| {
                let sort = match &sort {
                    Some((id, desc)) if id == c.id => 1 + *desc as i32,
                    _ => 0,
                };
                let col = DashCol {
                    id: c.id.into(),
                    label: c.label.into(),
                    x,
                    w,
                    end: c.end,
                    sort,
                };
                x += w;
                col
            })
            .collect();
        self.ui(move |ui| {
            if ui.get_tab() != 0 {
                return;
            }
            let rows: Vec<DashRow> = rows
                .into_iter()
                .map(|r| DashRow {
                    cells: ModelRc::new(VecModel::from(
                        r.into_iter()
                            .map(|c| DashCell {
                                text: c.text.into(),
                                tone: c.tone,
                                badge: c.badge.into(),
                            })
                            .collect::<Vec<_>>(),
                    )),
                })
                .collect();
            ui.set_dash_table_feed(match feed {
                Feed::Connections => 0,
                Feed::Requests => 1,
                Feed::Dns => 2,
            });
            ui.set_dash_table_counts(ModelRc::new(VecModel::from(
                counts.map(slint::SharedString::from).to_vec(),
            )));
            ui.set_dash_table_tcp(dashboard::count(tcp).into());
            ui.set_dash_table_udp(dashboard::count(udp).into());
            if let Some(m) = set_rows(ui.get_dash_table_cols(), heads) {
                ui.set_dash_table_cols(m);
            }
            if let Some(m) = set_rows(ui.get_dash_table_rows(), rows) {
                ui.set_dash_table_rows(m);
            }
        });
    }

    /// `ConnectionStatsCard`'s three counts.
    pub(crate) fn publish_stats(self: &Arc<Self>) {
        let stats = {
            let req = self.req.locked();
            DashStats {
                connections: dashboard::count(req.conns.active_count()).into(),
                requests: dashboard::count(req.conns.opened).into(),
                dns: dashboard::count(req.dns.seen).into(),
            }
        };
        self.ui(move |ui| ui.set_dash_stats(stats));
    }

    /// The window reports how the dashboard is laid out (wide, the service card's columns,
    /// whether it shows), so the card checks as many services as it shows.
    pub(crate) fn dash_layout_changed(self: &Arc<Self>, wide: bool, columns: i32, shown: bool) {
        let changed = {
            let mut l = self.dash_layout.locked();
            let changed = *l != (wide, columns, shown);
            *l = (wide, columns, shown);
            changed
        };
        if changed && shown && self.configured.load(Ordering::SeqCst) {
            self.publish_services();
            self.probe_shown(false);
        }
    }
}
