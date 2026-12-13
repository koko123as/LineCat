//! SeasonCat's Slint UI. It makes no JNI or Android calls of its own: everything Android
//! (VPN consent, the VPN service, the Core session) goes through the Kotlin shell's local
//! socket, see `bridge`.

pub mod access;
mod access_app;
pub use access_app::menu_items as access_menu_items;
pub mod app_icons;
pub mod backup;
mod backup_app;
pub use backup_app::sections as backup_app_sections;
pub mod boot_guard;
mod boot_guard_app;
pub mod bridge;
pub mod ca_trust;
mod ca_trust_app;
pub mod cidr;
mod dash_app;
pub mod dash_table;
pub mod dashboard;
pub mod dav_auth;
pub mod dns_queries;
pub mod drag;
pub mod edges;
pub mod editor;
mod editor_app;
pub mod editor_complete;
pub mod editor_history;
pub mod editor_schema;
pub mod ext_providers;
mod ext_providers_app;
pub mod extend;
mod extend_app;
pub mod flags;
pub mod flclash_config;
pub mod flclash_db;
pub use extend_app::{exit_section, global_view as extend_global_view, main_view as extend_view};
pub mod fonts;
pub mod heap;
pub mod http_body;
pub mod http_capture;
pub mod http_export;
mod http_export_app;
pub mod icon_picker;
pub mod icon_sets;
mod icon_sets_app;
pub use icon_sets_app::sections as icon_sets_sections;
pub mod items;
mod items_app;
pub mod kernel;
mod kernel_app;
pub mod keyed_rows;
pub mod leftovers;
pub mod live_app;
pub mod live_status;
pub mod logs;
mod logs_app;
pub mod net_images;
pub use items_app::sections as items_sections;
pub use logs_app::{log_heads, log_item};
pub mod on_demand;
mod on_demand_app;
pub mod override_yaml;
mod override_yaml_app;
pub mod overrides;
pub mod panics;
pub mod profile;
pub mod provider_paths;
pub mod proxies;
pub mod reorder;
pub mod requests;
mod route_app;
pub mod route_probe;
pub mod rules;
mod rules_app;
pub mod script;
mod script_app;
pub use rules_app::sections as rules_sections;
mod requests_app;
pub mod requests_view;
pub mod resources;
pub mod rule_sets;
mod rule_sets_app;
pub use rule_sets_app::sections as rule_sets_sections;
mod settings_app;
pub use settings_app::{page_meta, set_targets};
pub mod settings_view;
pub mod store;
mod streams_app;
pub mod tailscale;
mod tailscale_app;
pub mod theme;
mod theme_app;
pub mod tun_sniffer_ntp;
pub use theme_app::{apply as apply_theme, show_color_page};
pub mod colors;
pub mod core_caps;
mod core_feeds_app;
pub mod custom_import;
mod custom_import_app;
pub mod custom_profile;
mod custom_profile_app;
pub mod dialers;
mod profile_more_app;
pub mod state_sync;
pub use profile_more_app::view as profile_more_view;
pub mod profile_refs;
pub mod profile_rules;
mod profile_rules_app;
pub mod providers;
pub use profile_rules_app::{
    form_sections as rule_form_sections, preset_sections as rule_preset_sections, rule_rows,
    Draft as RuleDraft,
};
pub mod proxy_groups;
mod proxy_groups_app;
pub use proxy_groups_app::{
    form_sections as group_form_sections, group_rows, icon_view, member_items,
    member_picker_sections, show_icon_view, Draft as GroupDraft,
};
pub mod custom_proxies;
pub mod mitm;
mod mitm_app;
pub mod mitm_network;
pub use mitm_app::{
    hosts_sections as mitm_hosts_sections, lines_sections as mitm_lines_sections,
    module_sections as mitm_module_sections, modules_sections as mitm_modules_sections,
    options_sections as mitm_sections,
};
mod custom_proxies_app;
pub mod share_links;
mod share_links_app;
pub use custom_proxies_app::{
    editor_issue as custom_proxy_issue, editor_sections as custom_proxy_sections,
    list_sections as custom_proxies_sections,
};
pub mod hct;
pub mod link_receiver;
pub mod qr_decode;
pub mod qr_import;
mod qr_import_app;
pub mod update;
mod update_app;

mod activity;

slint::include_modules!();

use crate::panics::LockExt;
use crate::streams_app::Stale;
use bridge::Bridge;
use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use store::Store;

const CALL: Duration = Duration::from_secs(180);
const APPLY: Duration = Duration::from_secs(180);
const MIN_APPLY_DEBOUNCE: Duration = Duration::from_secs(2);
const MAX_APPLY_DEBOUNCE: Duration = Duration::from_secs(10);
/// `Debouncer`'s default, which `changeProxyDebounce` uses.
const SELECT_DEBOUNCE: Duration = Duration::from_millis(600);
const MODE_DEBOUNCE: Duration = Duration::from_millis(600);
/// `maxConcurrentDelayTests`.
const MAX_CONCURRENT_DELAY_TESTS: usize = 32;
const DELAY_TEST_GUARD: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Applies {
    Current,
    /// A provider the current custom profile names, whose path stays the same.
    Referenced,
}
// The proxies list's measures, as app.slint lays it out.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// NativeActivity starts a main per instance; a second one waits for the first UI to end.
#[cfg(target_os = "android")]
static UI_RUNNING: AtomicBool = AtomicBool::new(false);

/// What a UI that waited its turn dropped meanwhile, for the app log once a shell connects.
static TURN_WAIT: Mutex<Option<String>> = Mutex::new(None);

type UiJob = Box<dyn FnOnce(AppWindow) + Send>;

/// UI work held while a route moves (`motion-hold`) or a list scrolls (`scroll-hold`).
struct UiHold {
    since: Option<std::time::Instant>,
    scroll_since: Option<std::time::Instant>,
    jobs: Vec<(Option<&'static str>, UiJob)>,
    flushing: bool,
}

impl UiHold {
    fn held(&self) -> bool {
        self.since.is_some_and(|at| at.elapsed() < UI_HOLD_MAX)
            || self
                .scroll_since
                .is_some_and(|at| at.elapsed() < SCROLL_HOLD_MAX)
    }

    fn push(&mut self, key: Option<&'static str>, job: UiJob) {
        if key.is_some() {
            self.jobs.retain(|(k, _)| *k != key);
        }
        self.jobs.push((key, job));
    }
}

static UI_HOLD: Mutex<UiHold> = Mutex::new(UiHold {
    since: None,
    scroll_since: None,
    jobs: Vec::new(),
    flushing: false,
});
/// What a motion held runs a frame after it ends, so the frame it ends in is not also theirs.
const HOLD_FLUSH_DELAY: Duration = Duration::from_millis(16);
/// A hold lasts at most this, so a long drag or a lost `motion-hold(false)` stalls nothing.
const UI_HOLD_MAX: Duration = Duration::from_millis(800);
const SCROLL_HOLD_MAX: Duration = Duration::from_millis(500);

pub(crate) fn ui_held() -> bool {
    UI_HOLD.locked().held()
}

#[cfg(target_os = "android")]
struct UiTurn {
    waited: bool,
}

#[cfg(target_os = "android")]
impl Drop for UiTurn {
    fn drop(&mut self) {
        UI_RUNNING.store(false, Ordering::SeqCst);
    }
}

#[cfg(target_os = "android")]
fn take_ui_turn(app: &slint::android::AndroidApp) -> Option<UiTurn> {
    use slint::android::android_activity::{MainEvent, PollEvent};
    let start = std::time::Instant::now();
    let mut rounds = 0u32;
    let mut dropped = 0usize;
    let mut missed: Vec<&'static str> = Vec::new();
    while UI_RUNNING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        rounds += 1;
        let mut destroyed = false;
        app.poll_events(Some(Duration::from_millis(100)), |event| {
            let PollEvent::Main(event) = event else {
                return;
            };
            dropped += 1;
            let name = match event {
                MainEvent::Destroy => {
                    destroyed = true;
                    "Destroy"
                }
                MainEvent::InitWindow { .. } => "InitWindow",
                MainEvent::TerminateWindow { .. } => "TerminateWindow",
                MainEvent::Resume { .. } => "Resume",
                MainEvent::Pause => "Pause",
                MainEvent::GainedFocus => "GainedFocus",
                MainEvent::LostFocus => "LostFocus",
                _ => return,
            };
            if !missed.contains(&name) {
                missed.push(name);
            }
        });
        if destroyed {
            return None;
        }
    }
    let waited = rounds > 0;
    if waited {
        *TURN_WAIT.locked() = Some(format!(
            "UI waited {} ms for the previous one, dropped {dropped} events ({})",
            start.elapsed().as_millis(),
            missed.join(", ")
        ));
    }
    Some(UiTurn { waited })
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
fn android_main(app: slint::android::AndroidApp) {
    let Some(turn) = take_ui_turn(&app) else {
        return;
    };
    activity::attach(&app);
    let instance = app.clone();
    let files = app
        .internal_data_path()
        .unwrap_or_else(|| PathBuf::from("/data/data/season.us.ci.cat/files"));
    let crash = files.join("crash.txt");
    let hook_path = crash.clone();
    panics::set_crash_file(crash.clone());
    std::panic::set_hook(Box::new(move |info| {
        let bt = std::backtrace::Backtrace::force_capture();
        let _ = std::fs::write(&hook_path, format!("native panic: {info}\n{bt}"));
    }));
    let fail = |what: String| {
        let _ = std::fs::write(&crash, what);
    };
    if let Err(e) = slint::android::init(app) {
        fail(format!("slint init failed: {e:?}"));
        activity::detach(&instance);
        return;
    }
    if turn.waited {
        let _ = slint::invoke_from_event_loop(|| {
            activity::resurface();
        });
    }
    leftovers::remove_later(files.clone());
    // A panic on the UI thread ends the window with the hook's crash file left for the next
    // start, while the tunnel in this process keeps running.
    match std::panic::catch_unwind(|| run(files)) {
        Ok(Err(e)) => fail(format!("run failed: {e}")),
        Ok(Ok(())) | Err(_) => {}
    }
    activity::detach(&instance);
}

struct App {
    ui: slint::Weak<AppWindow>,
    home: PathBuf,
    store: Mutex<Store>,
    bridge: Mutex<Option<Bridge>>,
    /// The open connection while it is not set up, so a restart can drop it and retry.
    pending_bridge: Mutex<Option<Bridge>>,
    alive: AtomicBool,
    /// Wakes the auto update loop when the Core link comes up or the window goes away.
    nudge: (Mutex<()>, Condvar),
    configured: AtomicBool,
    /// Profile imports running; ⊕ spins while any is.
    imports: AtomicU64,
    last_apply: Mutex<Option<Value>>,
    /// `lastConfigMd5`: the digest of the config the Core holds, see `profile::config_digest`.
    applied_digest: Mutex<Option<String>>,
    last_push: Mutex<Duration>,
    applies: profile::ApplyTurns,
    force_apply: AtomicBool,
    run_state: Mutex<String>,
    groups: Mutex<Value>,
    parsed_groups: Mutex<Option<(BTreeMap<String, String>, Arc<proxies::Groups>)>>,
    /// Per group: the debounced pick's sequence, the selection to roll back to, and the
    /// group's `now`/`fixed` before the taps.
    picks: Mutex<HashMap<String, (u64, Option<String>, Option<(Value, Value)>)>>,
    delays: Mutex<HashMap<String, i32>>,
    sorted_delays: Mutex<HashMap<String, i32>>,
    testing_groups: Mutex<HashSet<String>>,
    /// Bumped by `cancelDelayTests`: a test from before writes nothing back.
    delay_epoch: AtomicU64,
    /// `_delayRunPool`: one `delay.run` at a time across every test.
    delay_runs: Mutex<()>,
    icons_scheduled: AtomicBool,
    proxy_query: Mutex<String>,
    traffic_up: Mutex<VecDeque<i64>>,
    traffic_down: Mutex<VecDeque<i64>>,
    peaks: Mutex<(i64, i64)>,
    /// When the running VPN started, in wall-clock milliseconds: a monotonic clock stops
    /// while the phone sleeps, which made 运行时间 fall behind.
    started_at: Mutex<Option<i64>>,
    ip_seq: AtomicU64,
    busy: Mutex<HashSet<String>>,
    /// Install-config urls waiting for their confirm.
    pending_links: Mutex<VecDeque<String>>,
    /// Confirms that came while an install-config confirm was showing.
    queued_confirms: Mutex<VecDeque<QueuedConfirm>>,
    /// Profiles asked to update while busy, with the url and age key asked for: they download
    /// once more when it ends if that source differs from the one fetched.
    rerun: Mutex<HashMap<String, (String, String)>>,
    pending_logs: Mutex<Vec<(logs::Record, LogItem)>>,
    logs: Mutex<logs_app::LogsState>,
    services: Mutex<dash_app::Services>,
    /// The dashboard as laid out: wide, its columns, and whether it shows the service card.
    dash_layout: Mutex<(bool, i32, bool)>,
    /// The editor column's card heights, by index, for the drag.
    dash_heights: Mutex<Vec<f32>>,
    dash_table: Mutex<dash_app::DashTable>,
    live: Mutex<live_app::Live>,
    update: Mutex<update_app::Download>,
    logs_scheduled: AtomicBool,
    toast_seq: AtomicU64,
    last_id: Mutex<u64>,
    pending_key: Mutex<Option<PendingKey>>,
    sort_order: Mutex<Vec<String>>,
    req: Mutex<requests_view::ReqState>,
    http_reading: AtomicBool,
    core_home: Mutex<PathBuf>,
    /// Geo files being fetched, by `GeoResource` name, and those a tap asked for.
    geo_busy: Mutex<HashSet<String>>,
    geo_manual: Mutex<HashSet<String>>,
    edges: Mutex<Option<edges::Insets>>,
    /// The installed version (`versionName`), from the shell.
    app_version: Mutex<String>,
    /// The about page's logo taps: how many, and when the last was.
    logo_taps: Mutex<(u32, Option<std::time::Instant>)>,
    /// Auto run and the update check go once per process, not on every reconnect.
    started_once: AtomicBool,
    /// `resumeOnRestart`: the cat tapped while the Core was down starts the VPN once it is back.
    resume_on_restart: AtomicBool,
    vpn_starting: AtomicBool,
    start_cancels: AtomicU64,
    vpn_start_sent: AtomicBool,
    /// Counts STOPPED run states, so a start answered after its run already stopped is
    /// not kept as running.
    vpn_stops: AtomicU64,
    boot: Mutex<boot_guard::Decision>,
    boot_pending: Mutex<Option<(Option<boot_guard::Record>, i64)>>,
    /// The connection whose setup failed, kept for the start failure page's copy and exit.
    init_bridge: Mutex<Option<Bridge>>,
    /// The page streams open now, and whether the app is in the background without them.
    streams: Mutex<Vec<bridge::WatchId>>,
    in_background: AtomicBool,
    inspected: Mutex<Option<(heap::InspectKey, Arc<Value>)>>,
    /// The traffic stream among them, and when it last sent or was opened.
    traffic_watch: Mutex<Option<bridge::WatchId>>,
    log_watch: Mutex<Option<bridge::WatchId>>,
    /// `connection.watch` and `dns.watch` for the requests page, open while 请求捕获 is on.
    request_watch: Mutex<Vec<bridge::WatchId>>,
    /// `_feeds['counters']`, open while a page shows connection traffic.
    counters_watch: Mutex<Option<bridge::WatchId>>,
    counters_wanted: AtomicBool,
    events_watch: Mutex<Option<bridge::WatchId>>,
    routes: Mutex<route_app::RouteProbes>,
    traffic_at: Mutex<Option<std::time::Instant>>,
    ages_minute: AtomicU64,
    debounces: Mutex<HashMap<&'static str, core_feeds_app::Debounce>>,
    groups_flush: AtomicBool,
    state_sync: Mutex<state_sync::StateSync>,
    /// `runningVpnOptionsProvider`'s effective options, and the last ones seen.
    running_vpn: Mutex<Option<Value>>,
    shown_vpn: Mutex<Option<Value>>,
    /// The last state `vpn.sync` delivered on this bridge, so an unchanged one is not resent.
    synced_state: Mutex<Option<Value>>,
    toast_action: Mutex<Option<(u64, &'static str)>>,
    toast_link: Mutex<String>,
    toasts: Mutex<Toasts>,
    throttled: Mutex<HashMap<&'static str, std::time::Instant>>,
}

/// An outbound IP probe is owed: skipped in the background or failed.
static IP_RETRY: AtomicBool = AtomicBool::new(false);

/// Why a profile file could not be taken in.
enum Ingest {
    /// age-encrypted and no key given (`AgeSecretKeyRequiredException`).
    NeedKey,
    Failed(String),
}

impl Ingest {
    fn text(self) -> String {
        match self {
            Ingest::NeedKey => "该配置已用 age 加密，需要 age 私钥才能解密".into(),
            Ingest::Failed(e) => e,
        }
    }
}

/// What to retry once the age key dialog is answered.
enum PendingKey {
    Link { label: String, url: String },
    File { id: String, name: String },
    CustomImport { profile_id: String },
}

/// The edit page's fields.
#[derive(Clone)]
struct EditForm {
    id: String,
    is_url: bool,
    name: String,
    url: String,
    age: String,
    auto: bool,
    interval: String,
    file_changed: bool,
}

struct QueuedConfirm {
    title: SharedString,
    text: SharedString,
    action: SharedString,
    arg: SharedString,
    labels: (SharedString, SharedString, bool),
}

/// `labels` are the yes and no texts, empty for the action's own, and the danger look.
fn open_confirm(
    ui: &AppWindow,
    title: SharedString,
    text: SharedString,
    action: SharedString,
    arg: SharedString,
    (yes, no, danger): (SharedString, SharedString, bool),
) {
    ui.set_confirm_yes(yes);
    ui.set_confirm_no(no);
    ui.set_confirm_danger(danger);
    ui.set_confirm_title(title);
    ui.set_confirm_text(text);
    ui.set_confirm_action(action);
    ui.set_confirm_arg(arg);
    ui.set_confirm_open(true);
}

fn edit_form(ui: &AppWindow) -> EditForm {
    EditForm {
        id: ui.get_edit_id().into(),
        is_url: ui.get_edit_is_url(),
        name: ui.get_edit_name().into(),
        url: ui.get_edit_url().into(),
        age: ui.get_edit_age().into(),
        auto: ui.get_edit_auto(),
        interval: ui.get_edit_interval().into(),
        file_changed: ui.get_edit_file_changed(),
    }
}

/// `ProfilesCard`: the name, the days left or the source, when it was updated and the
/// usage meter.
fn dash_profile(p: &store::Profile, busy: bool) -> DashProfile {
    let sub = if p.is_url() { p.subscription } else { None };
    let expire = sub.filter(|s| s.expire > 0).map(|s| s.expire);
    let (end, warn) = match expire {
        Some(e) => {
            // `inDays`: whole days, so 7.5 days left reads 7 and is already near.
            let days = (e - now_secs() as i64).max(0) / 86_400;
            (format!("剩余 {days} 天"), days <= 7)
        }
        None => (
            (if p.is_url() {
                "远程"
            } else if p.is_custom() {
                "自定义"
            } else {
                "本地"
            })
            .to_string(),
            false,
        ),
    };
    let usage = sub.and_then(|s| dashboard::usage(s.upload + s.download, s.total));
    let (percent, used, ratio) = usage.clone().unwrap_or_default();
    DashProfile {
        id: p.id.as_str().into(),
        name: p.label().into(),
        end: end.into(),
        warn,
        updated: if p.updated == 0 {
            SharedString::new()
        } else {
            format!("更新于 {}", ago_short(p.updated)).into()
        },
        usage: usage.is_some(),
        percent: percent.into(),
        used: used.into(),
        ratio,
        syncable: p.is_url(),
        busy,
    }
}

/// `_ProfileFileItem`'s subtitle and size: when the file changed, and how big it is.
/// The profile file's last update and its size, as `_ProfileFileItem` shows them.
fn file_info(path: &std::path::Path) -> (String, String) {
    match std::fs::metadata(path) {
        Ok(m) => {
            let when = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| ago_short(d.as_secs()))
                .unwrap_or_else(|| "未知".into());
            (when, size(m.len() as i64))
        }
        Err(_) => ("未知".into(), String::new()),
    }
}

/// What `lookupIpQuality` found onto the card's or the sheet's status; a failed lookup keeps
/// 类型未知 on the card and each source's failure for the sheet.
fn set_quality(
    s: &mut DashStatus,
    quality: Result<dashboard::Quality, dashboard::QualityFailures>,
) {
    s.probing = false;
    match quality {
        Ok(q) => {
            s.org = q.org.into();
            s.kind = q.kind.into();
            s.quality = q.level;
            s.asn = q.asn.map(|n| format!("AS{n}")).unwrap_or_default().into();
            s.source = q.source.into();
            let flags: Vec<SharedString> = q.flags.into_iter().map(Into::into).collect();
            s.flags = ModelRc::new(VecModel::from(flags));
            s.lookup_failed = false;
            s.failures = ModelRc::default();
        }
        Err(failures) => {
            s.org = Default::default();
            s.kind = "类型未知".into();
            s.quality = 0;
            s.asn = Default::default();
            s.source = Default::default();
            s.flags = ModelRc::default();
            s.lookup_failed = true;
            let rows: Vec<IpSourceFailure> = failures
                .into_iter()
                .map(|(source, status)| IpSourceFailure {
                    source: source.into(),
                    status: status.label().into(),
                })
                .collect();
            s.failures = ModelRc::new(VecModel::from(rows));
        }
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// The clock reading, or one past the last id when the clock did not move on or went back,
/// so no two ids repeat.
fn next_id(last: &mut u64, now: u64) -> u64 {
    *last = (*last + 1).max(now);
    *last
}

/// A new id for a list entry (rule, group, proxy, icon set, module): microseconds, unique
/// across the process.
pub(crate) fn new_id() -> u64 {
    static LAST: Mutex<u64> = Mutex::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or(0);
    next_id(&mut LAST.locked(), now)
}

/// Local wall-clock time of a unix millisecond stamp, through libc so the device's zone applies.
/// `DateTime.showFull`: "2026-11-25 17:30:00" in local time.
fn full_time(ms: i64) -> String {
    let secs = (ms / 1000) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&secs, &mut tm) }.is_null() {
        return String::new();
    }
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

/// `LastUpdateTimeText` (compact): empty when never updated.
fn ago(secs: u64) -> String {
    if secs == 0 {
        return String::new();
    }
    ago_short(secs)
}

/// `getLastUpdateTimeDesc`: 刚刚, N 分钟前, N 小时前, N 天前, N 个月前, N 年前.
fn ago_short(secs: u64) -> String {
    let d = now_secs().saturating_sub(secs);
    match d {
        0..=59 => "刚刚".into(),
        60..=3599 => format!("{} 分钟前", d / 60),
        3600..=86_399 => format!("{} 小时前", d / 3600),
        86_400..=2_591_999 => format!("{} 天前", d / 86_400),
        2_592_000..=31_535_999 => format!("{} 个月前", d / 2_592_000),
        _ => format!("{} 年前", d / 31_536_000),
    }
}

/// `DateTime.show`: the local date, yyyy-MM-dd.
fn date(secs: i64) -> String {
    let t = secs as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return String::new();
    }
    format!(
        "{:04}-{:02}-{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday
    )
}

pub fn speed(bytes: i64) -> String {
    format!("{}/s", size(bytes))
}

/// `TrafficShow` (`NumExt.traffic`): B to TB, one decimal with trailing zeros dropped. The
/// space between figure and unit is LineCat's, which `dashboard::split_unit` parts them by.
pub fn size(bytes: i64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes.max(0) as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let fixed = format!("{value:.1}");
    let fixed = fixed.trim_end_matches('0').trim_end_matches('.');
    format!("{fixed} {}", UNITS[unit])
}

/// `ServiceStartFailure.label`, by the code the service stopped with.
fn start_failure_text(code: Option<&str>) -> &'static str {
    match code {
        Some("vpn_permission") => {
            "未获得 VPN 权限，VPN 没有启动。其他应用设为始终开启的 VPN 时也会如此。"
        }
        _ => "VPN 服务无法启动。",
    }
}

const TOAST_HOLD: Duration = Duration::from_millis(1200);
const TOAST_ACTION_MIN: Duration = Duration::from_secs(6);

/// `BannerLevel`: how long a toast stays, and an error goes first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ToastLevel {
    Info,
    Success,
    Warning,
    Error,
}

impl ToastLevel {
    fn shown_for(self, acts: bool) -> Duration {
        let shown = match self {
            ToastLevel::Info | ToastLevel::Success => Duration::from_secs(3),
            ToastLevel::Warning => Duration::from_secs(5),
            ToastLevel::Error => Duration::from_secs(6),
        };
        if acts {
            shown.max(TOAST_ACTION_MIN)
        } else {
            shown
        }
    }
}

struct Toast {
    text: String,
    level: ToastLevel,
    action: Option<&'static str>,
    link: String,
}

struct ShownToast {
    text: String,
    level: ToastLevel,
    action: Option<&'static str>,
    held: bool,
}

#[derive(Default)]
struct Toasts {
    shown: Option<ShownToast>,
    waiting: VecDeque<Toast>,
}

fn profile_ref(path: &std::path::Path) -> Value {
    json!({"path": path.to_string_lossy()})
}

impl App {
    fn ui(&self, f: impl FnOnce(AppWindow) + Send + 'static) {
        self.ui_job(None, Box::new(f));
    }

    /// `ui` for a job that publishes a whole state: held, it replaces the one with its key.
    fn ui_latest(&self, key: &'static str, f: impl FnOnce(AppWindow) + Send + 'static) {
        self.ui_job(Some(key), Box::new(f));
    }

    fn ui_job(&self, key: Option<&'static str>, f: UiJob) {
        let late = {
            let mut hold = UI_HOLD.locked();
            if hold.held() || hold.flushing {
                hold.push(key, f);
                return;
            }
            hold.since = None;
            hold.scroll_since = None;
            std::mem::take(&mut hold.jobs)
        };
        let _ = self.ui.upgrade_in_event_loop(move |ui| {
            for (_, job) in late {
                let _ = panics::catch(|| job(ui.clone_strong()));
            }
            let _ = panics::catch(|| f(ui));
        });
    }

    fn motion_hold(&self, ui: &AppWindow, scroll: bool, moving: bool) {
        {
            let mut hold = UI_HOLD.locked();
            let since = moving.then(std::time::Instant::now);
            if scroll {
                hold.scroll_since = since;
            } else {
                hold.since = since;
            }
            if hold.held() || hold.flushing || hold.jobs.is_empty() {
                return;
            }
            hold.flushing = true;
        }
        let weak = ui.as_weak();
        slint::Timer::single_shot(HOLD_FLUSH_DELAY, move || {
            let jobs = {
                let mut hold = UI_HOLD.locked();
                hold.flushing = false;
                if hold.held() {
                    return;
                }
                std::mem::take(&mut hold.jobs)
            };
            let Some(ui) = weak.upgrade() else { return };
            for (_, job) in jobs {
                let _ = panics::catch(|| job(ui.clone_strong()));
            }
        });
    }

    fn bridge(&self) -> Result<Bridge, String> {
        self.bridge
            .locked()
            .clone()
            .filter(|b| !b.is_closed())
            .ok_or_else(|| "未连接到内核".to_string())
    }

    /// Files, clipboard, links: with the Core down, a link that only reached the shell serves.
    fn shell_bridge(&self) -> Result<Bridge, String> {
        let open = |b: Option<Bridge>| b.filter(|b| !b.is_closed());
        self.bridge().or_else(|e| {
            open(self.pending_bridge.locked().clone())
                .or_else(|| open(self.init_bridge.locked().clone()))
                .ok_or(e)
        })
    }

    fn core_home_or_home(&self) -> PathBuf {
        let core_home = self.core_home.locked().clone();
        if core_home.as_os_str().is_empty() {
            self.home.clone()
        } else {
            core_home
        }
    }

    fn toast(self: &Arc<Self>, text: impl Into<String>) {
        self.show_toast(text.into(), ToastLevel::Info, None);
    }

    fn toast_error(self: &Arc<Self>, text: impl Into<String>) {
        self.show_toast(text.into(), ToastLevel::Error, None);
    }

    fn banner(self: &Arc<Self>, text: impl Into<String>, action: &'static str) {
        let level = match action {
            "restart-vpn" => ToastLevel::Warning,
            _ => ToastLevel::Info,
        };
        self.show_toast(text.into(), level, Some(action));
    }

    fn toast_dismissed(self: &Arc<Self>) {
        let seq = self.toast_seq.load(Ordering::SeqCst);
        let mut action = self.toast_action.locked();
        if matches!(*action, Some((at, _)) if at == seq) {
            *action = None;
        }
        drop(action);
        let app = self.clone();
        self.ui(move |ui| {
            if app.toast_seq.load(Ordering::SeqCst) == seq {
                app.next_toast(&ui);
            }
        });
    }

    fn toast_tapped(self: &Arc<Self>) {
        let seq = self.toast_seq.load(Ordering::SeqCst);
        let action = match self.toast_action.locked().take() {
            Some((at, action)) if at == seq => action,
            _ => return,
        };
        let app = self.clone();
        self.ui(move |ui| {
            if app.toast_seq.load(Ordering::SeqCst) == seq {
                app.next_toast(&ui);
            }
        });
        match action {
            "restart-vpn" => self.restart_vpn(),
            "open-link" => {
                let url = std::mem::take(&mut *self.toast_link.locked());
                self.spawn(move |app| {
                    if let Err(e) = app
                        .shell_bridge()
                        .and_then(|b| b.shell("url.open", json!({"url": url}), CALL))
                    {
                        app.toast_error(format!("打开链接失败：{e}"));
                    }
                });
            }
            _ => {}
        }
    }

    /// `BannerHost.show`: one at a time in turn, a repeat merged into the one shown or waiting.
    fn show_toast(self: &Arc<Self>, text: String, level: ToastLevel, action: Option<&'static str>) {
        let link = match action {
            Some("open-link") => self.toast_link.locked().clone(),
            _ => String::new(),
        };
        let toast = Toast {
            text,
            level,
            action,
            link,
        };
        let app = self.clone();
        self.ui(move |ui| {
            let mut t = app.toasts.locked();
            let (show, cut) = match &t.shown {
                None => (true, false),
                Some(s) => (
                    s.text == toast.text && s.level == toast.level && s.action == toast.action,
                    s.action.is_none() && s.held,
                ),
            };
            if show {
                drop(t);
                app.display_toast(&ui, toast);
                return;
            }
            if !t
                .waiting
                .iter()
                .any(|w| w.text == toast.text && w.level == toast.level)
            {
                t.waiting.push_back(toast);
            }
            drop(t);
            if cut {
                app.next_toast(&ui);
            }
        });
    }

    fn display_toast(self: &Arc<Self>, ui: &AppWindow, toast: Toast) {
        let seq = self.toast_seq.fetch_add(1, Ordering::SeqCst) + 1;
        *self.toast_action.locked() = toast.action.map(|a| (seq, a));
        if toast.action == Some("open-link") {
            *self.toast_link.locked() = toast.link;
        }
        let acts = toast.action.is_some();
        let shown = toast.level.shown_for(acts);
        self.toasts.locked().shown = Some(ShownToast {
            text: toast.text.clone(),
            level: toast.level,
            action: toast.action,
            held: false,
        });
        ui.set_toast_level(toast.level as i32);
        ui.set_toast(toast.text.into());
        for wait in [TOAST_HOLD, shown] {
            let app = self.clone();
            let weak = ui.as_weak();
            slint::Timer::single_shot(wait, move || {
                if app.toast_seq.load(Ordering::SeqCst) != seq {
                    return;
                }
                let Some(ui) = weak.upgrade() else {
                    app.toasts.locked().shown = None;
                    return;
                };
                let done = wait == shown || {
                    let mut t = app.toasts.locked();
                    if let Some(s) = t.shown.as_mut() {
                        s.held = true;
                    }
                    !acts && !t.waiting.is_empty()
                };
                if done {
                    app.next_toast(&ui);
                }
            });
        }
    }

    fn next_toast(self: &Arc<Self>, ui: &AppWindow) {
        let next = {
            let mut t = self.toasts.locked();
            let error = t.waiting.iter().position(|w| w.level == ToastLevel::Error);
            let next = t.waiting.remove(error.unwrap_or(0));
            if next.is_none() {
                t.shown = None;
            }
            next
        };
        match next {
            Some(toast) => self.display_toast(ui, toast),
            None => ui.set_toast("".into()),
        }
    }

    fn bind_app_icons(self: &Arc<Self>, ui: &AppWindow) {
        let icons = ui.global::<AppIcons>();
        let a = self.clone();
        icons.on_has(move |name, _| {
            let found = app_icons::cache().locked().lookup(&name).is_some();
            a.schedule_icons();
            found
        });
        let w = ui.as_weak();
        icons.on_icon(move |name, _| {
            let scale = w.upgrade().map_or(3.0, |ui| ui.window().scale_factor());
            app_icons::image(&name, (app_icons::DRAWN_SIDE * scale).ceil() as u32)
        });
    }

    /// Asks the shell for the icons the page wanted, a batch at a time, once the bindings
    /// that asked have all run.
    fn schedule_icons(self: &Arc<Self>) {
        if !app_icons::cache().locked().has_pending()
            || self.icons_scheduled.swap(true, Ordering::SeqCst)
        {
            return;
        }
        let a = self.clone();
        slint::Timer::single_shot(Duration::from_millis(80), move || {
            a.spawn(|app| app.fetch_icons());
        });
    }

    fn fetch_icons(self: &Arc<Self>) {
        let mut fetched = false;
        loop {
            let names = app_icons::cache().locked().take_pending(48);
            if names.is_empty() {
                break;
            }
            let Some(paths) = self
                .shell_bridge()
                .and_then(|b| {
                    b.shell(
                        "packages.icons",
                        json!({ "names": names }),
                        Duration::from_secs(30),
                    )
                })
                .ok()
                .and_then(|r| r.get("paths").cloned())
            else {
                break;
            };
            fetched = true;
            for name in names {
                let icon = paths
                    .get(&name)
                    .and_then(Value::as_str)
                    .filter(|p| !p.is_empty())
                    .and_then(|p| std::fs::read(p).ok())
                    .and_then(|bytes| app_icons::decode_png(&bytes));
                app_icons::cache().locked().put(name, icon);
            }
        }
        self.icons_scheduled.store(false, Ordering::SeqCst);
        if !fetched {
            return;
        }
        self.ui(|ui| {
            let icons = ui.global::<AppIcons>();
            icons.set_rev(icons.get_rev() + 1);
        });
    }

    fn spawn(self: &Arc<Self>, f: impl FnOnce(Arc<App>) + Send + 'static) {
        let app = self.clone();
        let _ = std::thread::Builder::new()
            .name("ui-task".into())
            .spawn(move || {
                if let Err(e) = panics::catch(|| f(app.clone())) {
                    app.toast_error(format!("操作失败: {e}"));
                }
            });
    }

    // ------------------------------------------------------------ connection

    fn connect_loop(self: Arc<Self>) {
        let name = bridge::socket_name(&self.home.to_string_lossy());
        while self.alive.load(Ordering::SeqCst) {
            match Bridge::connect(&name) {
                Ok(bridge) => {
                    if let Some(wait) = TURN_WAIT.locked().take() {
                        self.app_log("info", wait);
                    }
                    let first = !self.started_once.load(Ordering::SeqCst);
                    match self.setup(&bridge) {
                        Err(e) if self.bridge().is_err() => {
                            self.set_core(live_status::Core::Stopped, Some(e.clone()));
                            if first {
                                self.show_init_error(e, bridge.clone());
                            } else {
                                self.toast_error(format!("内核连接失败: {e}"));
                            }
                        }
                        Err(e) => self.toast_error(format!("内核连接失败: {e}")),
                        Ok(()) => self.hide_init_error(),
                    }
                    if self.bridge().is_ok() {
                        self.finish_boot();
                        if self.resume_on_restart.swap(false, Ordering::SeqCst) {
                            self.start_requested();
                        }
                    }
                    *self.pending_bridge.locked() = Some(bridge.clone());
                    while self.alive.load(Ordering::SeqCst)
                        && !bridge.wait_closed(Duration::from_secs(30))
                    {}
                    bridge.close();
                    self.pending_bridge.locked().take();
                    *self.bridge.locked() = None;
                    self.req.locked().conns.close_all(now_ms());
                    self.configured.store(false, Ordering::SeqCst);
                    self.set_run_state("OFFLINE");
                    self.set_core(live_status::Core::Stopped, None);
                }
                Err(_) => std::thread::sleep(Duration::from_millis(300)),
            }
        }
    }

    fn set_run_state(self: &Arc<Self>, service: &str) {
        let shown = self.shown_run_state(service);
        let state = shown.as_str();
        let previous = std::mem::replace(&mut *self.run_state.locked(), state.to_string());
        let s: SharedString = state.into();
        self.ui(move |ui| ui.set_run_state(s));
        self.sync_download_route();
        self.sync_tailnet();
        if previous == state {
            if service == "STARTED" {
                self.sync_suspend();
            }
            return;
        }
        match state {
            "STARTED" => {
                *self.started_at.locked() = Some(now_ms());
                // A VPN started without this UI (tile, shortcut, an earlier UI) runs these.
                let options = self.effective_vpn();
                let mut running = self.running_vpn.locked();
                if running.is_none() {
                    *running = Some(options);
                }
                drop(running);
                self.sync_run_time();
                self.sync_traffic_feed();
                self.probe_ip();
                self.probe_services();
            }
            "STOPPED" => {
                *self.started_at.locked() = None;
                self.vpn_stops.fetch_add(1, Ordering::SeqCst);
                *self.running_vpn.locked() = None;
                self.sync_traffic_feed();
                self.ui(|ui| ui.set_dash_run_time("00:00:00".into()));
                if dashboard::stop_resets_traffic(&previous) {
                    self.reset_traffic();
                }
                self.probe_ip();
                self.probe_services();
                self.purge_heap_soon();
            }
            _ => {}
        }
        if service == "STARTED" {
            self.sync_suspend();
        }
    }

    fn setup(self: &Arc<Self>, bridge: &Bridge) -> Result<(), String> {
        let app = Arc::downgrade(self);
        bridge.set_shell_listener(Box::new(move |event| {
            let Some(app) = app.upgrade() else { return };
            match event.get("ev").and_then(Value::as_str) {
                Some("state") => {
                    if let Some(s) = event.get("state").and_then(Value::as_str) {
                        app.set_run_state(s);
                    }
                }
                Some("insets") => app.set_edges(event),
                Some("link") => app.on_link(event["url"].as_str().unwrap_or_default()),
                Some("network") => app.on_network(
                    event["wifi"].as_bool() == Some(true),
                    event["vpn"].as_bool(),
                ),
                Some("packages") => app.packages_changed(),
                Some("trimMemory") => app.trim_memory(event["level"].as_i64().unwrap_or(0)),
                Some("battery") => app.battery_changed(event["ignored"].as_bool()),
                Some("resume") => {
                    if let Some(scale) = event.get("fontScale").and_then(Value::as_f64) {
                        app.set_system_font_scale(scale as f32);
                    }
                    app.on_foreground();
                    app.on_resume();
                    if app.started_at.locked().is_some() {
                        app.sync_run_time();
                    }
                    app.trust_resumed();
                }
                Some("pause") => app.on_pause(),
                Some("start") => app.start_requested(),
                Some("stopped") => app.service_stopped(event["failure"].as_str()),
                _ => {}
            }
        }));
        let resumes = streams_app::resumes();
        let hello = bridge.shell("hello", json!({}), Duration::from_secs(90))?;
        self.settle_boot(
            hello
                .get("lastExit")
                .and_then(boot_guard::ExitInfo::from_json),
        );
        self.kernel_check_disk();
        let home = hello
            .get("home")
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| self.home.to_string_lossy().into_owned());
        let sdk = hello.get("sdkInt").and_then(Value::as_i64);
        *self.core_home.locked() = PathBuf::from(&home);
        if let Some(edges) = hello.get("insets") {
            self.set_edges(edges.clone());
        }
        let seeds = hello.get("seeds").and_then(Value::as_array).and_then(|s| {
            let get = |i: usize| s.get(i).and_then(Value::as_u64).map(|v| v as u32);
            Some((get(0)?, get(1)?))
        });
        self.set_system_seeds(seeds);
        if let Some(scale) = hello.get("fontScale").and_then(Value::as_f64) {
            self.set_system_font_scale(scale as f32);
        }
        let tv = hello.get("isTelevision").and_then(Value::as_bool) == Some(true);
        let labels = json!({"start": "启动", "stop": "暂停", "toggle": "切换"});
        let _ = bridge.shell("shortcuts.init", labels, CALL);
        for link in hello["links"].as_array().into_iter().flatten() {
            self.on_link(link.as_str().unwrap_or_default());
        }
        self.ui(move |ui| ui.set_is_tv(tv));
        let names: Vec<String> = hello["deviceNames"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| n.as_str().map(String::from))
            .collect();
        tailscale::set_device_names(&names);
        let greeting = bridge.call(
            "core.hello",
            json!({"protocol": {"min": 1, "max": 1}, "client": {"name": "seasoncat-ui", "version": VERSION}}),
            CALL,
        )?;
        *self.synced_state.locked() = None;
        self.tailnet_link_changed();
        // A step that fails after this takes the link back, so the UI is never left half
        // connected: it reads as a failed connection, as one that failed before it does.
        struct Published<'a>(&'a App, bool);
        impl Drop for Published<'_> {
            fn drop(&mut self) {
                if !self.1 {
                    *self.0.bridge.locked() = None;
                }
            }
        }
        *self.bridge.locked() = Some(bridge.clone());
        let mut published = Published(self, false);
        self.nudge();
        self.set_core(live_status::Core::Running, None);
        let engine = greeting
            .pointer("/engine/state")
            .and_then(Value::as_str)
            .unwrap_or("created")
            .to_string();
        if engine == "created" || engine == "failed" {
            bridge.call("core.init", json!({"home": home, "sdkInt": sdk}), CALL)?;
        }
        Self::load_capabilities(bridge);
        if let Some(s) = hello.get("state").and_then(Value::as_str) {
            self.set_run_state(s);
        }
        self.probe_ip();
        self.sync_foreground(&hello);
        self.state_sync.locked().reset();
        {
            let mut req = self.req.locked();
            req.conns.start_over();
            req.dns.start_over();
        }
        self.open_streams(bridge)?;
        let quiet = vec![self.watch_engine(bridge)?, self.watch_proxies(bridge)?];
        self.keep_quiet(bridge, quiet);
        self.pause_if_away(&hello, resumes);
        if engine == "configured" || engine == "running" {
            self.configured.store(true, Ordering::SeqCst);
            if self.store.locked().active().is_some() {
                if let Err(e) = self.replay_active() {
                    self.toast(e);
                }
            } else {
                self.refresh_groups();
            }
        } else if self.store.locked().active().is_some()
            && !(self.boot_degraded() && !self.started_once.load(Ordering::SeqCst))
        {
            // A bad profile is the profile's fault: report it and finish connecting.
            if let Err(e) = self.apply_active() {
                self.toast(e);
            }
        }
        self.load_rules_soon();
        self.sync_shared_state_soon();
        self.on_connected(&hello);
        self.on_demand_connected(&hello);
        self.kernel_connected();
        self.recheck_trust();
        // Tile and shortcut starts come to this UI only from here on; before, they start natively.
        let _ = bridge.shell("ui.ready", json!({}), CALL);
        published.1 = true;
        Ok(())
    }

    /// `WindowEdges.kt`: the window's insets, scaled again whenever Slint resizes the window.
    fn set_edges(self: &Arc<Self>, edges: Value) {
        *self.edges.locked() = Some(edges::Insets::from_json(&edges));
        let floating = edges.get("floatingIme").and_then(Value::as_bool) == Some(true);
        let app = self.clone();
        self.ui(move |ui| {
            ui.set_floating_keyboard(floating);
            app.fit_edges(&ui);
        });
    }

    fn fit_edges(&self, ui: &AppWindow) {
        let Some(insets) = *self.edges.locked() else {
            return;
        };
        let pad = insets.scaled(ui.window().scale_factor());
        ui.set_inset_top(pad.top);
        ui.set_inset_bottom(pad.bottom);
        ui.set_inset_left(pad.left);
        ui.set_inset_right(pad.right);
        ui.set_ime_legacy(pad.legacy_ime);
        ui.set_ime_height(pad.ime);
        ui.set_insets_known(true);
    }

    // ------------------------------------------------------------ config

    /// The file and overlay `config.apply` and `profile.build` take for a profile. A custom
    /// profile's file is written first, from its groups' proxies.
    fn profile_params(&self, bridge: &Bridge, id: &str) -> Result<(PathBuf, Value), String> {
        let (path, settings, mut own, base, rule_sets, custom, added, targets) = {
            let store = self.store.locked();
            let Some(p) = store.state.profiles.iter().find(|p| p.id == id) else {
                return Err("添加一个配置文件后即可开始使用".into());
            };
            let own = custom_profile::own(&store.state, p);
            let custom = p.is_custom().then(|| p.clone());
            let rule_sets = custom_profile::rule_sets_used(&store.state, p);
            let base = p
                .is_custom()
                .then(|| custom_profile::base_file(&store.state.settings.custom_proxies, &own));
            (
                store.profile_path(id),
                store.state.settings.clone(),
                own,
                base,
                rule_sets,
                custom,
                extend::added_rules(&store.state, p),
                p.exit_targets.clone(),
            )
        };
        own.rule_providers = self.rule_providers(rule_sets);
        if let Some(p) = custom {
            let store = self.store.locked();
            own.proxy_providers = providers::injected(&store.state, &p, |id| {
                store.profile_path(id).to_string_lossy().into_owned()
            });
        }
        if let Some(base) = &base {
            std::fs::write(&path, serde_json::to_vec(base).unwrap_or_default())
                .map_err(|e| e.to_string())?;
        }
        let scripted = match base {
            Some(_) => None,
            None => self.scripted_profile(bridge, id, &path)?,
        };
        let path = scripted.as_ref().map_or(path, |(p, _)| p.clone());
        let inspect = self.inspect_profile(bridge, &path, CALL)?;
        let match_rules: Vec<String> = inspect
            .get("matchRules")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let policies: BTreeSet<String> = if settings.mitm.enable {
            self.module_exits().into_iter().map(|(e, _)| e).collect()
        } else {
            BTreeSet::new()
        };
        let named = added.iter().any(|r| r.custom_exit) || !policies.is_empty();
        let (names, fallback) = match (&base, &scripted) {
            (None, Some((_, config))) => (
                extend::config_outbounds(config).names(),
                extend::match_target(&script::match_lines(config)),
            ),
            (Some(b), _) => {
                let mut names = extend::config_outbounds(b).names();
                names.extend(
                    own.groups
                        .iter()
                        .filter_map(|g| g.get("name").and_then(Value::as_str).map(str::to_string)),
                );
                (names, extend::match_target(&own.rules))
            }
            (None, None) => (
                if named {
                    self.profile_outbounds(bridge, id, &path)
                        .map(|o| o.names())
                        .unwrap_or_default()
                } else {
                    BTreeSet::new()
                },
                extend::match_target(&match_rules),
            ),
        };
        // `_applyRulesAndGroups`: the tailnet's outbound is an exit while it is joined, and
        // a rule sending to it otherwise is dropped, since the Core would refuse it.
        let mut names = names;
        let mesh = settings.tailscale.enable;
        if mesh {
            names.insert(tailscale::OUTBOUND.to_string());
        }
        let added: Vec<_> = added
            .into_iter()
            .filter(|r| mesh || r.custom_exit || r.target != tailscale::OUTBOUND)
            .collect();
        let lines = extend::overlay_rules(&added, &targets, &names, fallback.as_deref());
        let mut config = inspect.get("config").cloned().unwrap_or(Value::Null);
        if let Ok(n) = id.parse::<i64>() {
            let moves = provider_paths::confine(&mut config, n);
            provider_paths::migrate(&self.core_home.locked().clone(), &moves);
        }
        let mut overlay = profile::overlay_for(
            &config,
            store::mode_name(settings.mode),
            &settings,
            &own,
            lines,
            &self.module_network(),
        );
        let read: HashSet<String> = self
            .enabled_module_reads()
            .into_iter()
            .map(|(m, _)| m.id)
            .collect();
        mitm::turn_off_unread(&mut overlay, &read);
        if !policies.is_empty() {
            if let Some(m) = overlay.get_mut("mitm").and_then(Value::as_object_mut) {
                m.insert(
                    "module-policy".into(),
                    extend::module_policy(&policies, &targets, &names, fallback.as_deref()),
                );
            }
        }
        Ok((path, overlay))
    }

    fn apply_active(self: &Arc<Self>) -> Result<(), String> {
        let ticket = self.applies.ticket();
        self.applies.run(ticket, || self.apply_profile(false))
    }

    fn apply_forced(self: &Arc<Self>) -> Result<(), String> {
        let ticket = self.applies.ticket();
        self.applies.run(ticket, || self.apply_profile(true))
    }

    fn replay_active(self: &Arc<Self>) -> Result<(), String> {
        *self.applied_digest.locked() = std::fs::read_to_string(self.applied_digest_path()).ok();
        self.apply_active()
    }

    pub(crate) fn apply_debounce(self: &Arc<Self>) {
        let wait = (*self.last_push.locked()).clamp(MIN_APPLY_DEBOUNCE, MAX_APPLY_DEBOUNCE);
        core_feeds_app::debounce(self, "apply-profile", wait, |app| {
            let applied = if app.force_apply.swap(false, Ordering::SeqCst) {
                app.apply_forced()
            } else {
                app.apply_active()
            };
            if let Err(e) = applied {
                app.toast(e);
            }
        });
    }

    /// `applyProfileDebounce(force: true)`: same paths, new content, which the digest misses.
    pub(crate) fn apply_debounce_forced(self: &Arc<Self>) {
        self.force_apply.store(true, Ordering::SeqCst);
        self.apply_debounce();
    }

    fn applied_digest_path(&self) -> PathBuf {
        self.store.locked().dir.join("applied.digest")
    }

    fn applied_digest(params: &Value) -> String {
        let path = params.pointer("/profile/path").and_then(Value::as_str);
        profile::config_digest(params, std::path::Path::new(path.unwrap_or("")))
    }

    /// Kept for `replay_active` once the Core holds these params.
    pub(crate) fn remember_applied(&self, params: &Value) {
        let digest = Self::applied_digest(params);
        let _ = std::fs::write(self.applied_digest_path(), &digest);
        *self.applied_digest.locked() = Some(digest);
    }

    pub(crate) fn forget_applied(&self) {
        *self.applied_digest.locked() = None;
        let _ = std::fs::remove_file(self.applied_digest_path());
    }

    fn patch_host(self: &Arc<Self>, bridge: &Bridge, params: &Value) {
        let mut host = params["host"].clone();
        host["options"] = params["options"].clone();
        if let Err(e) = bridge.call("config.patch", host, CALL) {
            self.app_log("warning", format!("host settings: {e}"));
        }
    }

    fn apply_profile(self: &Arc<Self>, force: bool) -> Result<(), String> {
        let bridge = self.bridge()?;
        let (active, settings) = {
            let mut store = self.store.locked();
            if store.recover_missing_profile() {
                store.save();
            }
            let active = store.active().map(|p| (p.id.clone(), p.selection.clone()));
            (active, store.state.settings.clone())
        };
        // `_setupConfig` with no current profile runs the settings over an empty config.
        let Some((id, selection)) = active else {
            return self.apply_empty(&bridge, &settings);
        };
        let missing = {
            let store = self.store.locked();
            store.active().is_some_and(|p| p.is_url()) && !store.profile_path(&id).exists()
        };
        if missing {
            if let Err(e) = self.download_profile(&id) {
                self.show_failures(vec![(self.label_of(&id), e)]);
            }
        }
        let pushed = std::time::Instant::now();
        let (path, overlay) = match self.profile_params(&bridge, &id) {
            Ok(built) => built,
            Err(e) => {
                let _ = self.apply_empty(&bridge, &settings);
                return Err(e);
            }
        };
        let mut params = json!({
            "profile": profile_ref(&path),
            "overlay": overlay,
            "selection": selection,
            "options": profile::options(&settings, http_capture::capturing(&settings.mitm)),
        });
        params["host"] = profile::host_settings(&settings.general);
        let digest = Self::applied_digest(&params);
        let same = self.applied_digest.locked().as_deref() == Some(digest.as_str());
        if same && !force && self.configured.load(Ordering::SeqCst) {
            self.note_applied(&id);
            self.load_warnings();
            self.patch_host(&bridge, &params);
            *self.last_apply.locked() = Some(params);
            self.sync_shared_state_soon();
            self.refresh_groups();
            return Ok(());
        }
        self.forget_applied();
        self.state_sync.locked().apply_started();
        let applied = bridge.call_coded("config.apply", params.clone(), APPLY);
        *self.last_push.locked() = pushed.elapsed();
        let outcome = match &applied {
            Ok(_) => state_sync::ApplyOutcome::Applied(id.clone()),
            Err(e) if e.is_rejected() => state_sync::ApplyOutcome::Rejected,
            Err(_) => state_sync::ApplyOutcome::Failed,
        };
        if self.state_sync.locked().apply_ended(outcome) {
            self.resync_state();
        }
        if let Err(e) = applied {
            *self.last_apply.locked() = None;
            // A rejected config leaves the Core on its default, with its own warnings and groups.
            if e.is_rejected() {
                // The digest is gone, so later changes still push a full apply.
                self.configured.store(true, Ordering::SeqCst);
                self.load_warnings();
                self.refresh_groups();
                self.load_rules_soon();
            }
            return Err(e.message);
        }
        self.remember_applied(&params);
        self.note_applied(&id);
        self.load_warnings();
        *self.last_apply.locked() = Some(params.clone());
        self.sync_shared_state_soon();
        self.configured.store(true, Ordering::SeqCst);
        self.refresh_groups();
        self.load_rules_soon();
        self.spawn(|app| app.sync_providers());
        self.probe_ip();
        self.probe_services();
        self.purge_heap_soon();
        Ok(())
    }

    /// `_loadCapabilities`: a Core that does not answer keeps every choice offered.
    fn load_capabilities(bridge: &Bridge) {
        let answer = bridge.call("core.capabilities", json!({}), CALL).ok();
        core_caps::set_capabilities(answer.as_ref().and_then(core_caps::Capabilities::of));
    }

    fn load_rules_soon(self: &Arc<Self>) {
        self.spawn(|app| {
            let answer = app
                .bridge()
                .and_then(|b| b.call("rule.list", json!({}), CALL))
                .ok();
            core_caps::set_rules(answer.as_ref().and_then(core_caps::RuleTable::of));
        });
    }

    /// `_setupConfig` for a profile that failed to build: the Core drops the old config.
    fn apply_empty(
        self: &Arc<Self>,
        bridge: &Bridge,
        settings: &store::Settings,
    ) -> Result<(), String> {
        *self.last_apply.locked() = None;
        self.forget_applied();
        let params = self.empty_params(settings).ok_or("无法写入空配置")?;
        self.state_sync.locked().apply_started();
        let applied = bridge.call("config.apply", params.clone(), APPLY);
        // The empty config stands in for the profile: the Core runs its fallback.
        let outcome = match &applied {
            Ok(_) => state_sync::ApplyOutcome::Rejected,
            Err(_) => state_sync::ApplyOutcome::Failed,
        };
        if self.state_sync.locked().apply_ended(outcome) {
            self.resync_state();
        }
        self.load_warnings();
        applied?;
        *self.last_apply.locked() = Some(params);
        self.sync_shared_state_soon();
        self.configured.store(true, Ordering::SeqCst);
        self.refresh_groups();
        self.load_rules_soon();
        self.spawn(|app| app.sync_providers());
        self.purge_heap_soon();
        Ok(())
    }

    fn empty_params(&self, settings: &store::Settings) -> Option<Value> {
        let path = self.store.locked().dir.join("empty.yaml");
        std::fs::write(&path, "").ok()?;
        let mut params = json!({
            "profile": profile_ref(&path),
            "overlay": profile::overlay(&Value::Null, store::mode_name(settings.mode), settings),
            "selection": {},
            "options": profile::options(settings, http_capture::capturing(&settings.mitm)),
        });
        params["host"] = profile::host_settings(&settings.general);
        Some(params)
    }

    /// `sharedStateProvider` before any profile: a quick start runs an empty config.
    fn empty_setup(&self) -> Option<Value> {
        let settings = self.store.locked().state.settings.clone();
        self.empty_params(&settings)
    }

    // ------------------------------------------------------------ dashboard
    // FlClash: lib/views/dashboard.

    /// `_stop`'s `resetCoreTraffic` with the cleared history and totals.
    fn reset_traffic(self: &Arc<Self>) {
        self.traffic_up.locked().clear();
        self.traffic_down.locked().clear();
        *self.peaks.locked() = (0, 0);
        self.spawn(|app| {
            if let Ok(b) = app.bridge() {
                let _ = b.call("traffic.reset", json!({}), CALL);
            }
        });
    }

    fn on_traffic(self: &Arc<Self>, up: i64, down: i64, total_up: i64, total_down: i64) {
        let push = |q: &Mutex<VecDeque<i64>>, v: i64| {
            let mut q = q.locked();
            q.push_back(v);
            while q.len() > dashboard::HISTORY {
                q.pop_front();
            }
            dashboard::sparkline(&q)
        };
        let (up_line, up_fill) = push(&self.traffic_up, up);
        let (down_line, down_fill) = push(&self.traffic_down, down);
        let (up_peak, down_peak) = {
            let mut p = self.peaks.locked();
            p.0 = p.0.max(up);
            p.1 = p.1.max(down);
            *p
        };
        let (uv, uu) = dashboard::split_unit(&speed(up));
        let (dv, du) = dashboard::split_unit(&speed(down));
        let traffic = DashTraffic {
            up_value: uv.into(),
            up_unit: uu.into(),
            up_total: format!("累计 {}", size(total_up)).into(),
            up_peak: format!("峰值 {}", speed(up_peak)).into(),
            up_line: up_line.into(),
            up_fill: up_fill.into(),
            down_value: dv.into(),
            down_unit: du.into(),
            down_total: format!("累计 {}", size(total_down)).into(),
            down_peak: format!("峰值 {}", speed(down_peak)).into(),
            down_line: down_line.into(),
            down_fill: down_fill.into(),
        };
        *self.traffic_at.locked() = Some(std::time::Instant::now());
        self.ui_latest("traffic", move |ui| ui.set_dash_traffic(traffic));
        self.publish_stats();
        self.publish_table();
    }

    /// `OutboundIpProbe` on coming back to the front: a probe skipped or failed meanwhile.
    pub(crate) fn retry_ip_probe(self: &Arc<Self>) {
        // `route_resumed` makes it again after a move, so it is asked once.
        if IP_RETRY.load(Ordering::SeqCst) && !self.route_dirty() {
            self.probe_ip();
        }
    }

    /// `OutboundIpProbe`: where traffic leaves right now, through the rules while running
    /// and directly otherwise, then what kind of address it is.
    pub(crate) fn probe_ip(self: &Arc<Self>) {
        self.probe_outbound_ip(false);
    }

    /// `_invalidate`: an address found before the route moved is no longer the exit, and
    /// an answer still out for it lands nowhere. The card keeps it until the next answer.
    pub(crate) fn clear_outbound_ip(self: &Arc<Self>) {
        self.ip_seq.fetch_add(1, Ordering::SeqCst);
        if self.in_background.load(Ordering::SeqCst) {
            return;
        }
        self.ui(|ui| {
            let mut s = ui.get_dash_status();
            s.probing = true;
            ui.set_dash_status(s);
        });
    }

    /// A tap on the status card's flag shows 检测中… until the probe ends and a toast when it fails.
    fn probe_outbound_ip(self: &Arc<Self>, tapped: bool) {
        if self.in_background.load(Ordering::SeqCst) {
            IP_RETRY.store(true, Ordering::SeqCst);
            if !tapped {
                self.clear_outbound_ip();
            }
            return;
        }
        IP_RETRY.store(false, Ordering::SeqCst);
        let seq = self.ip_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let proxy = if self.run_state.locked().as_str() == "STARTED" && !on_demand_app::parked() {
            ""
        } else {
            "DIRECT"
        };
        let app = self.clone();
        self.ui(move |ui| {
            if !app.ip_current(seq) {
                return;
            }
            // The last address stays on the card while it is asked again.
            let mut s = ui.get_dash_status();
            s.probing = true;
            s.refreshing = tapped;
            ui.set_dash_status(s);
        });
        self.spawn(move |app| {
            let result = app.bridge().and_then(|b| {
                b.call(
                    "probe.outboundIp",
                    json!({"proxy": proxy, "urls": dashboard::IP_SOURCES, "timeout": 6000}),
                    Duration::from_secs(12),
                )
            });
            let found = result.as_ref().ok().and_then(|r| {
                let url = r.get("url").and_then(Value::as_str).unwrap_or("");
                let body = r.get("body").and_then(Value::as_str).unwrap_or("");
                dashboard::parse_ip(url, body)
            });
            if !app.ip_current(seq) {
                return;
            }
            let answer = result.as_ref().ok().cloned().unwrap_or(Value::Null);
            let timed_out = answer.get("error").and_then(Value::as_str) == Some("timeout");
            let verdict =
                app.route_answer(route_app::IP, &answer, "hits", found.is_none(), timed_out);
            if found.is_none() && !verdict.show && !tapped {
                // The confirming retry is skipped in the background; coming back asks again.
                IP_RETRY.store(true, Ordering::SeqCst);
                return;
            }
            let Some((ip, cc)) = found else {
                IP_RETRY.store(true, Ordering::SeqCst);
                let a = app.clone();
                app.ui(move |ui| {
                    if !a.ip_current(seq) {
                        return;
                    }
                    ui.set_dash_status(DashStatus {
                        failed: true,
                        ..Default::default()
                    });
                });
                if tapped {
                    let reason = match &result {
                        Err(e) => e.clone(),
                        Ok(r) => r
                            .get("error")
                            .and_then(Value::as_str)
                            .filter(|e| !e.is_empty())
                            .unwrap_or("未返回可识别的 IP")
                            .to_string(),
                    };
                    app.toast(format!("出口 IP 检测失败：{reason}"));
                }
                return;
            };
            let (ip2, cc2) = (ip.clone(), cc.clone());
            let flag = flags::flag(&cc);
            let code = flag
                .as_ref()
                .map(|_| cc.trim().to_ascii_uppercase())
                .unwrap_or_default();
            let a = app.clone();
            app.ui(move |ui| {
                if !a.ip_current(seq) {
                    return;
                }
                let current = ui.get_dash_status();
                if current.ip.as_str() == ip2 && !current.failed {
                    ui.set_dash_status(DashStatus {
                        refreshing: false,
                        ..current
                    });
                    return;
                }
                ui.set_dash_status(DashStatus {
                    ip: ip2.into(),
                    country: cc2.into(),
                    flag: flag.map(slint::Image::from_rgba8).unwrap_or_default(),
                    flag_code: code.into(),
                    probing: true,
                    ..Default::default()
                });
            });
            app.lookup_dash_quality_seq(ip, seq, false);
        });
    }

    /// Checked again on the UI thread: a probe started after the check overtakes it.
    fn ip_current(&self, seq: u64) -> bool {
        self.ip_seq.load(Ordering::SeqCst) == seq
    }

    fn lookup_dash_quality_seq(self: &Arc<Self>, ip: String, seq: u64, refresh: bool) {
        let file = self.store.locked().dir.join(dashboard::QUALITY_FILE);
        let quality = dashboard::cached_quality(&ip, refresh, &file);
        if !self.ip_current(seq) {
            return;
        }
        let app = self.clone();
        self.ui(move |ui| {
            let mut s = ui.get_dash_status();
            if !app.ip_current(seq) || s.ip.as_str() != ip {
                return;
            }
            set_quality(&mut s, quality);
            ui.set_dash_status(s);
        });
    }

    pub(crate) fn lookup_dash_quality(self: &Arc<Self>, ip: String) {
        let seq = self.ip_seq.load(Ordering::SeqCst);
        self.spawn(move |app| app.lookup_dash_quality_seq(ip, seq, true));
    }

    pub(crate) fn publish_local_ip(self: &Arc<Self>) {
        let ip = dashboard::local_ip().unwrap_or_default();
        self.ui(move |ui| ui.set_dash_local_ip(ip.into()));
    }

    pub(crate) fn publish_dashboard_widgets(self: &Arc<Self>) {
        let (saved, requests) = {
            let store = self.store.locked();
            let settings = &store.state.settings;
            (
                settings
                    .dashboard
                    .clone()
                    .unwrap_or_else(dashboard::default_widgets),
                settings.general.open_requests,
            )
        };
        let list = dashboard::shown(&dashboard::normalize(&saved), requests);
        let addable = Self::dash_addable(&list, requests);
        let has_service = list.iter().any(|w| w == "service");
        let list: Vec<SharedString> = list.into_iter().map(Into::into).collect();
        let ip = dashboard::local_ip().unwrap_or_default();
        self.ui(move |ui| {
            ui.set_dash_widgets(ModelRc::new(VecModel::from(list)));
            ui.set_dash_addable(ModelRc::new(VecModel::from(addable)));
            ui.set_dash_has_service(has_service);
            ui.set_dash_local_ip(ip.into());
        });
    }

    /// The dashboard editor: add, remove or move a card.
    fn edit_dashboard(self: &Arc<Self>, action: &str, widget: &str) {
        {
            let mut store = self.store.locked();
            let requests = store.state.settings.general.open_requests;
            let mut list = dashboard::normalize(
                &store
                    .state
                    .settings
                    .dashboard
                    .clone()
                    .unwrap_or_else(dashboard::default_widgets),
            );
            let done = dashboard::edit_shown(&mut list, requests, |list| {
                let at = list.iter().position(|w| w == widget);
                match (action, at) {
                    ("add", None) if dashboard::WIDGETS.contains(&widget) => {
                        list.push(widget.to_string())
                    }
                    ("remove", Some(i)) if dashboard::removable(widget) => {
                        list.remove(i);
                    }
                    ("up", Some(i)) if i > 0 => list.swap(i, i - 1),
                    ("down", Some(i)) if i + 1 < list.len() => list.swap(i, i + 1),
                    _ => return false,
                }
                true
            });
            if !done {
                return;
            }
            store.state.settings.dashboard = Some(list);
            store.save();
        }
        self.publish_dashboard_widgets();
    }

    fn start_requested(self: &Arc<Self>) {
        // A second tap before `vpn.start` went out joins the start already under way.
        static REQUESTED: AtomicBool = AtomicBool::new(false);
        let state = self.run_state.locked().clone();
        if state == "STARTED"
            || state == "STARTING"
            || self.vpn_starting.load(Ordering::SeqCst)
            || REQUESTED.load(Ordering::SeqCst)
            || self.park_instead_of_start()
        {
            return;
        }
        let Some(busy) = panics::Busy::take(&REQUESTED) else {
            return;
        };
        self.spawn(move |app| {
            let _busy = busy;
            if let Err(e) = app.start_vpn() {
                app.toast_error(e);
            }
        });
    }

    /// `AndroidManager.onServiceStopped`: the run ends here too, and only a failure is told.
    fn service_stopped(self: &Arc<Self>, failure: Option<&str>) {
        self.set_run_state("STOPPED");
        if failure.is_some() {
            self.toast_error(start_failure_text(failure));
        }
    }

    fn toggle_vpn(self: &Arc<Self>) {
        let state = self.run_state.locked().clone();
        if state == "OFFLINE" {
            // A link still being set up is left alone; the start follows its setup.
            self.resume_on_restart.store(true, Ordering::SeqCst);
            if self.bridge().is_err() {
                self.restart_core();
            }
            return;
        }
        if state == "STARTED" && self.unpark_instead_of_stop() {
            return;
        }
        // `toggleRunning` flips the wanted state: a start still under way is stopped,
        // one waiting on the VPN consent included.
        let mut running = state == "STARTED" || state == "STARTING";
        if !running && !self.vpn_starting.load(Ordering::SeqCst) && self.park_instead_of_start() {
            return;
        }
        let cancels = self.start_cancels.load(Ordering::SeqCst);
        struct Starting(Arc<App>);
        impl Drop for Starting {
            fn drop(&mut self) {
                self.0.vpn_starting.store(false, Ordering::SeqCst);
            }
        }
        // Claimed before the thread, so a same-frame second tap cancels it; the guard clears it.
        let starting = if running {
            None
        } else if self
            .vpn_starting
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            Some(Starting(self.clone()))
        } else {
            // A start not sent yet gives up; one sent is stopped, and again once it answers.
            self.start_cancels.fetch_add(1, Ordering::SeqCst);
            if !self.vpn_start_sent.load(Ordering::SeqCst) {
                return;
            }
            running = true;
            None
        };
        self.spawn(move |app| {
            let result = if running {
                app.bridge()
                    .and_then(|b| b.shell("vpn.stop", json!({}), APPLY))
                    .map(|_| ())
            } else {
                let result = app.start_vpn_unless(cancels);
                drop(starting);
                result
            };
            if let Err(e) = result {
                app.toast_error(e);
                app.settle_switch(dash_app::SettleSwitch::Vpn);
            }
        });
    }

    /// Quick starts read what was saved last, so it follows every change, running or not.
    pub(crate) fn sync_shared_state_soon(self: &Arc<Self>) {
        core_feeds_app::debounce(self, "shared", Duration::from_secs(1), |app| {
            app.check_vpn_restart();
            let no_profile = app.store.locked().active().is_none();
            let last = app.last_apply.locked().clone();
            let setup = match last {
                None if no_profile => app.empty_setup(),
                setup => setup,
            };
            if let (Some(setup), Ok(bridge)) = (setup, app.bridge()) {
                app.sync_shared_state(&bridge, setup);
            }
        });
    }

    fn effective_vpn(&self) -> Value {
        let settings = self.store.locked().state.settings.clone();
        profile::effective_vpn(&profile::vpn_options(&settings, &self.module_network()))
    }

    /// `VpnManager`: a change the running VPN has not taken offers a restart.
    fn check_vpn_restart(self: &Arc<Self>) {
        let next = self.effective_vpn();
        let prev = self.shown_vpn.locked().replace(next.clone());
        let running = self.running_vpn.locked().clone();
        if prev.is_some_and(|p| p != next) && running.is_some_and(|r| r != next) {
            self.banner("VPN 相关配置已改动，点击重启", "restart-vpn");
        }
    }

    fn restart_vpn(self: &Arc<Self>) {
        if self.run_state.locked().as_str() != "STARTED" {
            return;
        }
        // ServiceChannel `restart`: one request takes the service down and up again, so a
        // stop or start meanwhile settles in the order asked instead of racing two commands.
        self.spawn(|app| {
            let cancels = app.start_cancels.load(Ordering::SeqCst);
            if let Err(e) = app.run_vpn("vpn.restart", cancels) {
                app.toast_error(e);
            }
        });
    }

    fn sync_shared_state(self: &Arc<Self>, bridge: &Bridge, setup: Value) {
        let (name, settings) = {
            let store = self.store.locked();
            let name = store
                .active()
                .map_or("SeasonCat".into(), |p| p.name.clone());
            (name, store.state.settings.clone())
        };
        let state = profile::shared_state(&name, &settings, &self.module_network(), setup);
        // `needSyncSharedState`: only a changed state is sent (and persisted by Kotlin).
        if self.synced_state.locked().as_ref() == Some(&state) {
            return;
        }
        match bridge.shell("vpn.sync", state.clone(), CALL) {
            Ok(_) => *self.synced_state.locked() = Some(state),
            Err(e) => self.toast(e),
        }
    }

    fn sync_download_route(&self) {
        let general = self.store.locked().state.settings.general.clone();
        profile::set_download_route(profile::DownloadRoute {
            running: self.run_state.locked().as_str() == "STARTED",
            mixed_port: general.mixed_port,
            credential: profile::host_credential(),
            user_agent: general.global_ua.clone().unwrap_or_default(),
        });
    }

    fn start_vpn(self: &Arc<Self>) -> Result<(), String> {
        self.start_vpn_unless(self.start_cancels.load(Ordering::SeqCst))
    }

    fn start_vpn_unless(self: &Arc<Self>, cancels: u64) -> Result<(), String> {
        self.run_vpn("vpn.start", cancels)
    }

    /// `op` is `vpn.start`, or `vpn.restart` to take a running service down and up again.
    fn run_vpn(self: &Arc<Self>, op: &str, cancels: u64) -> Result<(), String> {
        let bridge = self.bridge()?;
        let (name, settings) = {
            let store = self.store.locked();
            let name = store.active().map(|p| p.name.clone()).unwrap_or_default();
            (name, store.state.settings.clone())
        };
        // `_start`: the first apply runs beside the start (`preloadInvoke`); a later start
        // only applies again, debounced, when the digest says the Core holds something else.
        let first = !self.configured.load(Ordering::SeqCst) || self.last_apply.locked().is_none();
        let apply = first.then(|| {
            let app = self.clone();
            std::thread::spawn(move || app.apply_active())
        });
        let setup = self.last_apply.locked().clone().unwrap_or(Value::Null);
        let state = profile::shared_state(&name, &settings, &self.module_network(), setup);
        let running = profile::effective_vpn(&state["vpnOptions"]);
        let stops = self.vpn_stops.load(Ordering::SeqCst);
        self.vpn_starting.store(true, Ordering::SeqCst);
        self.vpn_start_sent.store(true, Ordering::SeqCst);
        let cancelled = || self.start_cancels.load(Ordering::SeqCst) != cancels;
        if cancelled() {
            self.vpn_start_sent.store(false, Ordering::SeqCst);
            self.vpn_starting.store(false, Ordering::SeqCst);
            if let Some(apply) = apply {
                let _ = apply.join();
            }
            return Ok(());
        }
        // Outlasts a consent dialog in front, which Kotlin waits on without a limit.
        // The start persists its own copy of the state, so the next sync goes out again.
        *self.synced_state.locked() = None;
        let started = bridge.shell(op, state, Duration::from_secs(3600));
        self.vpn_start_sent.store(false, Ordering::SeqCst);
        self.vpn_starting.store(false, Ordering::SeqCst);
        let started = started?;
        let given_up = started.get("cancelled").and_then(Value::as_bool) == Some(true);
        // The run the service adopted for this command; a start it gave up or a newer request
        // replaced runs nothing with these options.
        let adopted = started.get("adopted").and_then(Value::as_bool) != Some(false);
        if given_up {
            // A newer start or a stop took over while this one waited at its prompts; a refused
            // consent comes back as an error instead.
            self.settle_switch(dash_app::SettleSwitch::Vpn);
        }
        if !given_up && cancelled() {
            let _ = bridge.shell("vpn.stop", json!({}), APPLY);
            if let Some(apply) = apply {
                let _ = apply.join();
            }
            return Ok(());
        }
        if !given_up && adopted {
            let mut running_vpn = self.running_vpn.locked();
            if self.vpn_stops.load(Ordering::SeqCst) == stops {
                *running_vpn = Some(running);
            }
        }
        match apply {
            Some(apply) => {
                let applied = apply.join().unwrap_or_else(|_| Err("应用配置失败".into()));
                if let Err(e) = applied {
                    let _ = bridge.shell("vpn.stop", json!({}), APPLY);
                    return Err(e);
                }
            }
            None => self.apply_debounce(),
        }
        Ok(())
    }

    fn show_mode(self: &Arc<Self>, mode: i32, changed: bool) {
        if mode == 1 {
            self.group_opened("GLOBAL".into());
        }
        self.ui(move |ui| {
            ui.set_mode(mode);
            if mode == 1 {
                ui.set_current_group("GLOBAL".into());
            }
        });
        // `currentGroupsState` follows the mode at once, Core or not.
        if changed || mode == 1 {
            self.publish_groups();
        }
    }

    fn set_mode(self: &Arc<Self>, mode: i32) {
        let changed = {
            let mut store = self.store.locked();
            let changed = store.state.settings.mode != mode;
            store.state.settings.mode = mode;
            store.save_later();
            changed
        };
        self.show_mode(mode, changed);
        if !changed || !self.configured.load(Ordering::SeqCst) {
            return;
        }
        self.state_sync.locked().patch_scheduled();
        // `updateConfigDebounce`: the key's one worker always sends the mode saved last.
        core_feeds_app::debounce(self, "mode", MODE_DEBOUNCE, |app| {
            let mode = app.store.locked().state.settings.mode;
            let run = core_feeds_app::PatchRun::start(&app);
            let patch = json!({"mode": store::mode_name(mode)});
            let r = app
                .bridge()
                .and_then(|b| b.call("config.patch", patch.clone(), CALL));
            if let Some(params) = app.last_apply.locked().as_mut() {
                params["overlay"]["mode"] = store::mode_name(mode).into();
            }
            run.finish(r.as_ref().ok().and_then(|d| d.get("seq")?.as_u64()), &patch);
            app.sync_shared_state_soon();
            match r {
                Ok(_) => {
                    app.refresh_groups();
                    app.probe_ip();
                }
                Err(e) => app.toast(e),
            }
        });
    }

    // ------------------------------------------------------------ profiles
    // FlClash: lib/views/profiles, lib/providers/actions/profiles.dart.

    fn profile_item(
        &self,
        store: &Store,
        p: &store::Profile,
        busy: &HashSet<String>,
    ) -> ProfileItem {
        let sub = if p.is_url() { p.subscription } else { None };
        let subtitle = match sub {
            Some(s) if s.total > 0 => {
                format!("{} / {}", size(s.upload + s.download), size(s.total))
            }
            _ if p.is_url() => "远程".into(),
            _ if p.is_custom() => "自定义".into(),
            _ => "本地".into(),
        };
        let expire = sub.filter(|s| s.expire > 0).map(|s| s.expire);
        ProfileItem {
            id: p.id.as_str().into(),
            name: p.label().into(),
            subtitle: subtitle.into(),
            trailing: ago(p.updated).into(),
            expire: expire.map(date).unwrap_or_default().into(),
            expired: expire.is_some_and(|e| (e as u64) < now_secs()),
            active: store.state.active.as_deref() == Some(p.id.as_str()),
            busy: busy.contains(&p.id),
            is_url: p.is_url(),
            is_custom: p.is_custom(),
            groups: icon_sets::compact(custom_profile::groups_count(&store.state, &p.id)).into(),
        }
    }

    fn refresh_profiles(&self) {
        if self.defer_while_away(Stale::Profiles) {
            return;
        }
        let (items, dash) = {
            let store = self.store.locked();
            let busy = self.busy.locked();
            let items: Vec<ProfileItem> = store
                .state
                .profiles
                .iter()
                .map(|p| self.profile_item(&store, p, &busy))
                .collect();
            let dash = store
                .active()
                .map(|p| dash_profile(p, busy.contains(&p.id)))
                .unwrap_or_default();
            (items, dash)
        };
        self.ui(move |ui| {
            ui.set_profiles(ModelRc::new(VecModel::from(items)));
            ui.set_dash_profile(dash);
        });
    }

    /// Brings the shown update ages ("3 分钟前") up to date once a minute: they are text, set when
    /// the profiles last changed.
    pub(crate) fn tick_ages(&self, ui: &AppWindow) {
        let minute = now_secs() / 60;
        if self.ages_minute.swap(minute, Ordering::SeqCst) == minute {
            return;
        }
        let (dash, ages) = {
            let store = self.store.locked();
            let busy = self.busy.locked();
            let dash = store
                .active()
                .map(|p| dash_profile(p, busy.contains(&p.id)))
                .unwrap_or_default();
            let ages: HashMap<String, String> = store
                .state
                .profiles
                .iter()
                .map(|p| (p.id.clone(), ago(p.updated)))
                .collect();
            (dash, ages)
        };
        if ui.get_dash_profile() != dash {
            ui.set_dash_profile(dash);
        }
        let rows = ui.get_profiles();
        for i in 0..rows.row_count() {
            let Some(mut row) = rows.row_data(i) else {
                continue;
            };
            if let Some(age) = ages.get(row.id.as_str()) {
                if row.trailing.as_str() != age {
                    row.trailing = age.as_str().into();
                    rows.set_row_data(i, row);
                }
            }
        }
    }

    fn alert(self: &Arc<Self>, title: impl Into<String>, text: impl Into<String>) {
        let (title, text): (SharedString, SharedString) = (title.into().into(), text.into().into());
        self.ui(move |ui| {
            ui.set_alert_title(title);
            ui.set_alert_text(text);
            ui.set_alert_open(true);
        });
    }

    /// `LinkManager._handle` and `_initLink`: an install-config link asks before adding,
    /// each in turn once no other confirm is open.
    fn on_link(self: &Arc<Self>, link: &str) {
        let Some(url) = qr_import::install_config_url(link) else {
            return;
        };
        self.pending_links.locked().push_back(url);
        self.next_link();
    }

    /// The link stays queued until its confirm is answered, like `await showMessage`.
    fn next_link(self: &Arc<Self>) {
        let app = self.clone();
        self.ui(move |ui| {
            if ui.get_confirm_open() {
                return;
            }
            let queued = app.queued_confirms.locked().pop_front();
            if let Some(c) = queued {
                return open_confirm(&ui, c.title, c.text, c.action, c.arg, c.labels);
            }
            let Some(url) = app.pending_links.locked().front().cloned() else {
                return;
            };
            let text = format!("是否要通过 {url} 创建配置？");
            let (title, action) = ("添加配置".into(), "install-config".into());
            let labels = (SharedString::new(), SharedString::new(), false);
            open_confirm(&ui, title, text.into(), action, url.into(), labels);
        });
    }

    fn confirm(self: &Arc<Self>, title: &str, text: String, action: &str, arg: String) {
        self.confirm_labeled(title, text, action, arg, ("", "", false));
    }

    /// Empty button texts keep the action's own.
    fn confirm_labeled(
        self: &Arc<Self>,
        title: &str,
        text: String,
        action: &str,
        arg: String,
        (yes, no, danger): (&str, &str, bool),
    ) {
        let (title, text, action): (SharedString, SharedString, SharedString) =
            (title.into(), text.into(), action.into());
        let arg: SharedString = arg.into();
        let labels: (SharedString, SharedString, bool) = (yes.into(), no.into(), danger);
        let app = self.clone();
        self.ui(move |ui| {
            // An open confirm is never replaced: each waits its turn, like awaited dialogs.
            if ui.get_confirm_open() {
                if ui.get_confirm_action() == action && ui.get_confirm_arg() == arg {
                    return;
                }
                let mut queue = app.queued_confirms.locked();
                if queue.iter().any(|q| q.action == action && q.arg == arg) {
                    return;
                }
                let c = QueuedConfirm {
                    title,
                    text,
                    action,
                    arg,
                    labels,
                };
                return queue.push_back(c);
            }
            open_confirm(&ui, title, text, action, arg, labels);
        });
    }

    /// `showFailures`: one line per profile that failed.
    fn show_failures(self: &Arc<Self>, failures: Vec<(String, String)>) {
        if failures.is_empty() {
            return;
        }
        let text = failures
            .iter()
            .map(|(label, why)| format!("{label}: {why}"))
            .collect::<Vec<_>>()
            .join("\n");
        self.alert("提示", text);
    }

    fn temp_for(&self, key: &str) -> PathBuf {
        self.store.locked().dir.join(format!("{key}.part.yaml"))
    }

    fn first_issue(bridge: &Bridge, path: &std::path::Path) -> Result<Option<String>, String> {
        let r = bridge.call(
            "config.validate",
            json!({"profile": profile_ref(path)}),
            CALL,
        )?;
        Ok(r.pointer("/issues/0/message")
            .and_then(Value::as_str)
            .map(String::from))
    }

    /// `validateProfile` (FlClash: lib/core/controller.dart) on the file at `path`: an age-encrypted
    /// file is decrypted in place, and a file the Core cannot load as a config is tried as a
    /// share-link list and rewritten into a config of its proxies.
    fn ingest(&self, path: &std::path::Path, age_key: &str) -> Result<(), Ingest> {
        let bridge = self.bridge().map_err(Ingest::Failed)?;
        let encrypted = std::fs::File::open(path)
            .and_then(|mut f| {
                let mut head = vec![0u8; profile::AGE_ARMOR_HEADER.len()];
                std::io::Read::read_exact(&mut f, &mut head).map(|_| head)
            })
            .is_ok_and(|head| head == profile::AGE_ARMOR_HEADER);
        if encrypted {
            if age_key.trim().is_empty() {
                return Err(Ingest::NeedKey);
            }
            let plain = bridge
                .call(
                    "config.decrypt",
                    json!({"profile": profile_ref(path), "key": age_key.trim()}),
                    CALL,
                )
                .map_err(Ingest::Failed)?;
            let text = plain.get("text").and_then(Value::as_str).unwrap_or("");
            std::fs::write(path, text).map_err(|e| Ingest::Failed(e.to_string()))?;
        }
        let Some(issue) = Self::first_issue(&bridge, path).map_err(Ingest::Failed)? else {
            return Ok(());
        };
        let converted = bridge
            .call(
                "convert.subscription",
                json!({"profile": profile_ref(path)}),
                CALL,
            )
            .ok()
            .and_then(|r| r.get("proxies").cloned())
            .filter(|p| p.as_array().is_some_and(|a| !a.is_empty()));
        let Some(proxies) = converted else {
            return Err(Ingest::Failed(issue));
        };
        // JSON is YAML, so the Core reads this as a config.
        std::fs::write(
            path,
            serde_json::to_vec(&json!({"proxies": proxies})).unwrap(),
        )
        .map_err(|e| Ingest::Failed(e.to_string()))?;
        match Self::first_issue(&bridge, path).map_err(Ingest::Failed)? {
            Some(issue) => Err(Ingest::Failed(issue)),
            None => Ok(()),
        }
    }

    /// `Profile.saveFile`: the bytes at `tmp` replace the profile's file once they pass.
    fn save_file(&self, tmp: &std::path::Path, id: &str, age_key: &str) -> Result<(), Ingest> {
        let result = self.ingest(tmp, age_key);
        if result.is_err() {
            let _ = std::fs::remove_file(tmp);
            return result;
        }
        let dest = self.store.locked().profile_path(id);
        std::fs::rename(tmp, &dest).map_err(|e| Ingest::Failed(e.to_string()))
    }

    /// `Profile.update`: downloads the url into the profile's file. Returns the
    /// content-disposition name and the subscription info.
    fn download_into(
        &self,
        id: &str,
        url: &str,
        age_key: &str,
    ) -> Result<(Option<String>, store::Subscription), Ingest> {
        let check = self.store.locked().state.settings.general.check_certificate;
        let download = profile::download(url, check).map_err(Ingest::Failed)?;
        let tmp = self.temp_for(id);
        std::fs::write(&tmp, &download.bytes).map_err(|e| Ingest::Failed(e.to_string()))?;
        self.save_file(&tmp, id, age_key)?;
        Ok((
            download.name,
            store::Subscription::parse(download.userinfo.as_deref().unwrap_or("")),
        ))
    }

    /// A profile id: milliseconds, as FlClash names them.
    fn new_id(&self) -> String {
        next_id(&mut self.last_id.locked(), now_ms().max(0) as u64).to_string()
    }

    /// `putProfile`: added at the end; the first profile becomes the current one.
    fn put_new(self: &Arc<Self>, p: store::Profile) {
        if self.insert_new(p) {
            if let Err(e) = self.apply_active() {
                self.toast(e);
            }
        }
    }

    /// Adds the profile and makes it current when there was none; true then, and the caller
    /// applies it.
    fn insert_new(self: &Arc<Self>, mut p: store::Profile) -> bool {
        if self.read_only_refused() {
            let _ = std::fs::remove_file(self.store.locked().profile_path(&p.id));
            return false;
        }
        let first = {
            let mut store = self.store.locked();
            p.name = store.state.unique_profile_name(&p.id, &p.name, &p.url);
            let first = store.state.active.is_none();
            if first {
                store.state.active = Some(p.id.clone());
            }
            store.state.profiles.push(p);
            store.save();
            first
        };
        self.refresh_profiles();
        first
    }

    /// `_fromShareLinks`: the links' proxies as one local profile.
    fn from_share_links(self: &Arc<Self>, label: String, links: Vec<String>) -> Result<(), String> {
        let p = self.share_links_profile(self.new_id(), label, &links)?;
        self.put_new(p);
        Ok(())
    }

    fn share_links_profile(
        &self,
        id: String,
        label: String,
        links: &[String],
    ) -> Result<store::Profile, String> {
        let bridge = self.bridge()?;
        let decoded = bridge.call("convert.decodeLinks", json!({"lines": links}), CALL)?;
        let results = decoded
            .get("results")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let (proxies, default_label) = profile::share_link_proxies(links, &results)?;
        let tmp = self.temp_for(&id);
        std::fs::write(
            &tmp,
            serde_json::to_vec(&json!({"proxies": proxies})).unwrap(),
        )
        .map_err(|e| e.to_string())?;
        self.save_file(&tmp, &id, "").map_err(Ingest::text)?;
        Ok(store::Profile {
            id,
            name: if label.trim().is_empty() {
                default_label
            } else {
                label
            },
            kind: "file".into(),
            updated: now_secs(),
            auto_update: false,
            ..Default::default()
        })
    }

    /// `addProfileFromLink`, with `_withAgeSecretKey`: an encrypted download without a key
    /// asks for one and tries again.
    fn add_from_link(
        self: &Arc<Self>,
        label: String,
        url: String,
        age_key: String,
    ) -> Result<(), String> {
        if profile::is_share_link(&url) {
            return self.from_share_links(label, vec![url]);
        }
        let id = self.new_id();
        match self.download_into(&id, &url, &age_key) {
            Ok((name, sub)) => {
                self.put_new(store::Profile {
                    id,
                    name: if label.trim().is_empty() {
                        name.unwrap_or_default()
                    } else {
                        label
                    },
                    url,
                    kind: "url".into(),
                    updated: now_secs(),
                    age_key,
                    subscription: Some(sub),
                    ..Default::default()
                });
                Ok(())
            }
            Err(Ingest::NeedKey) => {
                *self.pending_key.locked() = Some(PendingKey::Link { label, url });
                self.ui(|ui| ui.set_age_open(true));
                Ok(())
            }
            Err(Ingest::Failed(e)) => Err(e),
        }
    }

    fn listed_urls(&self) -> HashSet<String> {
        let store = self.store.locked();
        store
            .state
            .profiles
            .iter()
            .filter(|p| !p.url.is_empty())
            .map(|p| p.url.clone())
            .collect()
    }

    fn link_batch_edited(&self, text: &str) -> String {
        if text.trim().is_empty() {
            return String::new();
        }
        let input = profile::parse_url_input(text, &self.listed_urls());
        input.issues().unwrap_or_else(|| input.preview())
    }

    fn import_links(self: &Arc<Self>, label: String, text: String, age_key: String, batch: bool) {
        if batch {
            return self.import_link_batch(&text);
        }
        let lines: Vec<String> = text
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        if lines.is_empty() {
            self.toast("链接不能为空");
            return;
        }
        if lines
            .iter()
            .any(|l| !profile::is_url(l) && !profile::is_share_link(l))
        {
            self.toast(profile::INVALID_LINK);
            return;
        }
        self.import_busy(true);
        self.ui(|ui| ui.invoke_links_done());
        self.spawn(move |app| {
            let url = lines.into_iter().next().unwrap_or_default();
            if let Err(e) = app.add_from_link(label, url, age_key) {
                app.alert("添加配置", e);
            }
            app.import_busy(false);
        });
    }

    /// `addProfilesFromLinks`: the urls already listed are skipped, the share links make up
    /// one profile in the place of the first.
    fn import_link_batch(self: &Arc<Self>, text: &str) {
        let input = profile::parse_url_input(text, &self.listed_urls());
        if let Some(issues) = input.issues() {
            self.toast(issues);
            return;
        }
        if input.entries.is_empty() {
            self.toast(if input.skipped_existing > 0 {
                input.preview()
            } else {
                "链接不能为空".into()
            });
            return;
        }
        self.import_busy(true);
        self.ui(|ui| ui.invoke_links_done());
        let lines = input.entries;
        self.spawn(move |app| {
            let shares: Vec<String> = lines
                .iter()
                .filter(|l| profile::is_share_link(l))
                .cloned()
                .collect();
            // Ids are taken up front, so the list keeps the order of the links.
            let jobs: Vec<(String, String)> = lines
                .iter()
                .filter(|l| !profile::is_share_link(l) || Some(*l) == shares.first())
                .map(|l| (app.new_id(), l.clone()))
                .collect();
            let limit = profile::MAX_CONCURRENT_IMPORTS;
            let results = profile::run_batch(&jobs, limit, |(id, line)| {
                if profile::is_share_link(line) {
                    return app.share_links_profile(id.clone(), String::new(), &shares);
                }
                let (name, sub) = app.download_into(id, line, "").map_err(Ingest::text)?;
                Ok(store::Profile {
                    id: id.clone(),
                    name: name.unwrap_or_default(),
                    url: line.clone(),
                    kind: "url".into(),
                    updated: now_secs(),
                    subscription: Some(sub),
                    ..Default::default()
                })
            });
            let mut failures = Vec::new();
            for ((_, line), result) in jobs.iter().zip(results) {
                match result {
                    Ok(p) => app.put_new(p),
                    Err(e) => failures.push((line.clone(), e)),
                }
            }
            app.import_busy(false);
            app.show_failures(failures);
        });
    }

    /// `loadingRun(tag: profiles)`: counted, so one import ending leaves the others shown.
    /// An import begun elsewhere (a link, the phone, the dashboard) shows the list first,
    /// like `_showProfiles`.
    pub(crate) fn import_busy(self: &Arc<Self>, on: bool) {
        if on {
            self.imports.fetch_add(1, Ordering::SeqCst);
            self.ui(|ui| ui.invoke_show_profiles());
        } else {
            let _ = self
                .imports
                .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| {
                    Some(n.saturating_sub(1))
                });
        }
        let app = self.clone();
        self.ui(move |ui| ui.set_adding(app.imports.load(Ordering::SeqCst) > 0));
    }

    /// `addProfileFormFile`.
    fn add_file(self: &Arc<Self>) {
        self.spawn(|app| {
            let id = app.new_id();
            let tmp = app.temp_for(&id);
            let picked = app.shell_bridge().and_then(|b| {
                b.shell(
                    "file.open",
                    json!({"dest": tmp.to_string_lossy()}),
                    Duration::from_secs(3600),
                )
            });
            let name = match picked {
                Ok(r) if r.get("cancelled").and_then(Value::as_bool) == Some(true) => return,
                Ok(r) => r
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                Err(e) => return app.toast(e),
            };
            app.import_busy(true);
            app.finish_file(id, name, String::new());
            app.import_busy(false);
        });
    }

    fn finish_file(self: &Arc<Self>, id: String, name: String, age_key: String) {
        let tmp = self.temp_for(&id);
        // A failed attempt deletes the temp file; keep a copy for the age-key retry.
        let keep = self.temp_for(&format!("{id}.src"));
        if age_key.is_empty() {
            let _ = std::fs::copy(&tmp, &keep);
        } else {
            let _ = std::fs::copy(&keep, &tmp);
        }
        match self.save_file(&tmp, &id, &age_key) {
            Ok(()) => {
                let _ = std::fs::remove_file(&keep);
                self.put_new(store::Profile {
                    id,
                    name,
                    kind: "file".into(),
                    updated: now_secs(),
                    auto_update: false,
                    age_key,
                    ..Default::default()
                });
            }
            Err(Ingest::NeedKey) => {
                *self.pending_key.locked() = Some(PendingKey::File { id, name });
                self.ui(|ui| ui.set_age_open(true));
            }
            Err(Ingest::Failed(e)) => {
                let _ = std::fs::remove_file(&keep);
                self.alert("添加配置", e);
            }
        }
    }

    fn age_key_given(self: &Arc<Self>, key: String) {
        let Some(pending) = self.pending_key.locked().take() else {
            return;
        };
        let key = key.trim().to_string();
        if let PendingKey::CustomImport { profile_id } = pending {
            self.spawn(move |app| app.custom_import_key(profile_id, key));
            return;
        }
        if key.is_empty() {
            if let PendingKey::File { id, .. } = &pending {
                let _ = std::fs::remove_file(self.temp_for(&format!("{id}.src")));
            }
            self.toast("该配置已用 age 加密，需要 age 私钥才能解密");
            return;
        }
        self.import_busy(true);
        self.spawn(move |app| {
            match pending {
                PendingKey::Link { label, url } => {
                    if let Err(e) = app.add_from_link(label, url, key) {
                        app.alert("添加配置", e);
                    }
                }
                PendingKey::File { id, name } => app.finish_file(id, name, key),
                PendingKey::CustomImport { .. } => {}
            }
            app.import_busy(false);
        });
    }

    /// `updateProfile`: edits and deletes made while it downloads win.
    fn update_one(self: &Arc<Self>, id: &str) -> Result<(), String> {
        match self.download_profile(id)? {
            Some(Applies::Current) => self.apply_debounce(),
            Some(Applies::Referenced) => self.apply_debounce_forced(),
            None => {}
        }
        // The open detail sheet shows the active profile's counts and update time.
        let app = self.clone();
        self.ui(move |ui| {
            if ui.get_profile_sheet_open() {
                app.load_profile_detail();
            }
        });
        Ok(())
    }

    fn download_source(&self, id: &str) -> Option<(String, String)> {
        let store = self.store.locked();
        store
            .state
            .profiles
            .iter()
            .find(|p| p.id == id && p.is_url())
            .map(|p| (p.url.clone(), p.age_key.clone()))
    }

    fn download_profile(self: &Arc<Self>, id: &str) -> Result<Option<Applies>, String> {
        let Some(mut source) = self.download_source(id) else {
            return Ok(None);
        };
        {
            let mut busy = self.busy.locked();
            if !busy.insert(id.to_string()) {
                self.rerun.locked().insert(id.to_string(), source);
                return Ok(None);
            }
        }
        self.refresh_profiles();
        let result = loop {
            let result = self.download_into(id, &source.0, &source.1);
            {
                let mut busy = self.busy.locked();
                let asked = self.rerun.locked().remove(id);
                if asked.is_none_or(|asked| asked == source) {
                    busy.remove(id);
                    break result;
                }
            }
            // An edit changed the url or age key meanwhile: fetch what it asks for now.
            match self.download_source(id) {
                Some(next) => source = next,
                None => {
                    self.busy.locked().remove(id);
                    break result;
                }
            }
        };
        if !self
            .store
            .locked()
            .state
            .profiles
            .iter()
            .any(|p| p.id == id)
        {
            self.clear_effect(id);
            self.refresh_profiles();
            return Ok(None);
        }
        let outcome = match result {
            Ok((name, sub)) => {
                let (active, write) = {
                    let mut store = self.store.locked();
                    let mut renamed = None;
                    let mut label = String::new();
                    if let Some(p) = store.profile_mut(id) {
                        p.updated = now_secs();
                        p.subscription = Some(sub);
                        if p.name.trim().is_empty() {
                            renamed = Some((p.label(), name.unwrap_or_default()));
                        }
                        label = p.label();
                    }
                    if let Some((_, name)) = renamed.as_mut() {
                        let url = store
                            .state
                            .profiles
                            .iter()
                            .find(|p| p.id == id)
                            .map(|p| p.url.clone())
                            .unwrap_or_default();
                        *name = store.state.unique_profile_name(id, name, &url);
                        if let Some(p) = store.profile_mut(id) {
                            p.name = name.clone();
                            label = p.label();
                        }
                    }
                    if let Some((old, new)) = renamed {
                        providers::rename_provider(&mut store.state, &old, &new);
                    }
                    let write = store.save_outside();
                    let active = if store.state.active.as_deref() == Some(id) {
                        Some(Applies::Current)
                    } else {
                        providers::active_uses(&store.state, &label).then_some(Applies::Referenced)
                    };
                    (active, write)
                };
                if let Some(write) = write {
                    write.write();
                }
                Ok(active)
            }
            Err(e) => Err(e.text()),
        };
        self.refresh_profiles();
        outcome
    }

    fn update_profile(self: &Arc<Self>, id: String) {
        if self.read_only_refused() {
            return;
        }
        self.spawn(move |app| {
            let label = app.label_of(&id);
            if let Err(e) = app.update_one(&id) {
                app.show_failures(vec![(label, e)]);
            }
        });
    }

    fn label_of(&self, id: &str) -> String {
        let store = self.store.locked();
        store
            .state
            .profiles
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.label())
            .unwrap_or_default()
    }

    /// The app bar's update: every remote profile at once, failures shown together.
    fn update_all(self: &Arc<Self>) {
        // `_isUpdating`: one round at a time.
        static UPDATING: AtomicBool = AtomicBool::new(false);
        if self.read_only_refused() {
            return;
        }
        let ids: Vec<String> = self
            .store
            .locked()
            .state
            .profiles
            .iter()
            .filter(|p| p.is_url())
            .map(|p| p.id.clone())
            .collect();
        if ids.is_empty() {
            return self.toast("没有可更新的配置");
        }
        let Some(busy) = panics::Busy::take(&UPDATING) else {
            return;
        };
        let busy = Arc::new(busy);
        self.ui(|ui| ui.set_profiles_updating(true));
        let failures = Arc::new(Mutex::new(Vec::new()));
        let left = Arc::new(AtomicU64::new(ids.len() as u64));
        for id in ids {
            let (failures, left, busy) = (failures.clone(), left.clone(), busy.clone());
            self.spawn(move |app| {
                let _busy = busy;
                if let Err(e) = app.update_one(&id) {
                    failures.locked().push((app.label_of(&id), e));
                }
                if left.fetch_sub(1, Ordering::SeqCst) == 1 {
                    app.ui(|ui| ui.set_profiles_updating(false));
                    let list = std::mem::take(&mut *failures.locked());
                    app.show_failures(list);
                }
            });
        }
    }

    /// `_initApp`'s round, then `_autoUpdateProfilesTask`'s, 20 minutes after the last ends.
    fn auto_update_loop(self: Arc<Self>) {
        const ROUND_GAP: Duration = Duration::from_secs(20 * 60);
        while self.alive.load(Ordering::SeqCst) && self.bridge().is_err() {
            self.doze(Duration::from_secs(30));
        }
        while self.alive.load(Ordering::SeqCst) {
            if self.bridge().is_ok() {
                self.auto_update_round();
            }
            let next = std::time::Instant::now() + ROUND_GAP;
            while self.alive.load(Ordering::SeqCst) {
                let Some(left) = next.checked_duration_since(std::time::Instant::now()) else {
                    break;
                };
                self.doze(left);
            }
        }
    }

    /// Sleeps up to [limit], or until [Self::nudge].
    fn doze(&self, limit: Duration) {
        let (lock, cv) = &self.nudge;
        drop(cv.wait_timeout(lock.locked(), limit));
    }

    fn nudge(&self) {
        let (lock, cv) = &self.nudge;
        let _guard = lock.locked();
        cv.notify_all();
    }

    fn auto_update_round(self: &Arc<Self>) {
        let now = now_secs();
        let due: Vec<String> = {
            let store = self.store.locked();
            if store.read_only() {
                Vec::new()
            } else {
                store
                    .state
                    .profiles
                    .iter()
                    .filter(|p| p.due(now))
                    .map(|p| p.id.clone())
                    .collect()
            }
        };
        for id in due {
            if let Err(e) = self.update_one(&id) {
                self.push_log(&json!({"level": "warning", "time": now as i64 * 1000, "text": format!("{}: {e}", self.label_of(&id))}));
            }
        }
        self.auto_update_resources();
        self.auto_update_modules();
    }

    fn select_profile(self: &Arc<Self>, id: String) {
        let current = self.store.locked().state.active.as_deref() == Some(id.as_str());
        if current || self.read_only_refused() {
            return;
        }
        {
            let mut store = self.store.locked();
            if store.state.active.as_deref() == Some(id.as_str()) {
                return;
            }
            store.state.active = Some(id);
            store.save_later();
        }
        self.refresh_profiles();
        self.full_setup();
    }

    /// `fullSetup`; with no profile left the Core runs the empty config.
    fn full_setup(self: &Arc<Self>) {
        self.delay_epoch.fetch_add(1, Ordering::SeqCst);
        self.delays.locked().clear();
        self.sorted_delays.locked().clear();
        self.testing_groups.locked().clear();
        self.logs.locked().clear();
        self.pending_logs.locked().clear();
        {
            let mut req = self.req.locked();
            req.conns.forget_closed();
            // The sequence goes on, so an old selection cannot name a new query.
            req.dns.start_over();
            req.drop_gone();
        }
        self.publish_logs();
        self.publish_groups();
        self.spawn(|app| {
            let none = app.store.locked().active().is_none();
            if none && !app.configured.load(Ordering::SeqCst) {
                return;
            }
            if let Err(e) = app.apply_forced() {
                app.toast(e);
            }
        });
    }

    /// Nothing is written while the saved state cannot be, so no change lands half way.
    fn read_only_refused(self: &Arc<Self>) -> bool {
        let read_only = self.store.locked().read_only();
        if read_only {
            self.toast("保存的数据当前为只读，无法修改");
        }
        read_only
    }

    fn ask_delete(self: &Arc<Self>, id: String) {
        if self.read_only_refused() {
            return;
        }
        let text = {
            let store = self.store.locked();
            let users = proxy_groups::provider_users(&store.state, &id);
            match store.state.profiles.iter().find(|p| p.id == id) {
                Some(p) if !users.is_empty() => format!(
                    "{} 仍被 {} 使用，删除后这些配置会异常。确定删除吗？",
                    p.label(),
                    users.join(", ")
                ),
                _ => "确定删除当前配置吗？".to_string(),
            }
        };
        self.confirm("提示", text, "delete", id);
    }

    fn delete_profile(self: &Arc<Self>, id: String) {
        let was_active = {
            let mut store = self.store.locked();
            let was = store.state.active.as_deref() == Some(id.as_str());
            store.remove(&id);
            was
        };
        self.clear_effect(&id);
        self.refresh_profiles();
        if was_active {
            self.full_setup();
        }
    }

    /// `clearEffect`: the profile's file and the provider files the Core kept for it.
    fn clear_effect(self: &Arc<Self>, id: &str) {
        if self.store.locked().read_only() {
            return;
        }
        let _ = std::fs::remove_file(self.store.locked().profile_path(id));
        let Ok(n) = id.parse::<i64>() else { return };
        self.spawn(move |app| {
            if let Ok(b) = app.bridge() {
                let _ = b.call("profile.clearEffect", json!({"profileId": n}), CALL);
            }
        });
    }

    // Edit. FlClash: lib/views/profiles/edit.dart.

    fn open_edit(self: &Arc<Self>, id: String) {
        let custom = self
            .store
            .locked()
            .state
            .profiles
            .iter()
            .any(|p| p.id == id && p.is_custom());
        if custom {
            return self.open_custom(id, false);
        }
        let Some(p) = self
            .store
            .locked()
            .state
            .profiles
            .iter()
            .find(|p| p.id == id)
            .cloned()
        else {
            return;
        };
        let path = self.store.locked().profile_path(&id);
        let _ = std::fs::remove_file(self.temp_for("edit"));
        let (info, bytes) = file_info(&path);
        self.ui(move |ui| {
            ui.set_edit_id(p.id.as_str().into());
            ui.set_edit_is_url(p.is_url());
            ui.set_edit_name(p.name.as_str().into());
            ui.set_edit_url(p.url.as_str().into());
            ui.set_edit_age(p.age_key.as_str().into());
            ui.set_edit_auto(p.auto_update);
            ui.set_edit_interval(p.interval_minutes.to_string().into());
            ui.set_edit_file_info(info.into());
            ui.set_edit_file_size(bytes.into());
            ui.set_edit_file_changed(false);
            ui.set_profiles_page("edit".into());
        });
    }

    /// `_handleConfirm`'s checks, then the prompt for a changed file of an auto-updating
    /// profile.
    fn request_edit_save(self: &Arc<Self>, form: EditForm) {
        if form.name.trim().is_empty() {
            return self.toast("请输入配置名称");
        }
        if form.is_url {
            if form.url.trim().is_empty() {
                return self.toast("请输入配置URL");
            }
            if !profile::is_url(form.url.trim()) {
                return self.toast("请输入有效配置URL");
            }
            if form.auto {
                if form.interval.trim().is_empty() {
                    return self.toast("请输入自动更新间隔时间");
                }
                let valid = 1..=store::MAX_UPDATE_MINUTES;
                if !form
                    .interval
                    .trim()
                    .parse::<u64>()
                    .is_ok_and(|m| valid.contains(&m))
                {
                    return self.toast("请输入有效间隔时间格式");
                }
            }
        }
        if form.file_changed && form.is_url && form.auto {
            self.confirm(
                "提示",
                "配置文件已经修改，是否关闭自动更新？".into(),
                "edit-save",
                String::new(),
            );
        } else {
            self.save_edit(form, false);
        }
    }

    fn save_edit(self: &Arc<Self>, form: EditForm, auto_off: bool) {
        if self.read_only_refused() {
            return;
        }
        let id = form.id.clone();
        let Some(current) = self
            .store
            .locked()
            .state
            .profiles
            .iter()
            .find(|p| p.id == id)
            .cloned()
        else {
            return;
        };
        let mut next = current.clone();
        next.name = form.name.clone();
        next.age_key = form.age.trim().to_string();
        if form.is_url {
            next.url = form.url.trim().to_string();
            next.auto_update = form.auto && !auto_off;
            if let Ok(m) = form.interval.trim().parse::<u64>() {
                if (1..=store::MAX_UPDATE_MINUTES).contains(&m) {
                    next.interval_minutes = m;
                }
            }
        }
        let has_update =
            form.is_url && (current.url != next.url || current.age_key != next.age_key);
        self.ui(|ui| ui.set_edit_saving(true));
        self.spawn(move |app| {
            if form.file_changed {
                let draft = app.temp_for("edit");
                let tmp = app.temp_for(&format!("{id}.edit"));
                if let Err(e) = std::fs::copy(&draft, &tmp) {
                    app.ui(|ui| ui.set_edit_saving(false));
                    return app.alert("提示", e.to_string());
                }
                match app.save_file(&tmp, &id, &next.age_key) {
                    Ok(()) => next.updated = now_secs(),
                    Err(e) => {
                        app.ui(|ui| ui.set_edit_saving(false));
                        return app.alert(
                            "提示",
                            match e {
                                Ingest::NeedKey => {
                                    "该配置已用 age 加密，需要 age 私钥才能解密".into()
                                }
                                Ingest::Failed(e) => e,
                            },
                        );
                    }
                }
                let _ = std::fs::remove_file(&draft);
            }
            let (active, renamed, referenced) = {
                let mut store = app.store.locked();
                next.name = store.state.unique_profile_name(&id, &next.name, &next.url);
                let renamed =
                    store.state.active.as_deref() == Some(id.as_str()) && next.name != current.name;
                let (old, new) = (current.label(), next.label());
                if let Some(p) = store.profile_mut(&id) {
                    *p = next;
                }
                let users = !current.is_custom()
                    && providers::rename_provider(&mut store.state, &old, &new);
                store.save();
                let active = store.state.active.as_deref() == Some(id.as_str())
                    || (users && active_custom(&store.state));
                // The Core does not watch a referenced profile's file: its new content is
                // read only by an apply, which the unchanged paths would skip.
                let referenced =
                    form.file_changed && !active && providers::active_uses(&store.state, &new);
                (active, renamed, referenced)
            };
            if renamed {
                app.sync_shared_state_soon();
            }
            app.refresh_profiles();
            let saved = id.clone();
            app.ui(move |ui| {
                ui.set_edit_saving(false);
                // Only the edit page this save came from closes.
                if ui.get_profiles_page() == "edit" && ui.get_edit_id() == saved.as_str() {
                    ui.set_profiles_page("".into());
                }
            });
            if !form.file_changed && has_update {
                if let Err(e) = app.update_one(&id) {
                    app.show_failures(vec![(app.label_of(&id), e)]);
                }
            } else if active {
                // EditProfileView.dispose: autoApplyProfile.
                if let Err(e) = app.apply_active() {
                    app.toast(e);
                }
            } else if referenced {
                app.reapply_forced();
            }
        });
    }

    /// The profile file row's edit: the draft when there is one, else the file.
    fn edit_file(self: &Arc<Self>, id: String, changed: bool) {
        let path = if changed {
            self.temp_for("edit")
        } else {
            self.store.locked().profile_path(&id)
        };
        self.open_profile_editor(&id, "editor", false);
        let load = items_app::editor_load();
        self.spawn(move |app| {
            let text = std::fs::read(&path)
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default();
            app.profile_editor_loaded(load, Ok(text));
        });
    }

    /// The profile editor or 运行时配置 opens at once on its spinner; the document follows.
    fn open_profile_editor(self: &Arc<Self>, id: &str, page: &'static str, readonly: bool) {
        items_app::set_profile_editor_opened(String::new());
        let title = self.label_of(id);
        self.ui(move |ui| {
            ui.set_editor_title(title.into());
            ui.set_editor_text(SharedString::new());
            ui.set_editor_readonly(readonly);
            ui.set_editor_schema("config".into());
            ui.set_editor_error(SharedString::new());
            ui.set_editor_loading(true);
            ui.set_profiles_page(page.into());
        });
    }

    /// `_handleSaveEdit`: the text must load as a config before it becomes the draft.
    fn save_editor(self: &Arc<Self>, text: String) {
        self.spawn(move |app| {
            let tmp = app.temp_for("editor");
            let result = std::fs::write(&tmp, &text)
                .map_err(|e| e.to_string())
                .and_then(|_| app.bridge())
                .and_then(|b| Self::first_issue(&b, &tmp));
            match result {
                Ok(None) => {
                    let _ = std::fs::rename(&tmp, app.temp_for("edit"));
                    let bytes = size(text.len() as i64);
                    app.ui(move |ui| {
                        ui.set_edit_file_changed(true);
                        ui.set_edit_file_info("刚刚".into());
                        ui.set_edit_file_size(bytes.into());
                        ui.set_profiles_page("edit".into());
                    });
                }
                Ok(Some(issue)) => app.alert("提示", issue),
                Err(e) => app.alert("提示", e),
            }
        });
    }

    /// `EditorPage.onPop` for the profile file: unchanged text leaves, else 是否缓存修改.
    fn profile_editor_back(self: &Arc<Self>, title: String, text: String) {
        if text == items_app::profile_editor_opened() {
            return self.ui(|ui| ui.set_profiles_page("edit".into()));
        }
        self.confirm(&title, "是否缓存修改".into(), "editor-cache", text);
    }

    fn edit_back(self: &Arc<Self>, file_changed: bool) {
        if file_changed {
            let text = "文件有修改，是否保存修改".into();
            return self.confirm("提示", text, "edit-back", String::new());
        }
        self.ui(|ui| ui.set_profiles_page("".into()));
    }

    /// The profile file row's upload.
    fn upload_file(self: &Arc<Self>) {
        self.spawn(|app| {
            let draft = app.temp_for("edit");
            let picked = app.shell_bridge().and_then(|b| {
                b.shell(
                    "file.open",
                    json!({"dest": draft.to_string_lossy()}),
                    Duration::from_secs(3600),
                )
            });
            match picked {
                Ok(r) if r.get("cancelled").and_then(Value::as_bool) == Some(true) => {}
                Ok(_) => {
                    let bytes = size(
                        std::fs::metadata(&draft)
                            .map(|m| m.len() as i64)
                            .unwrap_or(0),
                    );
                    app.ui(move |ui| {
                        ui.set_edit_file_changed(true);
                        ui.set_edit_file_info("刚刚".into());
                        ui.set_edit_file_size(bytes.into());
                    });
                }
                Err(e) => app.toast(e),
            }
        });
    }

    /// `PreviewProfileView`: the config as it would be applied, read only.
    fn preview(self: &Arc<Self>, id: String) {
        self.open_profile_editor(&id, "preview", true);
        let load = items_app::editor_load();
        self.spawn(move |app| {
            let result = app.bridge().and_then(|b| {
                let (path, overlay) = app.profile_params(&b, &id)?;
                b.call(
                    "profile.build",
                    json!({"profile": profile_ref(&path), "overlay": overlay}),
                    CALL,
                )
            });
            let text = result.map(|r| {
                r.get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string()
            });
            app.profile_editor_loaded(load, text);
        });
    }

    fn copy_link(self: &Arc<Self>, id: String) {
        let url = self
            .store
            .locked()
            .state
            .profiles
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.url.clone())
            .unwrap_or_default();
        self.spawn(move |app| {
            match app
                .shell_bridge()
                .and_then(|b| b.shell("clipboard.set", json!({"text": url}), CALL))
            {
                Ok(_) => app.toast("复制成功"),
                Err(e) => app.toast(e),
            }
        });
    }

    fn show_qr(self: &Arc<Self>, id: String) {
        let Some(p) = self
            .store
            .locked()
            .state
            .profiles
            .iter()
            .find(|p| p.id == id)
            .cloned()
        else {
            return;
        };
        let Some(image) = qr_import_app::qr_picture(&p.url) else {
            return self.alert("二维码", "链接过长，无法生成二维码，请改用“复制链接”。");
        };
        let title = p.label();
        self.ui(move |ui| {
            ui.set_qr_title(title.into());
            ui.set_qr_image(slint::Image::from_rgba8(image));
            ui.set_qr_kind("".into());
            ui.set_qr_open(true);
        });
    }

    fn export_file(self: &Arc<Self>, id: String) {
        let Some((path, name)) = ({
            let store = self.store.locked();
            store
                .state
                .profiles
                .iter()
                .find(|p| p.id == id)
                .map(|p| (store.profile_path(&id), p.export_name()))
        }) else {
            return;
        };
        self.spawn(move |app| {
            match app.shell_bridge().and_then(|b| {
                b.shell(
                    "file.save",
                    json!({"src": path.to_string_lossy(), "name": name}),
                    Duration::from_secs(3600),
                )
            }) {
                Ok(r) if r.get("cancelled").and_then(Value::as_bool) == Some(true) => {}
                Ok(_) => app.toast("导出成功"),
                Err(e) => app.alert("提示", e),
            }
        });
    }

    // Sort (ReorderableProfilesSheet)

    fn open_sort(self: &Arc<Self>) {
        let ids: Vec<String> = self
            .store
            .locked()
            .state
            .profiles
            .iter()
            .map(|p| p.id.clone())
            .collect();
        *self.sort_order.locked() = ids;
        self.publish_sort();
        self.ui(|ui| ui.set_profiles_page("sort".into()));
    }

    fn publish_sort(self: &Arc<Self>) {
        let titles: Vec<slint::SharedString> = {
            let store = self.store.locked();
            self.sort_order
                .locked()
                .iter()
                .filter_map(|id| store.state.profiles.iter().find(|p| &p.id == id))
                .map(|p| p.label().into())
                .collect()
        };
        self.ui(move |ui| ui.set_sort_titles(ModelRc::new(VecModel::from(titles))));
    }

    fn sort_move(self: &Arc<Self>, from: i32, to: i32) {
        if from < 0 || to < 0 {
            return;
        }
        reorder::move_item(&mut self.sort_order.locked(), from as usize, to as usize);
        self.publish_sort();
    }

    /// `_handleSave`: profiles added meanwhile keep their place at the end.
    fn sort_save(self: &Arc<Self>) {
        if self.read_only_refused() {
            return;
        }
        {
            let order = std::mem::take(&mut *self.sort_order.locked());
            let mut store = self.store.locked();
            let mut rest = std::mem::take(&mut store.state.profiles);
            let mut sorted = Vec::new();
            for id in order {
                if let Some(i) = rest.iter().position(|p| p.id == id) {
                    sorted.push(rest.remove(i));
                }
            }
            sorted.extend(rest);
            store.state.profiles = sorted;
            store.save();
        }
        self.refresh_profiles();
        self.ui(|ui| ui.set_profiles_page("".into()));
    }

    fn confirmed(self: &Arc<Self>, action: String, arg: String, yes: bool, form: EditForm) {
        match (action.as_str(), yes) {
            ("delete", true) => self.delete_profile(arg),
            ("close-active", true) => self.close_active(),
            ("http-warned", true) => self.http_warned(&arg),
            ("clear-data", true) => self.clear_data(),
            ("ports-reset", _) => self.ports_reset_answer(yes),
            ("rules-delete", true) => self.delete_selected_rules(),
            ("script-delete", true) => self.delete_script(&arg),
            ("filters-delete", true) => self.delete_selected_filters(),
            ("script-save", yes) => self.script_save_answer(yes),
            ("rs-save", yes) => self.rule_set_save_answer(yes),
            ("rs-delete", true) => self.delete_rule_set(&arg),
            ("is-delete", true) => self.delete_icon_set(&arg),
            ("cp-delete", true) => self.delete_custom_proxy(&arg),
            ("cp-save", _) => self.custom_proxy_save_answer(yes),
            ("cp-links-replace", _) => self.links_replace_answer(yes),
            ("pg-delete", true) => self.delete_groups(&arg),
            ("pg-save", _) => self.pg_save_answer(yes),
            ("pr-delete", true) => self.delete_profile_rules(&arg),
            ("pr-save", _) => self.pr_save_answer(yes),
            ("quick-edit-discard", true) => self.quick_edit_discard(&arg),
            ("ci-replace", _) => self.custom_import_replace(yes),
            ("icon-record-delete", true) => self.delete_icon_record(&arg),
            (a, _) if a.starts_with("mitm-") => self.mitm_confirmed(a, &arg, yes),
            (a, _) if a.starts_with("update-") => self.update_confirmed(a, &arg, yes),
            (a, _) if a.starts_with("kernel-") => self.kernel_confirmed(a, yes),
            ("ua-delete", true) => self.delete_user_agent(&arg),
            ("ts-sign-out", true) => self.tailnet_sign_out(),
            ("access-save", _) => self.access_save_answer(yes),
            ("app-settings" | "location-settings", true) => self.open_app_settings(),
            ("send-import", true) => self.import_sent_link(arg),
            ("install-config", true) => self.spawn(move |app| {
                app.import_busy(true);
                if let Err(e) = app.add_from_link(String::new(), arg, String::new()) {
                    app.alert("添加配置", e);
                }
                app.import_busy(false);
            }),
            ("edit-save", _) => self.save_edit(form, yes),
            ("edit-back", true) => self.request_edit_save(form),
            ("edit-back", false) => self.ui(|ui| ui.set_profiles_page("".into())),
            ("provider-save", _) => self.provider_save_answer(arg, yes),
            ("editor-cache", true) => self.save_editor(arg),
            ("editor-cache", false) => self.ui(|ui| ui.set_profiles_page("edit".into())),
            ("color-reset" | "color-delete", true) => self.theme_confirmed(&action, &arg),
            _ => {}
        }
    }

    // ------------------------------------------------------------ proxies
    // FlClash: lib/views/proxies, lib/providers/actions/proxies.dart.

    fn refresh_groups(self: &Arc<Self>) {
        let Ok(bridge) = self.bridge() else { return };
        let answer = proxies::retry(
            proxies::GROUPS_ATTEMPTS,
            proxies::GROUPS_RETRY,
            || bridge.call("proxy.groups", json!({}), CALL),
            proxies::no_groups,
        );
        match answer {
            Ok(groups) => {
                *self.groups.locked() = groups;
                *self.parsed_groups.locked() = None;
                if self.sorted_delays.locked().is_empty() {
                    self.resort_delays();
                }
                self.publish_groups();
            }
            Err(e) => self.toast(e),
        }
    }

    fn no_groups_yet(&self) -> bool {
        self.groups
            .locked()
            .get("groups")
            .and_then(Value::as_array)
            .is_none_or(|g| g.is_empty())
    }

    fn current_groups(&self) -> Arc<proxies::Groups> {
        let selection = self
            .store
            .locked()
            .active()
            .map(|p| p.selection.clone())
            .unwrap_or_default();
        self.groups_with(&selection)
    }

    /// Writers of `groups` empty `parsed_groups` after it, and parsing holds the `groups` lock.
    fn groups_with(&self, selection: &BTreeMap<String, String>) -> Arc<proxies::Groups> {
        let raw = self.groups.locked();
        let mut cache = self.parsed_groups.locked();
        if let Some((parsed_for, groups)) = cache.as_ref() {
            if parsed_for == selection {
                return groups.clone();
            }
        }
        let groups = Arc::new(proxies::Groups::parse(&raw).with_selection(selection));
        *cache = Some((selection.clone(), groups.clone()));
        groups
    }

    fn publish_groups(self: &Arc<Self>) {
        let (mode, style, custom_profile, test_url, unfold, selection) = {
            let store = self.store.locked();
            let active = store.active();
            (
                store.state.settings.mode,
                store.state.settings.proxies.clone(),
                active.is_some_and(|p| p.is_custom()),
                profile::test_url(&store.state.settings),
                active.map(|p| p.unfold.clone()).unwrap_or_default(),
                active.map(|p| p.selection.clone()).unwrap_or_default(),
            )
        };
        let app = self.clone();
        let groups = self.groups_with(&selection);
        let delays = self.delays.locked().clone();
        let sorted_by = self.sorted_delays.locked().clone();
        let testing = self.testing_groups.locked().clone();
        let query = self.proxy_query.locked().clone();
        let hint = if mode == 2 {
            "直连模式下不经过代理"
        } else {
            "暂无代理"
        };
        self.ui_latest("groups", move |ui| {
            let list = proxies::View {
                groups: &groups,
                mode,
                delays: &delays,
                sorted_by: &sorted_by,
                test_url: &test_url,
                style: &style,
                query: &query,
                testing: &testing,
                custom_profile,
                unfold: &unfold,
            }
            .build();
            // The tab style shows one group at a time: the profile's open group while it is
            // listed, else the first. Read here, so a queued publish never reopens an old tab.
            let opened = app
                .store
                .locked()
                .active()
                .and_then(|p| p.current_group.clone());
            let mut current = opened.unwrap_or_else(|| ui.get_current_group().to_string());
            if current != ui.get_current_group().as_str()
                && list.iter().any(|g| g.name.as_str() == current)
            {
                ui.set_current_group(current.clone().into());
            }
            if !list.iter().any(|g| g.name.as_str() == current) {
                current = list.first().map(|g| g.name.to_string()).unwrap_or_default();
                ui.set_current_group(current.clone().into());
            }
            ui.set_testing(testing.contains(&current));
            let dash: Vec<ProxyGroup> = groups
                .visible(mode)
                .iter()
                .map(|g| ProxyGroup {
                    name: g.name.as_str().into(),
                    kind: g.kind.as_str().into(),
                    now: g.now.as_str().into(),
                    count: g.all.len() as i32,
                    monogram: g
                        .name
                        .chars()
                        .next()
                        .map(String::from)
                        .unwrap_or_default()
                        .into(),
                    icon: g.picture().into(),
                    expanded: false,
                    testing: false,
                    nodes: ModelRc::default(),
                })
                .collect();
            if let Some(m) = requests_app::set_rows(ui.get_dash_groups(), dash) {
                ui.set_dash_groups(m);
            }
            let timed_out = groups
                .visible(mode)
                .iter()
                .filter(|g| {
                    let url = groups.test_url(&g.name, &test_url);
                    matches!(groups.shown_delay(&delays, &g.name, &url), -1 | -2)
                })
                .count();
            ui.set_dash_groups_timed_out(timed_out as i32);
            ui.set_proxies_hint(hint.into());
            let names: Vec<SharedString> = list.iter().map(|g| g.name.clone()).collect();
            if let Some(m) = requests_app::set_rows(ui.get_proxy_group_names(), names) {
                ui.set_proxy_group_names(m);
            }
            let shown = ui.get_proxy_groups();
            match shown.as_any().downcast_ref::<VecModel<ProxyGroup>>() {
                Some(model) => proxies::patch(model, list),
                None => ui.set_proxy_groups(ModelRc::new(VecModel::from(list))),
            }
            // `navigationItemsState`: the core's groups arrive on a feed that can land after
            // init, and an empty listing is not one yet, so the saved profiles keep the
            // 代理 item until the first groups do (FlClash 2abb4c0).
            ui.set_groups_loaded(!groups.groups.is_empty());
            ui.set_proxy_style(ProxyStyle {
                kind: style.kind,
                sort: style.sort,
                layout: style.layout,
                card: style.card,
                icon: style.icon,
                hide_timeout: style.hide_timeout,
            });
        });
    }

    /// `selectGroupProxy`: a selector takes the tapped proxy; a group that picks by itself
    /// takes it as a pin, and a tap on the pin lifts it.
    fn select_node(self: &Arc<Self>, group: String, node: String) {
        let groups = self.current_groups();
        let Some(g) = groups.groups.get(&group) else {
            return;
        };
        if !g.selectable() {
            return self.toast("当前代理组无法选中");
        }
        let next = if g.computed() && g.fixed == node {
            String::new()
        } else {
            node
        };
        // The Core's own `now`, not the saved pick, decides whether anything changes.
        let core_now = proxies::Groups::parse(&self.groups.locked())
            .groups
            .get(&group)
            .map(|r| r.now.clone());
        if !g.computed() && core_now.as_deref() == Some(next.as_str()) {
            self.set_selection(&group, Some(next));
            return;
        }
        let rollback = self.set_selection(&group, Some(next.clone()));
        let before = self.show_pick(&group, &next);
        let mine = {
            let mut picks = self.picks.locked();
            let pick = picks.entry(group.clone()).or_insert((0, rollback, before));
            pick.0 += 1;
            pick.0
        };
        self.spawn(move |app| {
            std::thread::sleep(SELECT_DEBOUNCE);
            let (rollback, before) = {
                let mut picks = app.picks.locked();
                if picks.get(&group).map(|p| p.0) != Some(mine) {
                    return;
                }
                match picks.remove(&group) {
                    Some((_, rollback, before)) => (rollback, before),
                    None => return,
                }
            };
            app.change_proxy(group, next, rollback, before);
        });
    }

    /// `updateCurrentSelectedMap`: the profile's pick, and the one a later start replays.
    fn set_selection(&self, group: &str, pick: Option<String>) -> Option<String> {
        let old = {
            let mut store = self.store.locked();
            let Some(id) = store.state.active.clone() else {
                return None;
            };
            let Some(p) = store.profile_mut(&id) else {
                return None;
            };
            let old = match &pick {
                Some(v) => p.selection.insert(group.to_string(), v.clone()),
                None => p.selection.remove(group),
            };
            store.save();
            old
        };
        if let Some(params) = self.last_apply.locked().as_mut() {
            match pick {
                Some(v) => params["selection"][group] = v.into(),
                None => {
                    if let Some(m) = params["selection"].as_object_mut() {
                        m.remove(group);
                    }
                }
            }
        }
        old
    }

    /// The tapped pick shows at once, before the Core takes it. Returns the group's
    /// `now` and `fixed` as they were.
    fn show_pick(self: &Arc<Self>, group: &str, pick: &str) -> Option<(Value, Value)> {
        let before = {
            let mut groups = self.groups.locked();
            let g = groups
                .get_mut("groups")
                .and_then(Value::as_array_mut)
                .and_then(|list| list.iter_mut().find(|g| g["name"] == group))?;
            let before = (g["now"].clone(), g["fixed"].clone());
            if g.get("fixed").is_some() {
                g["fixed"] = pick.into();
            }
            if !pick.is_empty() {
                g["now"] = pick.into();
            }
            before
        };
        *self.parsed_groups.locked() = None;
        self.publish_groups();
        Some(before)
    }

    /// A failed pick: the group shows what it had before the taps.
    fn unshow_pick(self: &Arc<Self>, group: &str, before: (Value, Value)) {
        {
            let mut groups = self.groups.locked();
            let Some(g) = groups
                .get_mut("groups")
                .and_then(Value::as_array_mut)
                .and_then(|list| list.iter_mut().find(|g| g["name"] == group))
            else {
                return;
            };
            let (now, fixed) = before;
            if !now.is_null() {
                g["now"] = now;
            }
            if !fixed.is_null() {
                g["fixed"] = fixed;
            }
        }
        *self.parsed_groups.locked() = None;
        self.publish_groups();
    }

    /// `changeProxy`: a failed pick goes back to the one before the taps.
    fn change_proxy(
        self: &Arc<Self>,
        group: String,
        next: String,
        rollback: Option<String>,
        before: Option<(Value, Value)>,
    ) {
        self.state_sync.locked().select_started(&group);
        let r = self
            .bridge()
            .and_then(|b| b.call("proxy.select", json!({"group": group, "proxy": next}), CALL));
        let seq = r.as_ref().ok().and_then(|r| r.get("seq")?.as_u64());
        let held = self.state_sync.locked().select_ended(&group, seq);
        self.write_state(held);
        self.sync_shared_state_soon();
        self.update_groups_debounce();
        let r = match r {
            Ok(r) => r,
            Err(e) => {
                self.app_log(
                    "error",
                    format!("changeProxy({group} -> {next}) failed: {e}"),
                );
                self.set_selection(&group, rollback);
                if let Some(before) = before {
                    self.unshow_pick(&group, before);
                }
                return self.toast(format!("切换代理失败，已恢复上一次的选择：{e}"));
            }
        };
        if r.get("changed").and_then(Value::as_bool) != Some(true) {
            return;
        }
        let close = self.store.locked().state.settings.general.close_connections;
        if let Ok(b) = self.bridge() {
            let _ = match close {
                true => b.call("connection.close", json!({"all": true}), CALL),
                false => b.call("network.reset", json!({}), CALL),
            };
        }
        self.route_picked();
        self.probe_ip();
    }

    /// `delayTestPageGroup`: the group's nodes the search shows, each measured once as
    /// the proxy it stands for.
    fn test_group(self: &Arc<Self>, group: String) {
        if !self.testing_groups.locked().insert(group.clone()) {
            return;
        }
        let targets = {
            let groups = self.current_groups();
            let query = self.proxy_query.locked().clone();
            let fallback = profile::test_url(&self.store.locked().state.settings);
            proxies::targets(&groups, &group, &query, &fallback)
        };
        self.run_delays(targets, Some(group));
    }

    /// `proxyDelayTest`: the one card's delay.
    fn test_node(self: &Arc<Self>, group: String, node: String) {
        let targets = {
            let groups = self.current_groups();
            let fallback = profile::test_url(&self.store.locked().state.settings);
            proxies::resolve(&groups, &[node], &groups.test_url(&group, &fallback))
        };
        self.run_delays(targets, None);
    }

    /// `_runDelayTests`: one proxy by `delay.test`, more by `delay.run` per URL in turn.
    /// A test that fails or is cut off leaves the delay it had.
    fn run_delays(self: &Arc<Self>, targets: Vec<proxies::Target>, group: Option<String>) {
        let before: HashMap<String, Option<i32>> = {
            let mut delays = self.delays.locked();
            targets
                .iter()
                .map(|t| {
                    let old = delays.insert(t.key.clone(), proxies::DELAY_QUEUED);
                    (t.key.clone(), old.filter(|d| *d > proxies::DELAY_RUNNING))
                })
                .collect()
        };
        self.publish_groups();
        let timeout = self
            .store
            .locked()
            .state
            .settings
            .general
            .delay_test_timeout
            .max(1) as u64;
        let epoch = self.delay_epoch.load(Ordering::SeqCst);
        self.spawn(move |app| {
            if targets.len() == 1 {
                app.run_delay_test(&targets[0], timeout, epoch);
            } else {
                for batch in proxies::by_url(targets) {
                    let _turn = app.delay_runs.locked();
                    if app.delay_epoch.load(Ordering::SeqCst) != epoch
                        || !app.run_delay_batch(&batch, timeout, epoch)
                    {
                        break;
                    }
                }
            }
            if app.delay_epoch.load(Ordering::SeqCst) != epoch {
                return;
            }
            {
                let mut delays = app.delays.locked();
                for (key, old) in before {
                    if delays
                        .get(&key)
                        .is_some_and(|d| *d <= proxies::DELAY_RUNNING)
                    {
                        match old {
                            Some(d) => delays.insert(key, d),
                            None => delays.remove(&key),
                        };
                    }
                }
            }
            if let Some(g) = &group {
                app.testing_groups.locked().remove(g);
            }
            app.resort_delays();
            app.publish_groups();
        });
    }

    /// `sortNum`: delays as of the last finished test, so cards move once nothing measures.
    fn resort_delays(&self) {
        if !self.testing_groups.locked().is_empty() {
            return;
        }
        let delays = self.delays.locked().clone();
        if proxies::settled(&delays) {
            *self.sorted_delays.locked() = delays;
        }
    }

    pub(crate) fn resort_delays_soon(self: &Arc<Self>) {
        core_feeds_app::debounce(self, "resort-delays", Duration::from_secs(1), |app| {
            app.resort_delays();
            app.publish_groups();
        });
    }

    fn set_delay(&self, key: String, value: i64, epoch: u64) {
        let value = value as i32;
        let mut delays = self.delays.locked();
        if self.delay_epoch.load(Ordering::SeqCst) == epoch {
            delays.insert(key, value);
        }
    }

    fn run_delay_test(self: &Arc<Self>, t: &proxies::Target, timeout: u64, epoch: u64) {
        self.delays
            .locked()
            .insert(t.key.clone(), proxies::DELAY_RUNNING);
        self.publish_groups();
        let bridge = match self.bridge() {
            Ok(b) => b,
            Err(_) => return self.toast_error("测速失败：未连接到内核"),
        };
        let r = bridge.call(
            "delay.test",
            json!({"proxy": t.name, "url": t.url, "timeout": timeout}),
            DELAY_TEST_GUARD,
        );
        match r {
            Ok(r) => match r.get("value").and_then(Value::as_i64) {
                Some(v) => self.set_delay(t.key.clone(), v, epoch),
                None => self.app_log("warning", format!("测速 {} 的结果缺少延迟值", t.name)),
            },
            Err(_) if self.delay_epoch.load(Ordering::SeqCst) != epoch => {}
            Err(_) if bridge.is_closed() => self.toast_error("测速中内核断开"),
            Err(e) if e.ends_with("超时") => self.toast_error("测速超时"),
            Err(e) => self.toast_error(format!("测速失败：{e}")),
        }
    }

    /// `_runDelayGroup`: one `delay.run` on the batch's URL, at most
    /// `maxConcurrentDelayTests` at once, the page redrawn at most every render throttle.
    fn run_delay_batch(
        self: &Arc<Self>,
        batch: &[proxies::Target],
        timeout: u64,
        epoch: u64,
    ) -> bool {
        let Ok(bridge) = self.bridge() else {
            return false;
        };
        let width = batch.len().min(MAX_CONCURRENT_DELAY_TESTS);
        {
            let mut delays = self.delays.locked();
            for t in &batch[..width] {
                delays.insert(t.key.clone(), proxies::DELAY_RUNNING);
            }
        }
        self.publish_groups_soon();
        let url = batch[0].url.clone();
        let queued: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(
            batch[width..].iter().map(|t| t.key.clone()).collect(),
        ));
        let (done_tx, done_rx) = std::sync::mpsc::channel::<bool>();
        let ended_tx = Mutex::new(done_tx.clone());
        let done_tx = Mutex::new(done_tx);
        let weak = Arc::downgrade(self);
        let key_url = url.clone();
        let watch = bridge.watch_ending(
            "delay.run",
            json!({
                "proxies": batch.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
                "url": url,
                "timeout": timeout,
                "concurrency": width,
                "maxBatchMs": 100,
            }),
            Box::new(move |e| {
                let Some(app) = weak.upgrade() else { return };
                match e.get("type").and_then(Value::as_str) {
                    Some("result") => {
                        let name = e.get("name").and_then(Value::as_str).unwrap_or("");
                        match e.get("value").and_then(Value::as_i64) {
                            Some(v) => app.set_delay(proxies::delay_key(&key_url, name), v, epoch),
                            None => app.app_log("warning", format!("测速 {name} 的结果缺少延迟值")),
                        }
                        if let Some(next) = queued.locked().pop_front() {
                            app.set_delay(next, proxies::DELAY_RUNNING.into(), epoch);
                        }
                        app.publish_groups_soon();
                    }
                    Some("done") => {
                        let _ = done_tx.locked().send(true);
                    }
                    _ => {}
                }
            }),
            Box::new(move || {
                let _ = ended_tx.locked().send(false);
            }),
        );
        let Ok(watch) = watch else {
            return !bridge.is_closed();
        };
        let rounds = batch.len().div_ceil(width) as u64;
        let guard = Duration::from_millis(timeout * rounds * 2 + 5000);
        let deadline = std::time::Instant::now() + guard;
        let mut outcome = None;
        while !bridge.is_closed() {
            let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) else {
                break;
            };
            if let Ok(done) = done_rx.recv_timeout(left.min(Duration::from_secs(1))) {
                outcome = Some(done);
                break;
            }
        }
        bridge.unwatch(watch);
        let current = self.delay_epoch.load(Ordering::SeqCst) == epoch;
        if bridge.is_closed() {
            self.app_log("warning", format!("测速 {url} 时内核断开"));
            if current {
                self.toast_error("测速中内核断开");
            }
            return false;
        }
        let (why, toast) = match outcome {
            Some(true) => return true,
            Some(false) => ("失败", "测速失败"),
            None => ("超出时限", "测速超时"),
        };
        self.app_log("warning", format!("测速 {url} {why}"));
        if current {
            self.toast_error(toast);
        }
        outcome.is_some()
    }

    fn set_proxy_style(self: &Arc<Self>, key: &str, value: i32) {
        {
            let mut store = self.store.locked();
            let s = &mut store.state.settings.proxies;
            match key {
                "kind" => s.kind = value,
                "sort" => s.sort = value,
                "layout" => s.layout = value,
                "card" => s.card = value,
                "icon" => s.icon = value,
                "hide" => s.hide_timeout = value != 0,
                _ => return,
            }
            store.save();
        }
        self.publish_groups();
    }

    /// The list style's unfold toggle (`unfoldSet`).
    fn toggle_group(self: &Arc<Self>, group: String) {
        {
            let mut store = self.store.locked();
            let Some(id) = store.state.active.clone() else {
                return;
            };
            let Some(p) = store.profile_mut(&id) else {
                return;
            };
            if let Some(i) = p.unfold.iter().position(|g| *g == group) {
                p.unfold.remove(i);
            } else {
                p.unfold.push(group);
            }
            store.save();
        }
        self.publish_groups();
    }

    /// `updateCurrentGroupName`: the open tab is kept with the profile.
    fn group_opened(self: &Arc<Self>, group: String) {
        let mut store = self.store.locked();
        let Some(id) = store.state.active.clone() else {
            return;
        };
        let Some(p) = store.profile_mut(&id) else {
            return;
        };
        if group.is_empty() || p.current_group.as_deref() == Some(group.as_str()) {
            return;
        }
        p.current_group = Some(group);
        store.save_later();
    }

    fn search_proxies(self: &Arc<Self>, query: String) {
        let cleared = query.trim().is_empty();
        *self.proxy_query.locked() = query;
        if cleared {
            self.publish_groups();
        } else {
            let wait = core_feeds_app::SEARCH_DEBOUNCE;
            core_feeds_app::debounce(self, "proxy-search", wait, |app| app.publish_groups());
        }
    }
}

/// Where the selected card of a group sits in the proxies list, from the top of its
/// content, by the same measures the page lays the list out with; -1 when none is.
fn locate_offset(ui: &AppWindow, group: &str) -> f32 {
    let groups: Vec<proxies::Placed> = ui
        .get_proxy_groups()
        .iter()
        .map(|g| proxies::Placed {
            selected: g.nodes.iter().position(|n| n.selected),
            count: g.nodes.row_count(),
            expanded: g.expanded,
            name: g.name.to_string(),
        })
        .collect();
    proxies::locate(
        &groups,
        group,
        ui.get_proxy_style().kind == 0,
        ui.get_proxy_columns().max(1) as usize,
        ui.get_proxy_group_columns().max(1) as usize,
        ui.get_proxy_card_height(),
    )
    .unwrap_or(-1.0)
}

/// Builds the window, starts the shell connection and runs the event loop until the
/// activity goes away.
pub fn run(home: PathBuf) -> Result<(), slint::PlatformError> {
    let (ui, app) = wire(home)?;
    // Pages open and close in motion; the headless window keeps them still.
    ui.set_page_motion(true);
    app.begin_boot();
    let a = app.clone();
    std::thread::Builder::new()
        .name("ui-connect".into())
        .spawn(move || {
            panics::keep_running(
                || a.alive.load(Ordering::SeqCst),
                || a.clone().connect_loop(),
            )
        })
        .map_err(|e| slint::PlatformError::Other(e.to_string()))?;

    let a = app.clone();
    std::thread::Builder::new()
        .name("ui-auto-update".into())
        .spawn(move || {
            panics::keep_running(
                || a.alive.load(Ordering::SeqCst),
                || a.clone().auto_update_loop(),
            )
        })
        .map_err(|e| slint::PlatformError::Other(e.to_string()))?;

    activity::set_ui(&ui);
    ui.global::<Haptics>().on_tick(activity::haptic);
    let _closing = Closing(app);
    ui.run()
}

/// Ends the background loops and the Core link when the window's run ends, a panic included.
struct Closing(Arc<App>);

impl Drop for Closing {
    fn drop(&mut self) {
        self.0.alive.store(false, Ordering::SeqCst);
        self.0.nudge();
        if let Some(b) = self.0.bridge.locked().take() {
            b.close();
        }
    }
}

/// The window wired over the store in [home] with no shell connection, for tests.
#[doc(hidden)]
pub fn headless(home: PathBuf) -> Result<AppWindow, slint::PlatformError> {
    wire(home).map(|(ui, _)| ui)
}

fn wire(home: PathBuf) -> Result<(AppWindow, Arc<App>), slint::PlatformError> {
    let ui = AppWindow::new()?;
    let store = Store::open(&home);
    profile::load_host_credential(&store.dir);
    let settings = store.state.settings.clone();
    let app = Arc::new(App {
        ui: ui.as_weak(),
        home,
        store: Mutex::new(store),
        bridge: Mutex::new(None),
        pending_bridge: Mutex::new(None),
        alive: AtomicBool::new(true),
        nudge: (Mutex::new(()), Condvar::new()),
        configured: AtomicBool::new(false),
        imports: AtomicU64::new(0),
        last_apply: Mutex::new(None),
        applied_digest: Mutex::new(None),
        last_push: Mutex::new(Duration::ZERO),
        applies: profile::ApplyTurns::default(),
        force_apply: AtomicBool::new(false),
        run_state: Mutex::new("OFFLINE".into()),
        groups: Mutex::new(Value::Null),
        parsed_groups: Mutex::new(None),
        picks: Mutex::new(HashMap::new()),
        delays: Mutex::new(HashMap::new()),
        sorted_delays: Mutex::new(HashMap::new()),
        testing_groups: Mutex::new(HashSet::new()),
        delay_epoch: AtomicU64::new(0),
        delay_runs: Mutex::new(()),
        icons_scheduled: AtomicBool::new(false),
        proxy_query: Mutex::new(String::new()),
        traffic_up: Mutex::new(VecDeque::new()),
        traffic_down: Mutex::new(VecDeque::new()),
        peaks: Mutex::new((0, 0)),
        started_at: Mutex::new(None),
        ip_seq: AtomicU64::new(0),
        busy: Mutex::new(HashSet::new()),
        pending_links: Mutex::new(VecDeque::new()),
        queued_confirms: Mutex::new(VecDeque::new()),
        rerun: Mutex::new(HashMap::new()),
        pending_logs: Mutex::new(Vec::new()),
        logs: Mutex::new(logs_app::LogsState::default()),
        services: Mutex::new(dash_app::Services::default()),
        dash_layout: Mutex::new((false, 2, false)),
        dash_heights: Mutex::new(Vec::new()),
        dash_table: Mutex::new(dash_app::DashTable::default()),
        live: Mutex::new(live_app::Live::default()),
        update: Mutex::new(update_app::Download::default()),
        logs_scheduled: AtomicBool::new(false),
        toast_seq: AtomicU64::new(0),
        last_id: Mutex::new(0),
        pending_key: Mutex::new(None),
        sort_order: Mutex::new(Vec::new()),
        req: Mutex::new(requests_view::ReqState::default()),
        http_reading: AtomicBool::new(false),
        core_home: Mutex::new(PathBuf::new()),
        geo_busy: Mutex::new(HashSet::new()),
        geo_manual: Mutex::new(HashSet::new()),
        edges: Mutex::new(None),
        app_version: Mutex::new(String::new()),
        logo_taps: Mutex::new((0, None)),
        started_once: AtomicBool::new(false),
        resume_on_restart: AtomicBool::new(false),
        vpn_starting: AtomicBool::new(false),
        start_cancels: AtomicU64::new(0),
        vpn_start_sent: AtomicBool::new(false),
        vpn_stops: AtomicU64::new(0),
        boot: Mutex::new(boot_guard::Decision::default()),
        boot_pending: Mutex::new(None),
        init_bridge: Mutex::new(None),
        streams: Mutex::new(Vec::new()),
        in_background: AtomicBool::new(false),
        inspected: Mutex::new(None),
        traffic_watch: Mutex::new(None),
        log_watch: Mutex::new(None),
        request_watch: Mutex::new(Vec::new()),
        counters_watch: Mutex::new(None),
        counters_wanted: AtomicBool::new(false),
        events_watch: Mutex::new(None),
        routes: Mutex::new(Default::default()),
        traffic_at: Mutex::new(None),
        ages_minute: AtomicU64::new(0),
        debounces: Mutex::new(HashMap::new()),
        groups_flush: AtomicBool::new(false),
        state_sync: Mutex::new(state_sync::StateSync::default()),
        running_vpn: Mutex::new(None),
        shown_vpn: Mutex::new(None),
        synced_state: Mutex::new(None),
        toast_action: Mutex::new(None),
        toast_link: Mutex::new(String::new()),
        toasts: Mutex::new(Toasts::default()),
        throttled: Mutex::new(HashMap::new()),
    });

    let weak = Arc::downgrade(&app);
    store::on_write_failure(move |text| {
        if let Some(app) = weak.upgrade() {
            app.app_log("error", text);
        }
    });
    app.bind_init_error(&ui);
    apply_theme(&ui, &settings);
    ui.set_mode(settings.mode);
    ui.set_logs(ModelRc::new(VecModel::<LogItem>::default()));
    app.refresh_profiles();

    let a = app.clone();
    let w = ui.as_weak();
    ui.on_window_resized(move || {
        if let Some(ui) = w.upgrade() {
            a.fit_edges(&ui);
        }
        a.publish_settings();
    });
    let a = app.clone();
    ui.on_toggle_vpn(move || a.toggle_vpn());
    let a = app.clone();
    ui.on_toast_tapped(move || a.toast_tapped());
    let a = app.clone();
    ui.on_toast_dismissed(move || a.toast_dismissed());
    let a = app.clone();
    ui.on_set_mode(move |m| a.set_mode(m));
    let a = app.clone();
    ui.on_import_links(move |label, text, key, batch| {
        a.import_links(label.into(), text.into(), key.into(), batch)
    });
    let a = app.clone();
    let w = ui.as_weak();
    ui.on_link_batch_edited(move |text| {
        if let Some(ui) = w.upgrade() {
            ui.set_link_batch_tip(a.link_batch_edited(&text).into());
        }
    });
    let a = app.clone();
    ui.on_add_file(move || a.add_file());
    let a = app.clone();
    ui.on_add_from_qr(move || a.add_from_qr());
    let a = app.clone();
    ui.on_send_from_phone(move || a.send_from_phone());
    let a = app.clone();
    ui.on_qr_closed(move || a.qr_closed());
    let a = app.clone();
    ui.on_age_submit(move |key| a.age_key_given(key.into()));
    let a = app.clone();
    ui.on_update_profile(move |id| a.update_profile(id.into()));
    let a = app.clone();
    ui.on_update_all(move || a.update_all());
    let a = app.clone();
    ui.on_select_profile(move |id| a.select_profile(id.into()));
    let a = app.clone();
    ui.on_delete_profile(move |id| a.ask_delete(id.into()));
    let a = app.clone();
    ui.on_edit_profile(move |id| a.open_edit(id.into()));
    let a = app.clone();
    let w = ui.as_weak();
    ui.on_edit_save(move || {
        if let Some(ui) = w.upgrade() {
            a.request_edit_save(edit_form(&ui));
        }
    });
    let a = app.clone();
    let w = ui.as_weak();
    ui.on_edit_file(move || {
        if let Some(ui) = w.upgrade() {
            a.edit_file(ui.get_edit_id().into(), ui.get_edit_file_changed());
        }
    });
    let a = app.clone();
    ui.on_upload_file(move || a.upload_file());
    let a = app.clone();
    let w = ui.as_weak();
    ui.on_profile_editor_back(move |text| {
        let title = w
            .upgrade()
            .map(|ui| ui.get_editor_title())
            .unwrap_or_default();
        a.profile_editor_back(title.into(), text.into());
    });
    let a = app.clone();
    let w = ui.as_weak();
    ui.on_edit_back(move || {
        let changed = w.upgrade().is_some_and(|ui| ui.get_edit_file_changed());
        a.edit_back(changed);
    });
    let a = app.clone();
    let w = ui.as_weak();
    ui.on_editor_save(move |text| {
        let parent = w
            .upgrade()
            .filter(|ui| ui.get_profiles_page() == "preview" && !ui.get_editor_readonly())
            .map(|ui| ui.get_editor_parent());
        if !a.provider_editor_save(&parent.unwrap_or_default(), &text)
            && !a.group_yaml_save(&text)
            && !a.rules_yaml_save(&text)
            && !a.override_yaml_save(&text, true)
        {
            a.save_editor(text.into());
        }
    });
    let a = app.clone();
    let w = ui.as_weak();
    ui.on_tools_editor_save(move |text| {
        let title = w.upgrade().map(|ui| ui.get_tools_editor_title());
        a.tools_editor_save(text.into(), title.unwrap_or_default().into());
    });
    let a = app.clone();
    let w = ui.as_weak();
    ui.on_tools_editor_back(move |text| {
        let title = w.upgrade().map(|ui| ui.get_tools_editor_title());
        a.tools_editor_back(text.into(), title.unwrap_or_default().into());
    });
    let a = app.clone();
    ui.on_preview_profile(move |id| a.preview(id.into()));
    let a = app.clone();
    ui.on_copy_link(move |id| a.copy_link(id.into()));
    let a = app.clone();
    ui.on_show_qr(move |id| a.show_qr(id.into()));
    let a = app.clone();
    ui.on_export_profile(move |id| a.export_file(id.into()));
    let a = app.clone();
    ui.on_open_sort(move || a.open_sort());
    let a = app.clone();
    ui.on_sort_move(move |i, d| a.sort_move(i, d));
    let a = app.clone();
    ui.on_sort_save(move || a.sort_save());
    let a = app.clone();
    let w = ui.as_weak();
    ui.on_confirm_answer(move |action, arg, yes| {
        if action.as_str() == "install-config" {
            let mut links = a.pending_links.locked();
            if links.front().is_some_and(|u| u.as_str() == arg.as_str()) {
                links.pop_front();
            }
        }
        if let Some(ui) = w.upgrade() {
            a.confirmed(action.into(), arg.into(), yes, edit_form(&ui));
        }
        a.next_link();
    });
    let a = app.clone();
    ui.on_confirm_dismissed(move || a.next_link());
    let a = app.clone();
    ui.on_edit_dashboard(move |action, widget| a.edit_dashboard(&action, &widget));
    let a = app.clone();
    ui.on_refresh_ip(move || a.probe_outbound_ip(true));
    let a = app.clone();
    ui.on_copy_text(move |text| {
        let text = text.to_string();
        a.spawn(move |app| {
            match app
                .shell_bridge()
                .and_then(|b| b.shell("clipboard.set", json!({"text": text}), CALL))
            {
                Ok(_) => app.toast("复制成功"),
                Err(e) => app.toast(e),
            }
        });
    });
    app.publish_dashboard_widgets();
    let a = app.clone();
    ui.on_open_group(move |g| {
        a.group_opened(g.into());
        a.publish_groups();
    });
    let a = app.clone();
    ui.on_select_node(move |g, n| a.select_node(g.into(), n.into()));
    let a = app.clone();
    ui.on_test_group(move |g| a.test_group(g.into()));
    let a = app.clone();
    ui.on_test_node(move |g, n| a.test_node(g.into(), n.into()));
    let a = app.clone();
    ui.on_toggle_group(move |g| a.toggle_group(g.into()));
    let a = app.clone();
    ui.on_group_opened(move |g| a.group_opened(g.into()));
    let a = app.clone();
    ui.on_proxy_style_changed(move |k, v| a.set_proxy_style(&k, v));
    let a = app.clone();
    ui.on_search_proxies(move |q| a.search_proxies(q.into()));
    let w = ui.as_weak();
    ui.on_locate(move |group| {
        let Some(ui) = w.upgrade() else { return 0.0 };
        locate_offset(&ui, &group)
    });
    let a = app.clone();
    let w = ui.as_weak();
    ui.on_motion_hold(move |moving| {
        if let Some(ui) = w.upgrade() {
            a.motion_hold(&ui, false, moving);
        }
    });
    let a = app.clone();
    let w = ui.as_weak();
    ui.on_scroll_hold(move |moving| {
        if let Some(ui) = w.upgrade() {
            a.motion_hold(&ui, true, moving);
        }
    });
    let a = app.clone();
    ui.on_tab_changed(move |tab| {
        // Tabs follow FlClash's mobile bar: 0 dashboard, 1 proxies, 2 profiles, 3 tools.
        // Groups come from `proxy.watch` and the actions that change them, as FlClash's
        // `updateGroupsDebounce`; the tab asks only when none have arrived yet.
        if tab == 1 && a.no_groups_yet() {
            a.update_groups_debounce();
        }
    });
    app.bind_app_icons(&ui);
    app.bind_net_images(&ui);
    app.bind_editor(&ui);
    app.bind_logs(&ui);
    app.bind_dashboard(&ui);
    app.bind_live(&ui);
    let a = app.clone();
    ui.on_dash_layout(move |wide, columns, shown| a.dash_layout_changed(wide, columns, shown));
    app.bind_theme(&ui);
    app.bind_requests(&ui);
    app.bind_settings(&ui);
    app.bind_access(&ui);
    app.bind_custom_profile(&ui);
    app.bind_profile_more(&ui);
    app.bind_extend(&ui);
    app.bind_backup(&ui);
    streams_app::start_ticker(&app, &ui);
    let a = app.clone();
    ui.on_page_shown(move || {
        let app = a.clone();
        a.ui(move |ui| app.tick_requests(&ui));
    });

    Ok((ui, app))
}

/// Whether the profile in use is a custom one, which a renamed provider reaches.
fn active_custom(state: &store::State) -> bool {
    state
        .profiles
        .iter()
        .any(|p| Some(p.id.as_str()) == state.active.as_deref() && p.is_custom())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_jobs_keep_order_and_the_latest_of_a_key() {
        let mut hold = UiHold {
            since: None,
            scroll_since: None,
            jobs: Vec::new(),
            flushing: false,
        };
        for key in [Some("groups"), None, Some("traffic"), Some("groups"), None] {
            hold.push(key, Box::new(|_: AppWindow| {}));
        }
        let keys: Vec<_> = hold.jobs.iter().map(|(k, _)| *k).collect();
        assert_eq!(keys, [None, Some("traffic"), Some("groups"), None]);
    }

    #[test]
    fn speeds_read_like_flclash() {
        assert_eq!(speed(512), "512 B/s");
        assert_eq!(speed(1536), "1.5 KB/s");
        assert_eq!(speed(0), "0 B/s");
        assert_eq!(size(3 * 1048576), "3 MB");
        assert_eq!(size(2048), "2 KB");
        assert_eq!(size(1 << 40), "1 TB");
        assert_eq!(size(1024 * 1024 - 1), "1024 KB");
    }
}
