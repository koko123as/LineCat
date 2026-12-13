//! The requests and resources pages' side of `App`: the Core's streams they read, the calls
//! they make (FlClash: lib/core/api/rpc_core_api.dart) and what they publish to the window.

use crate::core_feeds_app::PatchRun;
use crate::keyed_rows::{self, Change};
use crate::now_ms;
use crate::panics::LockExt;
use crate::requests_view::{self, Ctx, ShownBody, CONNECTIONS, DNS, HTTP};
use crate::{
    http_body, http_capture, profile, resources, store, ActionItem, App, AppWindow, ConditionLine,
    DetailRow, DetailSection, RecordRow, ReqDetail, ResourceItem, CALL,
};
use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::{BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

/// An image body larger than this shows by its bytes alone.
const MAX_PREVIEW_PIXELS: u64 = 4 << 20;
/// `Debouncer`'s default, which `updateConfigDebounce` uses.
const PATCH_DEBOUNCE: Duration = Duration::from_millis(600);
/// `renderThrottleDuration`: a poll's rows land this long after it, the polls between merged.
const RENDER_THROTTLE: Duration = Duration::from_millis(300);

/// `StaggeredNotifier(perFrame: 4)`: rows whose figures alone changed, written per frame.
const TRAFFIC_PER_FRAME: usize = 4;

type TrafficQueue = (ModelRc<RecordRow>, VecDeque<(usize, RecordRow)>);

thread_local! {
    static PUBLISH_TIMER: slint::Timer = slint::Timer::default();
    static TRAFFIC_TIMER: slint::Timer = slint::Timer::default();
    static TRAFFIC: RefCell<Option<TrafficQueue>> = const { RefCell::new(None) };
}
/// The selection read failure last logged by a poll; a read that works clears it.
static SELECTION_LOGGED: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

fn shown_body(raw: &http_body::Raw, content_type: &str) -> ShownBody {
    let content = http_body::read(raw, content_type);
    let image = if content.kind == http_body::Kind::Image {
        crate::app_icons::decode_png_within(&content.bytes, MAX_PREVIEW_PIXELS)
    } else {
        None
    };
    ShownBody {
        content: Ok(content),
        image,
    }
}

/// The hex page's lines, each formatted only when the list asks for it.
struct HexLines {
    bytes: Arc<Vec<u8>>,
    per_line: usize,
}

impl Model for HexLines {
    type Data = SharedString;

    fn row_count(&self) -> usize {
        self.bytes.len().div_ceil(self.per_line)
    }

    fn row_data(&self, row: usize) -> Option<SharedString> {
        (row < self.row_count())
            .then(|| http_body::hex_line(&self.bytes, row * self.per_line, self.per_line).into())
    }

    fn model_tracker(&self) -> &dyn slint::ModelTracker {
        &()
    }
}

fn hex_lines(bytes: Arc<Vec<u8>>, columns: usize) -> ModelRc<SharedString> {
    let columns = if columns == 0 { usize::MAX } else { columns };
    let per_line = http_body::hex_per_line(bytes.len(), columns);
    ModelRc::new(HexLines { bytes, per_line })
}

/// The device zone's offset from UTC, in seconds, now.
pub(crate) fn utc_offset(ms: i64) -> i64 {
    let t = (ms / 1000) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&t, &mut tm) }.is_null() {
        return 0;
    }
    tm.tm_gmtoff as i64
}

fn res_syncing() -> &'static std::sync::Mutex<std::collections::BTreeSet<String>> {
    static S: std::sync::OnceLock<std::sync::Mutex<std::collections::BTreeSet<String>>> =
        std::sync::OnceLock::new();
    S.get_or_init(Default::default)
}

type ResKey = (u64, BTreeSet<String>, BTreeSet<String>);

static RES_KEY: std::sync::Mutex<Option<ResKey>> = std::sync::Mutex::new(None);
static RES_SEQ: AtomicU64 = AtomicU64::new(0);
static RES_SHOWN: AtomicU64 = AtomicU64::new(0);
// A row's long-press menu is open: the list rows stay as they are until it closes, so the
// lifted row keeps showing the record the menu was opened for (`set_rows` swaps rows in
// place by index). `ROWS_HELD` notes that an update came meanwhile.
static ROW_MENU: AtomicBool = AtomicBool::new(false);
static ROWS_HELD: AtomicBool = AtomicBool::new(false);

fn rows_held(ui: &AppWindow) -> bool {
    if ROW_MENU.load(Ordering::SeqCst) && ui.get_req_actions_open() {
        ROWS_HELD.store(true, Ordering::SeqCst);
        true
    } else {
        false
    }
}

struct Resources {
    items: Vec<ResourceItem>,
    icon_sets: Vec<ResourceItem>,
    rule_sets: Vec<ResourceItem>,
    scripts: Vec<ResourceItem>,
    modules: Vec<ResourceItem>,
    auto: bool,
    interval: SharedString,
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

/// Swaps a list model's rows in place, so a list keeps its scroll as rows change.
pub(crate) fn set_rows<T: Clone + PartialEq + 'static>(
    current: ModelRc<T>,
    rows: Vec<T>,
) -> Option<ModelRc<T>> {
    match current.as_any().downcast_ref::<VecModel<T>>() {
        Some(vec) => {
            if vec.row_count() == rows.len() {
                for (i, r) in rows.into_iter().enumerate() {
                    if vec.row_data(i).as_ref() != Some(&r) {
                        vec.set_row_data(i, r);
                    }
                }
            } else {
                vec.set_vec(rows);
            }
            None
        }
        None => Some(model(rows)),
    }
}

/// Whether two models hold equal rows, whatever model each is.
pub(crate) fn same_model<T: Clone + PartialEq + 'static>(a: &ModelRc<T>, b: &ModelRc<T>) -> bool {
    a.row_count() == b.row_count() && a.iter().zip(b.iter()).all(|(x, y)| x == y)
}

fn row_key(r: &RecordRow) -> (bool, i32, SharedString) {
    if r.header {
        (true, 0, r.label.clone())
    } else {
        (false, r.id, SharedString::new())
    }
}

/// `identical(details)`: a row whose labels read the same keeps the old label model, so only
/// rows that really changed are written; one where only the figures changed is minor.
fn compare_record(was: &RecordRow, now: &mut RecordRow) -> Change {
    if same_model(&was.labels, &now.labels) {
        now.labels = was.labels.clone();
    }
    if was == now {
        return Change::Same;
    }
    let figures = RecordRow {
        top: was.top.clone(),
        top_strong: was.top_strong,
        top_tone: was.top_tone,
        bottom: was.bottom.clone(),
        ..now.clone()
    };
    if figures == *was {
        Change::Minor
    } else {
        Change::Major
    }
}

/// Lays the request rows over the list by key: new rows inserted, gone ones removed, changed
/// ones written, figures-only changes a few a frame.
fn set_record_rows(ui: &AppWindow, rows: Vec<RecordRow>) {
    TRAFFIC.with(|t| t.borrow_mut().take());
    let current = ui.get_req_rows();
    let Some(vec) = current.as_any().downcast_ref::<VecModel<RecordRow>>() else {
        ui.set_req_rows(model(rows));
        return;
    };
    let minor = keyed_rows::patch(vec, rows, row_key, compare_record);
    if minor.is_empty() {
        return;
    }
    TRAFFIC.with(|t| *t.borrow_mut() = Some((current.clone(), minor.into())));
    write_traffic();
    TRAFFIC_TIMER.with(|t| {
        if !t.running() {
            t.start(
                slint::TimerMode::Repeated,
                Duration::from_millis(16),
                write_traffic,
            );
        }
    });
}

fn write_traffic() {
    let more = TRAFFIC.with(|t| {
        let mut queue = t.borrow_mut();
        let Some((rows, waiting)) = queue.as_mut() else {
            return false;
        };
        if ROW_MENU.load(Ordering::SeqCst) {
            *queue = None;
            return false;
        }
        if let Some(vec) = rows.as_any().downcast_ref::<VecModel<RecordRow>>() {
            for (i, row) in waiting.drain(..waiting.len().min(TRAFFIC_PER_FRAME)) {
                if vec
                    .row_data(i)
                    .is_some_and(|r| row_key(&r) == row_key(&row))
                {
                    vec.set_row_data(i, row);
                }
            }
        }
        let more = !waiting.is_empty();
        if !more {
            *queue = None;
        }
        more
    });
    if !more {
        TRAFFIC_TIMER.with(|t| t.stop());
    }
}

fn same_conditions(shown: &ModelRc<ConditionLine>, lines: &[ConditionLine]) -> bool {
    shown.row_count() == lines.len()
        && shown.iter().zip(lines).all(|(a, b)| {
            a.label == b.label
                && a.rows.row_count() == b.rows.row_count()
                && a.rows
                    .iter()
                    .zip(b.rows.iter())
                    .all(|(x, y)| same_model(&x.items, &y.items))
        })
}

fn same_detail_head(a: &ReqDetail, b: &ReqDetail) -> bool {
    a.has == b.has
        && a.loading == b.loading
        && a.sheet_title == b.sheet_title
        && a.well == b.well
        && a.app == b.app
        && a.service == b.service
        && a.well_label == b.well_label
        && a.title == b.title
        && a.subtitle == b.subtitle
        && a.closable == b.closable
        && a.menu == b.menu
        && a.tab == b.tab
        && a.empty == b.empty
        && a.hint == b.hint
        && same_model(&a.labels, &b.labels)
        && same_model(&a.tabs, &b.tabs)
        && a.sections.row_count() == b.sections.row_count()
}

fn same_section_head(a: &DetailSection, b: &DetailSection) -> bool {
    a.title == b.title
        && a.caption == b.caption
        && a.plain == b.plain
        && a.footer == b.footer
        && a.rows.row_count() == b.rows.row_count()
        && a.rows
            .as_any()
            .downcast_ref::<VecModel<DetailRow>>()
            .is_some()
}

/// `select((log) => log[id])`: the shown detail is patched row by row; returns the detail to
/// set whole when its head or layout changed.
fn patch_detail(shown: &ReqDetail, detail: ReqDetail) -> Option<ReqDetail> {
    if !same_detail_head(shown, &detail) {
        return Some(detail);
    }
    let pairs: Vec<(DetailSection, DetailSection)> =
        shown.sections.iter().zip(detail.sections.iter()).collect();
    if !pairs.iter().all(|(a, b)| same_section_head(a, b)) {
        return Some(detail);
    }
    for (was, now) in pairs {
        let Some(rows) = was.rows.as_any().downcast_ref::<VecModel<DetailRow>>() else {
            continue;
        };
        for (i, mut row) in now.rows.iter().enumerate() {
            let Some(old) = rows.row_data(i) else {
                continue;
            };
            if same_model(&old.labels, &row.labels) {
                row.labels = old.labels.clone();
            }
            if old != row {
                rows.set_row_data(i, row);
            }
        }
    }
    None
}

fn show_resources(ui: &AppWindow, r: Resources) {
    ui.set_res_updating(
        r.items
            .iter()
            .chain(&r.icon_sets)
            .chain(&r.rule_sets)
            .chain(&r.scripts)
            .chain(&r.modules)
            .any(|i| i.busy),
    );
    ui.set_res_auto(r.auto);
    ui.set_res_interval(r.interval);
    if rows_held(ui) {
        return;
    }
    if let Some(m) = set_rows(ui.get_res_items(), r.items) {
        ui.set_res_items(m);
    }
    if let Some(m) = set_rows(ui.get_res_icon_sets(), r.icon_sets) {
        ui.set_res_icon_sets(m);
    }
    if let Some(m) = set_rows(ui.get_res_rule_sets(), r.rule_sets) {
        ui.set_res_rule_sets(m);
    }
    if let Some(m) = set_rows(ui.get_res_scripts(), r.scripts) {
        ui.set_res_scripts(m);
    }
    if let Some(m) = set_rows(ui.get_res_modules(), r.modules) {
        ui.set_res_modules(m);
    }
}

impl App {
    /// Subscribes the streams the requests and resources pages read.
    pub(crate) fn watch_requests(
        self: &Arc<Self>,
        bridge: &crate::bridge::Bridge,
    ) -> Result<Vec<crate::bridge::WatchId>, String> {
        let feeds = if self.requests_on() {
            self.watch_request_feeds(bridge)?
        } else {
            Vec::new()
        };
        *self.request_watch.locked() = feeds.clone();
        let mut ids = feeds;
        let events = Arc::downgrade(self);
        let resynced = Arc::downgrade(self);
        let events_id = bridge.watch_resyncing(
            "events.watch",
            json!({"delays": true, "state": true}),
            Box::new(move |event| {
                if let Some(app) = events.upgrade() {
                    if !app.state_event(&event) {
                        app.core_event(&event);
                    }
                }
            }),
            Box::new(move || {
                if let Some(app) = resynced.upgrade() {
                    app.forget_geo_updates();
                    app.events_resynced();
                    app.spawn(|app| app.sync_providers());
                }
            }),
        )?;
        *self.events_watch.locked() = Some(events_id);
        ids.push(events_id);
        self.resync_state();
        Ok(ids)
    }

    pub(crate) fn requests_on(&self) -> bool {
        self.store.locked().state.settings.general.open_requests
    }

    pub(crate) fn watch_request_feeds(
        self: &Arc<Self>,
        bridge: &crate::bridge::Bridge,
    ) -> Result<Vec<crate::bridge::WatchId>, String> {
        let conns = Arc::downgrade(self);
        let conns_id = bridge.watch(
            "connection.watch",
            json!({"counters": false, "maxBatchMs": 250}),
            Box::new(move |event| {
                if let Some(app) = conns.upgrade() {
                    let mut req = app.req.locked();
                    req.conns.take(&event, now_ms());
                    req.drop_gone();
                }
            }),
        )?;
        let dns = Arc::downgrade(self);
        let lost = Arc::downgrade(self);
        let dns_id = bridge.watch_counting(
            "dns.watch",
            json!({}),
            Box::new(move |event| {
                if let Some(app) = dns.upgrade() {
                    let mut req = app.req.locked();
                    req.dns.push(&event);
                    req.drop_gone();
                }
            }),
            Box::new(move |n| {
                if let Some(app) = lost.upgrade() {
                    app.req.locked().dns.dropped(n);
                }
            }),
        );
        match dns_id {
            Ok(dns_id) => Ok(vec![conns_id, dns_id]),
            Err(e) => {
                bridge.unwatch(conns_id);
                Err(e)
            }
        }
    }

    /// `GeoResourceAction.handleCoreUpdate`.
    fn core_event(self: &Arc<Self>, event: &Value) {
        let text = |k: &str| {
            event
                .get(k)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        if text("type") == "resourceUpdate" && text("kind") == "mitmModule" {
            return self.mitm_resource_event(&text("name"), &text("phase"));
        }
        match text("type").as_str() {
            "dialerLoop" => {
                let name = text("name");
                if self.throttle("dialer-loop", Duration::from_secs(3)) {
                    self.toast(format!("经 {name} 拨号会绕回使用它的代理，连接已中止"));
                }
                return;
            }
            "scriptNotification" => return self.script_notification(event),
            "resourceUpdate" => {}
            _ => return,
        }
        if text("kind") != "geo" {
            if matches!(text("phase").as_str(), "updated" | "unchanged") {
                let name = text("name");
                self.spawn(move |app| app.provider_loaded(&name));
            }
            return;
        }
        let name = text("name").to_uppercase();
        let phase = text("phase");
        if phase == "updating" {
            self.geo_busy.locked().insert(name);
            return;
        }
        let was = self.geo_busy.locked().remove(&name);
        let manual = self.geo_manual.locked().remove(&name);
        match phase.as_str() {
            "failed" if was && text("error") != "superseded" => self.toast(text("error")),
            "updated" if manual => self.toast(format!("{name} 已更新")),
            "unchanged" if manual => self.toast(format!("{name} 已是最新版本")),
            _ => {}
        }
    }

    /// `_onScriptNotification`: while the app shows, a tap opens the notice's web link.
    fn script_notification(self: &Arc<Self>, event: &Value) {
        let text = |k: &str| event.get(k).and_then(Value::as_str).unwrap_or("");
        let body: Vec<&str> = [text("title"), text("subtitle"), text("body")]
            .into_iter()
            .filter(|t| !t.is_empty())
            .collect();
        if body.is_empty()
            || self.in_background.load(Ordering::SeqCst)
            || !self.throttle("script-notification", Duration::from_secs(1))
        {
            return;
        }
        let message = format!("脚本 {}\n{}", text("script"), body.join("\n"));
        match crate::requests_view::web_link(text("url")) {
            Some(url) => {
                *self.toast_link.locked() = url;
                self.banner(message, "open-link");
            }
            None => self.toast(message),
        }
    }

    /// `Throttler.call(fire: true)`: the first call runs, the rest within `wait` do not.
    pub(crate) fn throttle(&self, tag: &'static str, wait: Duration) -> bool {
        let mut last = self.throttled.locked();
        let now = std::time::Instant::now();
        if last.get(tag).is_some_and(|t| now.duration_since(*t) < wait) {
            return false;
        }
        last.insert(tag, now);
        true
    }

    /// `forgetUpdates`: an update whose end was among the lost events would never clear.
    pub(crate) fn forget_geo_updates(self: &Arc<Self>) {
        self.geo_busy.locked().clear();
        self.geo_manual.locked().clear();
        self.republish_resources();
    }

    fn mitm(&self) -> store::MitmSettings {
        self.store.locked().state.settings.mitm.clone()
    }

    /// One tick of the requests page while it shows: the HTTP pass, then the page.
    pub(crate) fn tick_requests(self: &Arc<Self>, ui: &AppWindow) {
        self.sync_counters(ui);
        if ui.get_req_visible() {
            let reading_http =
                self.req.locked().segment == HTTP && http_capture::capturing(&self.mitm());
            if reading_http && !self.http_reading.swap(true, Ordering::SeqCst) {
                self.spawn(|app| {
                    app.read_http();
                    app.http_reading.store(false, Ordering::SeqCst);
                });
            }
            self.refresh_selection();
            self.schedule_publish();
        } else {
            let mut req = self.req.locked();
            if req.dns.held {
                req.dns.hold(false);
            }
        }
        self.tick_resources(ui.get_tab() == 3 && ui.get_tools_page() == "resources");
    }

    /// The page reads its files again as it opens, when a download starts or ends, and
    /// once a minute for the ages.
    fn tick_resources(self: &Arc<Self>, shown: bool) {
        let mut last = RES_KEY.locked();
        if !shown {
            *last = None;
            return;
        }
        let key: ResKey = (
            crate::now_secs() / 60,
            self.geo_busy.locked().iter().cloned().collect(),
            res_syncing().locked().clone(),
        );
        if last.as_ref() == Some(&key) {
            return;
        }
        *last = Some(key);
        drop(last);
        self.republish_resources();
    }

    /// A request still in flight or not read yet, or the requests of a live connection, read
    /// again at most once a second while its detail shows.
    fn refresh_selection(self: &Arc<Self>) {
        let capturing = http_capture::capturing(&self.mitm());
        let due = {
            let req = self.req.locked();
            let seg = req.segment.clamp(0, 2);
            let pending = |e: &Value| e.get("pending").and_then(Value::as_bool) == Some(true);
            let live = |id: i64| {
                req.conns
                    .conns
                    .get(&id)
                    .is_some_and(|c| c.mitm && c.is_active())
            };
            match req.selected[seg as usize] {
                Some(id) if seg == HTTP => match &req.exchange {
                    Some(e) => pending(e),
                    None => req.http.by_id.contains_key(&id),
                },
                Some(id) if seg == CONNECTIONS => {
                    capturing && req.tab[seg as usize] == 1 && live(id)
                }
                _ => false,
            }
        };
        if due && self.throttle("req-selection", Duration::from_secs(1)) {
            self.load_selection(false);
        }
    }

    /// `ConnectionCountersMixin`: the requests page, or the dashboard's table of connections
    /// or requests, holds the counters on.
    fn sync_counters(self: &Arc<Self>, ui: &AppWindow) {
        let table = {
            let t = self.dash_table.locked();
            t.shown && t.feed != crate::dash_table::Feed::Dns
        };
        let wanted = (ui.get_req_visible() || (ui.get_tab() == 0 && table)) && self.requests_on();
        if wanted == self.counters_wanted.swap(wanted, Ordering::SeqCst) {
            return;
        }
        self.spawn(|app| app.apply_counters_demand());
    }

    pub(crate) fn apply_counters_demand(self: &Arc<Self>) {
        let Ok(bridge) = self.bridge() else { return };
        if !self.counters_wanted.load(Ordering::SeqCst) {
            let old = {
                let mut streams = self.streams.locked();
                let old = self.counters_watch.locked().take();
                streams.retain(|s| Some(*s) != old);
                old
            };
            if let Some(id) = old {
                bridge.unwatch(id);
            }
            return;
        }
        if self.counters_watch.locked().is_some() {
            return;
        }
        let conns = Arc::downgrade(self);
        let Ok(id) = bridge.watch(
            "connection.watch",
            json!({"counters": true, "maxBatchMs": 250}),
            Box::new(move |event| {
                if let Some(app) = conns.upgrade() {
                    app.req.locked().conns.take_counters(&event, now_ms());
                }
            }),
        ) else {
            return;
        };
        let kept = {
            let mut streams = self.streams.locked();
            let mut current = self.counters_watch.locked();
            let open = !streams.is_empty() && !self.in_background.load(Ordering::SeqCst);
            if open && current.is_none() && self.counters_wanted.load(Ordering::SeqCst) {
                *current = Some(id);
                streams.push(id);
                true
            } else {
                false
            }
        };
        if !kept {
            bridge.unwatch(id);
        }
    }

    /// `HttpRequestFeed.read`: a pass through `mitm.query`, read again from the start when
    /// the Core started over.
    fn read_http(self: &Arc<Self>) {
        let Ok(bridge) = self.bridge() else { return };
        for _ in 0..2 {
            let since = self.req.locked().http.since();
            let mut pages = Vec::new();
            let mut before: Option<i64> = None;
            loop {
                let mut params = json!({"filter": {}, "limit": http_capture::PAGE_LIMIT});
                if let Some(b) = before {
                    params["before"] = b.into();
                }
                if let Some(s) = since {
                    params["since"] = s.into();
                }
                let Ok(answer) = bridge.call("mitm.query", params, CALL) else {
                    return;
                };
                let page = http_capture::Page::parse(&answer);
                before = page.next;
                pages.push(page);
                if before.is_none() {
                    break;
                }
            }
            let mut req = self.req.locked();
            if req.http.take(pages) {
                req.drop_gone();
                return;
            }
        }
    }

    pub(crate) fn publish_requests(self: &Arc<Self>, ui: &AppWindow) {
        let mitm = self.mitm();
        let shows_http = http_capture::capturing(&mitm);
        let groups = self.current_groups();
        let delays = self.delays.locked().clone();
        let test_url = crate::profile::test_url(&self.store.locked().state.settings);
        let now = now_ms();
        let cx = Ctx {
            now,
            offset: utc_offset(now),
            capturing: shows_http,
            groups: &groups,
            delays: &delays,
            test_url: &test_url,
            mitm_hosts: mitm.enable.then_some(mitm.hostname.as_slice()),
        };
        let mut req = self.req.locked();
        // Capturing stopped: the request picked goes with it.
        if !shows_http && req.selected[HTTP as usize].is_some() {
            req.selected[HTTP as usize] = None;
            req.exchange = None;
            req.bodies = [None, None];
        }
        let mut moved = false;
        if req.segment == HTTP && !shows_http {
            req.segment = CONNECTIONS;
            moved = true;
        }
        // `_dropGone` / `_closeSheet`: a phone sheet whose record is gone closes, and a
        // closed sheet keeps no selection (`_dropSelectionsBut(null)`).
        let shown = req.selected[req.segment.clamp(0, 2) as usize];
        if (moved || shown.is_none()) && ui.get_req_sheet_open() && !ui.get_req_split_shown() {
            req.selected = [None; 3];
            ui.set_req_sheet_open(false);
        }
        if req.selected[HTTP as usize].is_none() && !ui.get_req_body_page().is_empty() {
            ui.set_req_body_page("".into());
        }
        if !rows_held(ui) {
            let rows = req.rows(&cx);
            let old = ui.get_req_rows();
            let first = old.iter().find(|r| !r.header).map(|r| r.id);
            let shift = match first {
                Some(id) if ui.get_req_segment() == req.segment => {
                    let was = requests_view::row_y(old.iter(), id);
                    let now = requests_view::row_y(rows.iter().cloned(), id);
                    was.zip(now).map(|(a, b)| b - a).unwrap_or(0.0)
                }
                _ => 0.0,
            };
            set_record_rows(ui, rows);
            if shift != 0.0 {
                ui.set_req_shift(shift);
                ui.set_req_shift_seq(ui.get_req_shift_seq().wrapping_add(1));
            }
        }
        ui.set_req_segment(req.segment);
        ui.set_req_shows_http(shows_http);
        let statuses = requests_view::status_names(req.segment)
            .iter()
            .map(|n| SharedString::from(*n))
            .collect();
        if let Some(m) = set_rows(ui.get_req_statuses(), statuses) {
            ui.set_req_statuses(m);
        }
        let counts = req.status_counts().iter().map(SharedString::from).collect();
        if let Some(m) = set_rows(ui.get_req_counts(), counts) {
            ui.set_req_counts(m);
        }
        ui.set_req_status(req.filters().status);
        let conditions = req.condition_lines();
        if !same_conditions(&ui.get_req_conditions(), &conditions) {
            ui.set_req_conditions(model(conditions));
        }
        let (empty, desc) = req.empty(http_capture::has_no_host(&mitm));
        ui.set_req_empty(empty.into());
        ui.set_req_empty_desc(desc.into());
        ui.set_req_has_menu(!req.page_actions(&mitm).is_empty());
        if let Some(detail) = patch_detail(&ui.get_req_detail(), req.detail(&cx)) {
            ui.set_req_detail(detail);
        }
    }

    /// `_scheduleRefresh`: the trailing `throttler`, then `updateWhenRouteSettled` through
    /// `ui`, which holds the publish while something moves.
    fn schedule_publish(self: &Arc<Self>) {
        PUBLISH_TIMER.with(|t| {
            if t.running() {
                return;
            }
            let app = self.clone();
            t.start(slint::TimerMode::SingleShot, RENDER_THROTTLE, move || {
                app.republish()
            });
        });
    }

    pub(crate) fn republish(self: &Arc<Self>) {
        let app = self.clone();
        self.ui(move |ui| app.publish_requests(&ui));
    }

    pub(crate) fn show_actions(self: &Arc<Self>, items: Vec<ActionItem>) {
        if items.is_empty() {
            return;
        }
        self.ui(move |ui| {
            ui.set_req_actions(model(items));
            ui.set_req_actions_open(true);
        });
    }

    pub(crate) fn copy(self: &Arc<Self>, text: String) {
        self.spawn(move |app| {
            match app
                .shell_bridge()
                .and_then(|b| b.shell("clipboard.set", json!({"text": text}), CALL))
            {
                Ok(_) => app.toast("复制成功"),
                Err(e) => app.toast(e),
            }
        });
    }

    pub(crate) fn close_active(self: &Arc<Self>) {
        self.close_connections(None);
    }

    fn close_connections(self: &Arc<Self>, ids: Option<Vec<i64>>) {
        self.spawn(move |app| {
            let params = match ids {
                Some(ids) => json!({"ids": ids}),
                None => json!({"all": true}),
            };
            if let Err(e) = app
                .bridge()
                .and_then(|b| b.call("connection.close", params, CALL))
            {
                app.toast(e);
            }
            app.republish();
        });
    }

    /// Reads what the selection's detail needs from the Core: a request and its bodies, or
    /// a connection's requests. A poll that fails keeps what shows and only logs.
    fn load_selection(self: &Arc<Self>, asked: bool) {
        let (segment, id) = {
            let req = self.req.locked();
            (req.segment, req.selected[req.segment.clamp(0, 2) as usize])
        };
        let Some(id) = id else { return };
        let capturing = http_capture::capturing(&self.mitm());
        self.spawn(move |app| {
            let Ok(bridge) = app.bridge() else { return };
            if segment == HTTP {
                // As `withExchange`: a request no longer held reads as cleared, others say why.
                let exchange = match bridge.call_coded("mitm.exchange", json!({"id": id}), CALL) {
                    Ok(v) => http_capture::held(&v).cloned(),
                    Err(e) if e.kind == "not_found" => None,
                    Err(e) => {
                        app.selection_failed(asked, format!("读取请求失败：{}", e.message));
                        if !asked {
                            return;
                        }
                        None
                    }
                };
                SELECTION_LOGGED.locked().clear();
                let mut bodies = [None, None];
                if let Some(e) = &exchange {
                    let pending = e.get("pending").and_then(Value::as_bool).unwrap_or(false);
                    let sides = [
                        ("request-size", "request-header"),
                        ("response-size", "response-header"),
                    ];
                    for (i, (size_key, header_key)) in sides.iter().enumerate() {
                        let size = e.get(*size_key).and_then(Value::as_i64).unwrap_or(0);
                        if size > 0 && !pending {
                            let content_type = http_body::header_value(
                                &http_capture::header_of(e, header_key),
                                "Content-Type",
                            );
                            bodies[i] = match bridge.call(
                                "mitm.body",
                                json!({"id": id, "response": i == 1}),
                                CALL,
                            ) {
                                Ok(b) => http_capture::held(&b)
                                    .map(|b| shown_body(&http_body::Raw::parse(b), &content_type)),
                                Err(e) => Some(ShownBody {
                                    content: Err(e),
                                    image: None,
                                }),
                            };
                        }
                    }
                }
                let mut req = app.req.locked();
                if req.selected[HTTP as usize] == Some(id) {
                    req.exchange = exchange;
                    req.bodies = bodies;
                }
            } else if segment == CONNECTIONS && capturing {
                let mitm = app
                    .req
                    .locked()
                    .conns
                    .conns
                    .get(&id)
                    .is_some_and(|c| c.mitm);
                if !mitm {
                    return;
                }
                let list =
                    match bridge.call_coded("mitm.exchanges", json!({"connection": id}), CALL) {
                        Ok(v) => http_capture::connection_exchanges(&v),
                        Err(e) if e.kind == "not_found" => Default::default(),
                        Err(e) => {
                            app.selection_failed(
                                asked,
                                format!("读取连接的请求失败：{}", e.message),
                            );
                            if !asked {
                                return;
                            }
                            Default::default()
                        }
                    };
                SELECTION_LOGGED.locked().clear();
                app.req.locked().conn_http = Some((id, list));
            }
            app.republish();
        });
    }

    fn selection_failed(self: &Arc<Self>, asked: bool, text: String) {
        if asked {
            SELECTION_LOGGED.locked().clear();
            return self.toast(text);
        }
        let mut logged = SELECTION_LOGGED.locked();
        if *logged != text {
            self.app_log("warning", &text);
            *logged = text;
        }
    }

    fn select(self: &Arc<Self>, id: i64, split: bool) {
        {
            let mut req = self.req.locked();
            let seg = req.segment.clamp(0, 2) as usize;
            if split && req.selected[seg] == Some(id) {
                req.selected[seg] = None;
            } else {
                if req.selected[seg] != Some(id) {
                    req.tab[seg] = 0;
                    if seg == HTTP as usize {
                        req.exchange = None;
                        req.bodies = [None, None];
                    }
                }
                req.selected[seg] = Some(id);
            }
        }
        self.load_selection(true);
        self.republish();
    }

    /// Opens a record a detail links to: a connection, or one of its requests.
    fn open_link(self: &Arc<Self>, arg: &str) {
        if let Some(text) = arg.strip_prefix("copy:") {
            self.copy(text.to_string());
            return;
        }
        if let Some(id) = arg.strip_prefix("menu:http:") {
            let target = id.parse::<i64>().ok().and_then(|id| {
                let req = self.req.locked();
                let (_, list) = req.conn_http.as_ref()?;
                list.iter()
                    .find(|e| e.id == id)
                    .map(crate::http_export::MenuTarget::of_summary)
            });
            if let Some(target) = target {
                self.open_http_menu(target);
            }
            return;
        }
        if let Some(side) = arg.strip_prefix("body-open:") {
            return self.open_body(side == "response", false);
        }
        if let Some(side) = arg.strip_prefix("body-hex:") {
            return self.open_body(side == "response", true);
        }
        if let Some(change) = arg.strip_prefix("mitm-host:") {
            return self.ask_mitm_host(change);
        }
        let (segment, id) = match arg.split_once(':') {
            Some(("conn", id)) => (CONNECTIONS, id.parse().ok()),
            Some(("http", id)) => (HTTP, id.parse().ok()),
            _ => return,
        };
        let Some(id) = id else { return };
        if segment == HTTP && !http_capture::capturing(&self.mitm()) {
            return;
        }
        {
            let mut req = self.req.locked();
            req.segment = segment;
            req.selected[segment as usize] = Some(id);
            req.tab[segment as usize] = 0;
            req.exchange = None;
            req.bodies = [None, None];
        }
        self.load_selection(true);
        self.republish();
    }

    /// `EditorPage` with the whole text, or `_MitmHexView` with every byte.
    fn open_body(self: &Arc<Self>, response: bool, hex: bool) {
        let mut req = self.req.locked();
        let Some(Ok(c)) = req.bodies[response as usize]
            .as_ref()
            .map(|b| b.content.clone())
        else {
            return;
        };
        let title = if response { "响应体" } else { "请求体" };
        if hex {
            req.hex = Some(c.bytes.clone());
            let columns = req.hex_columns;
            drop(req);
            self.ui(move |ui| {
                ui.set_req_body_title(title.into());
                ui.set_req_body_truncated(c.truncated);
                ui.set_req_hex_lines(hex_lines(c.bytes, columns));
                ui.set_req_body_page("hex".into());
            });
        } else {
            drop(req);
            self.ui(move |ui| {
                ui.set_req_body_title(title.into());
                ui.set_req_body_text(c.text.into());
                ui.set_req_body_page("text".into());
            });
        }
    }

    fn action(self: &Arc<Self>, id: &str) {
        let (name, arg) = id.split_once(':').unwrap_or((id, ""));
        if name.starts_with("http-") && self.http_menu_picked(name, arg) {
            return;
        }
        let num: i64 = arg.parse().unwrap_or(0);
        match name {
            "status" => {
                self.req.locked().filters_mut().status = (num as i32).clamp(0, 2);
            }
            "capture-on" | "capture-off" => {
                let on = name == "capture-on";
                let mut store = self.store.locked();
                store.state.settings.mitm.capture = on;
                store.save_later();
                drop(store);
                self.patch_settings();
                self.publish_settings();
            }
            "capture-limit" => {
                let items = {
                    let mut req = self.req.locked();
                    req.limit_open = !req.limit_open;
                    req.page_actions(&self.mitm())
                };
                self.ui(move |ui| ui.set_req_actions(model(items)));
                return;
            }
            "capture-entries" => {
                let mut store = self.store.locked();
                store.state.settings.mitm.capture_entries = Some(num);
                store.save_later();
                drop(store);
                self.reapply();
            }
            "close-active" => {
                let count = self.req.locked().conns.active_count();
                if count > 0 {
                    self.confirm(
                        "关闭全部活动连接",
                        format!("关闭全部 {count} 条活动连接？正在使用它们的应用会自行重连，进行中的下载或通话可能中断。"),
                        "close-active",
                        String::new(),
                    );
                }
            }
            "clear-dns" => self.spawn(|app| {
                match app
                    .bridge()
                    .and_then(|b| b.call("dns.clearCache", json!({}), CALL))
                {
                    Ok(_) => app.toast("DNS缓存已清除"),
                    Err(e) => app.toast(format!("清除DNS缓存失败：{e}")),
                }
            }),
            "close" => self.close_connections(Some(vec![num])),
            "mitm-host" => self.ask_mitm_host(arg),
            // `showTrackerInfoDetail(opensRequests: true)`.
            "view-http" => {
                let capturing = http_capture::capturing(&self.mitm());
                {
                    let mut req = self.req.locked();
                    req.selected[CONNECTIONS as usize] = Some(num);
                    req.tab[CONNECTIONS as usize] = if capturing { 1 } else { 0 };
                }
                self.load_selection(true);
                self.republish();
                self.ui(|ui| {
                    if !ui.get_req_split_shown() {
                        ui.set_req_sheet_open(true);
                    }
                });
            }
            "copy-summary" => {
                let text = {
                    let req = self.req.locked();
                    req.conns.conns.get(&num).map(|c| c.summary(now_ms()))
                };
                if let Some(text) = text {
                    self.copy(text);
                }
            }
            "copy-host" | "copy-dest" | "copy-domain" | "copy-answers" => {
                let text = self.req.locked().copy_text(name, num);
                if let Some(text) = text {
                    self.copy(text);
                }
            }
            "body-base64" => {
                let bytes = self.req.locked().hex.clone();
                if let Some(bytes) = bytes {
                    self.copy(crate::backup::base64(&bytes));
                }
            }
            "only-app" | "hide-host" | "only-domain" => {
                self.req.locked().filter_by(name, num);
            }
            "res-sync" => self.sync_resource(arg),
            "res-edit" => self.open_geo_url(arg),
            "res-copy" => {
                let settings = self.store.locked().state.settings.clone();
                let url = match arg.split_once(':') {
                    Some(_) => resources::remote_icon_sets(&settings.icon_sets)
                        .into_iter()
                        .chain(resources::remote_rule_sets(&settings.rule_sets))
                        .chain(resources::remote_scripts(&settings.scripts))
                        .chain(resources::remote_modules(&settings.mitm_modules))
                        .find(|r| r.key == arg)
                        .map(|r| r.url),
                    None => settings.geox_url.get(arg).cloned(),
                };
                if let Some(url) = url {
                    self.copy(url);
                }
            }
            _ => {}
        }
        self.republish();
    }

    /// `kept`, the apply params with this patch folded in, counts as applied once it lands,
    /// unless an apply has started or replaced them meanwhile.
    fn patch_kept(self: &Arc<Self>, run: PatchRun, params: Value, kept: Option<Value>) {
        // Dropped unsent, the run still counts as done.
        if !self.configured.load(Ordering::SeqCst) {
            return;
        }
        self.spawn(move |app| {
            match app
                .bridge()
                .and_then(|b| b.call("config.patch", params.clone(), CALL))
            {
                Ok(done) => {
                    run.finish(done.get("seq").and_then(Value::as_u64), &params);
                    if let Some(kept) = &kept {
                        let applying = app.state_sync.locked().applying();
                        if !applying && app.last_apply.locked().as_ref() == Some(kept) {
                            app.remember_applied(kept);
                        }
                    }
                }
                Err(e) => {
                    run.finish(None, &params);
                    if kept.is_some() {
                        app.forget_applied();
                    }
                    app.toast(e);
                    // A live setting such as allow-LAN did not reach the Core.
                    app.settle_switch(crate::dash_app::SettleSwitch::Lan);
                }
            }
        });
    }

    /// `updateConfigDebounce`: settings the Core takes live, the kept apply params with them.
    pub(crate) fn patch_settings(self: &Arc<Self>) {
        if !self.configured.load(Ordering::SeqCst) {
            return;
        }
        self.state_sync.locked().patch_scheduled();
        crate::core_feeds_app::debounce(self, "config-patch", PATCH_DEBOUNCE, |app| {
            let run = PatchRun::start(&app);
            let settings = app.store.locked().state.settings.clone();
            let patch = profile::config_patch(&settings, http_capture::capturing(&settings.mitm));
            let kept = app.last_apply.locked().as_mut().map(|params| {
                profile::keep_patch(params, &patch);
                params.clone()
            });
            app.sync_shared_state_soon();
            app.patch_kept(run, patch, kept);
        });
    }

    pub(crate) fn reapply(self: &Arc<Self>) {
        if !self.configured.load(Ordering::SeqCst) {
            return;
        }
        self.apply_debounce();
    }

    pub(crate) fn reapply_forced(self: &Arc<Self>) {
        if self.configured.load(Ordering::SeqCst) {
            self.apply_debounce_forced();
        }
    }

    // ------------------------------------------------------------ resources

    fn resources(&self) -> Resources {
        let settings = self.store.locked().state.settings.clone();
        let busy = self.geo_busy.locked().clone();
        let home = self.core_home.locked().clone();
        let items: Vec<ResourceItem> = resources::GEO
            .iter()
            .map(|(name, key, file)| {
                let meta = std::fs::metadata(home.join(file)).ok();
                let modified = meta
                    .as_ref()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs());
                ResourceItem {
                    key: (*key).into(),
                    title: (*name).into(),
                    subtitle: modified
                        .map(crate::ago_short)
                        .unwrap_or_else(|| "未知".into())
                        .into(),
                    chip: meta
                        .map(|m| crate::size(m.len() as i64))
                        .unwrap_or_default()
                        .into(),
                    url: settings
                        .geox_url
                        .get(*key)
                        .cloned()
                        .unwrap_or_default()
                        .into(),
                    busy: busy.contains(*name),
                }
            })
            .collect();
        let remote = |r: resources::Remote, chip: String, busy: bool| ResourceItem {
            key: r.key.into(),
            title: r.title.into(),
            subtitle: r
                .updated
                .map(crate::ago_short)
                .unwrap_or_else(|| "未知".into())
                .into(),
            chip: chip.into(),
            url: r.url.into(),
            busy,
        };
        let syncing = res_syncing().locked().clone();
        let icon_sets: Vec<ResourceItem> = resources::remote_icon_sets(&settings.icon_sets)
            .into_iter()
            .map(|r| {
                let chip = settings
                    .icon_sets
                    .iter()
                    .find(|s| r.key == format!("icon:{}", s.id))
                    .map(|s| crate::icon_sets::compact(s.icons.len()))
                    .unwrap_or_default();
                let busy = syncing.contains(&r.key);
                remote(r, chip, busy)
            })
            .collect();
        let rules_dir = self.rule_sets_dir();
        let rule_sets: Vec<ResourceItem> = resources::remote_rule_sets(&settings.rule_sets)
            .into_iter()
            .zip(settings.rule_sets.iter().filter(|s| s.is_remote()))
            .map(|(mut r, s)| {
                let path = rules_dir.join(s.file_name());
                r.updated = crate::rule_sets_app::modified_secs(&path);
                let chip = std::fs::metadata(&path)
                    .map(|m| crate::size(m.len() as i64))
                    .unwrap_or_default();
                let busy = syncing.contains(&r.key);
                remote(r, chip, busy)
            })
            .collect();
        let scripts: Vec<ResourceItem> = resources::remote_scripts(&settings.scripts)
            .into_iter()
            .map(|r| {
                let id = r.key["script:".len()..].to_string();
                let chip = std::fs::metadata(self.script_path(&id))
                    .map(|m| crate::size(m.len() as i64))
                    .unwrap_or_default();
                let busy = self.script_syncing(&id);
                remote(r, chip, busy)
            })
            .collect();
        let modules: Vec<ResourceItem> = resources::remote_modules(&settings.mitm_modules)
            .into_iter()
            .map(|r| {
                let busy = self.module_updating(&r.key["module:".len()..]);
                remote(r, String::new(), busy)
            })
            .collect();
        Resources {
            items,
            icon_sets,
            rule_sets,
            scripts,
            modules,
            auto: settings.geo_auto_update,
            interval: format!("{} 小时", settings.geo_update_interval).into(),
        }
    }

    /// A read that finishes after a later one is dropped.
    pub(crate) fn republish_resources(self: &Arc<Self>) {
        let seq = RES_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
        self.spawn(move |app| {
            let r = app.resources();
            app.ui(move |ui| {
                if RES_SHOWN.fetch_max(seq, Ordering::SeqCst) < seq {
                    show_resources(&ui, r);
                }
            });
        });
    }

    /// `updateGeoResource`: done once the Core accepts it; `events.watch` tells the end.
    fn update_geo(self: &Arc<Self>, key: String, manual: bool) {
        let Some((name, _, _)) = resources::GEO.iter().find(|g| g.1 == key || g.0 == key) else {
            return;
        };
        let name = name.to_string();
        if !self.geo_busy.locked().insert(name.clone()) {
            return;
        }
        if manual {
            self.geo_manual.locked().insert(name.clone());
        }
        self.republish_resources();
        self.spawn(move |app| {
            if let Err(e) = app
                .bridge()
                .and_then(|b| b.call("geo.update", json!({"type": name}), CALL))
            {
                app.geo_busy.locked().remove(&name);
                app.geo_manual.locked().remove(&name);
                app.show_failures(vec![(name, e)]);
            }
            app.republish_resources();
        });
    }

    /// `updateAll`: the geo files, then every remote icon set, rule set, script and module.
    fn update_all_geo(self: &Arc<Self>) {
        for (_, key, _) in resources::GEO {
            self.update_geo(key.to_string(), false);
        }
        let settings = self.store.locked().state.settings.clone();
        for r in resources::remote_icon_sets(&settings.icon_sets) {
            self.sync_set(&r.key);
        }
        for r in resources::remote_rule_sets(&settings.rule_sets) {
            self.sync_set(&r.key);
        }
        for r in resources::remote_scripts(&settings.scripts) {
            self.sync_script(&r.key["script:".len()..]);
        }
        for r in resources::remote_modules(&settings.mitm_modules) {
            self.sync_module(&r.key["module:".len()..]);
        }
    }

    /// 同步 on a row, by its key.
    fn sync_resource(self: &Arc<Self>, key: &str) {
        match key.split_once(':') {
            Some(("script", id)) => self.sync_script(id),
            Some(("module", id)) => self.sync_module(id),
            Some(_) => self.sync_set(key),
            None => self.update_geo(key.to_string(), true),
        }
    }

    /// `updateIconSet` / `updateRuleProvider`.
    fn sync_set(self: &Arc<Self>, key: &str) {
        if !res_syncing().locked().insert(key.to_string()) {
            return;
        }
        self.republish_resources();
        let key = key.to_string();
        self.spawn(move |app| {
            let result = app.update_set(&key);
            res_syncing().locked().remove(&key);
            app.republish_resources();
            if let Err(e) = result {
                app.show_failures(vec![(app.resource_title(&key), e)]);
            }
        });
    }

    /// `_track`: the row shows the update meanwhile, so 同步 and 全部更新 leave it be.
    fn track_update_set(self: &Arc<Self>, key: &str) -> Result<(), String> {
        let marked = res_syncing().locked().insert(key.to_string());
        if marked {
            self.republish_resources();
        }
        let result = self.update_set(key);
        if marked {
            res_syncing().locked().remove(key);
            self.republish_resources();
        }
        result
    }

    fn update_set(self: &Arc<Self>, key: &str) -> Result<(), String> {
        match key.split_once(':') {
            Some(("icon", id)) => self.update_icon_set(id),
            Some(("rule", id)) => self.update_rule_set(id),
            _ => Ok(()),
        }
    }

    fn resource_title(&self, key: &str) -> String {
        let settings = self.store.locked().state.settings.clone();
        resources::remote_icon_sets(&settings.icon_sets)
            .into_iter()
            .chain(resources::remote_rule_sets(&settings.rule_sets))
            .chain(resources::remote_scripts(&settings.scripts))
            .find(|r| r.key == key)
            .map(|r| r.title)
            .unwrap_or_default()
    }

    /// `ResourcesAction.autoUpdate`; the geo files are left to the Core.
    pub(crate) fn auto_update_resources(self: &Arc<Self>) {
        let settings = self.store.locked().state.settings.clone();
        if !settings.geo_auto_update {
            return;
        }
        let (hours, now) = (settings.geo_update_interval, crate::now_secs());
        let mut due: Vec<String> = Vec::new();
        for r in resources::remote_icon_sets(&settings.icon_sets) {
            if resources::is_due(r.updated, hours, now) {
                due.push(r.key);
            }
        }
        for r in resources::remote_scripts(&settings.scripts) {
            if resources::is_due(r.updated, hours, now) {
                due.push(r.key);
            }
        }
        let dir = self.rule_sets_dir();
        for s in settings.rule_sets.iter().filter(|s| s.is_remote()) {
            let updated = crate::rule_sets_app::modified_secs(&dir.join(s.file_name()));
            if resources::is_due(updated, hours, now) {
                due.push(format!("rule:{}", s.id));
            }
        }
        for key in due {
            if key.starts_with("rule:") && self.bridge().is_err() {
                break;
            }
            let result = match key.split_once(':') {
                Some(("script", id)) => self.update_script(id),
                _ => self.track_update_set(&key),
            };
            if let Err(e) = result {
                self.push_log(&json!({
                    "level": "warning",
                    "time": crate::now_secs() as i64 * 1000,
                    "text": format!("auto update {}: {e}", self.resource_title(&key)),
                }));
            }
        }
    }

    fn open_geo_url(self: &Arc<Self>, key: &str) {
        let Some((name, key, _)) = resources::GEO.iter().find(|g| g.1 == key) else {
            return;
        };
        let url = self
            .store
            .locked()
            .state
            .settings
            .geox_url
            .get(*key)
            .cloned()
            .unwrap_or_default();
        let (name, key) = (name.to_string(), key.to_string());
        let default = resources::default_url(&key).to_string();
        self.ui(move |ui| {
            ui.set_res_dialog_title(name.into());
            ui.set_res_dialog_key(key.into());
            ui.set_res_dialog_default(default.into());
            ui.set_res_dialog_value(url.into());
            ui.set_res_touched(false);
            ui.set_res_dialog("url".into());
        });
    }

    fn dialog_submitted(self: &Arc<Self>, kind: &str, key: &str, value: &str) {
        match kind {
            "interval" => {
                let Ok(hours) = resources::check_interval(value) else {
                    return;
                };
                self.store.locked().state.settings.geo_update_interval = hours;
            }
            "url" => {
                let Ok(url) = resources::check_url(value) else {
                    return;
                };
                let mut store = self.store.locked();
                if store.state.settings.geox_url.get(key) == Some(&url) {
                    return;
                }
                store.state.settings.geox_url.insert(key.to_string(), url);
            }
            _ => return,
        }
        self.store.locked().save_later();
        // The geo settings ride in `config_patch`, so the kept apply params and the shared
        // state follow too.
        self.patch_settings();
        self.republish_resources();
    }

    /// The condition dialog's fields, choice and outcome.
    fn publish_draft(self: &Arc<Self>, open: bool) {
        let app = self.clone();
        self.ui(move |ui| {
            let req = app.req.locked();
            let Some(d) = req.draft.clone() else { return };
            let fields = requests_view::fields(req.segment);
            let label = fields.get(d.field).map(|f| f.1).unwrap_or("");
            let (suggestions, shows, ready) = req.draft_outcome();
            if open {
                ui.set_cond_fields(model(fields.iter().map(|f| SharedString::from(f.1)).collect()));
                ui.set_cond_editing(d.editing.is_some());
                ui.set_cond_field(d.field as i32);
                ui.set_cond_op(d.operator as i32);
                ui.set_cond_tip(
                    if req.segment == CONNECTIONS {
                        "同一字段的条件满足其一即可，不同字段的都要满足。搜索框里也能这样写：host:github.com -app:slack"
                    } else {
                        "同一字段的条件满足其一即可，不同字段的都要满足。"
                    }
                    .into(),
                );
            }
            let noun = match req.segment {
                HTTP => "请求",
                DNS => "查询",
                _ => "连接",
            };
            ui.set_cond_values_in(format!("当前{noun}里的{label}").into());
            ui.set_cond_suggestions(model(suggestions));
            ui.set_cond_shows(shows.into());
            ui.set_cond_ready(ready);
            drop(req);
            if open {
                ui.set_cond_value(d.value.into());
                ui.set_cond_open(true);
            }
        });
    }

    pub(crate) fn bind_requests(self: &Arc<Self>, ui: &AppWindow) {
        let a = self.clone();
        ui.on_req_search(move |q| {
            a.req.locked().query = q.into();
            a.republish();
        });
        let a = self.clone();
        ui.on_req_open_menu(move || {
            let items = {
                let mut req = a.req.locked();
                req.limit_open = false;
                req.page_actions(&a.mitm())
            };
            a.show_actions(items);
        });
        let a = self.clone();
        ui.on_req_set_segment(move |s| {
            a.req.locked().segment = s.clamp(0, 2);
            a.republish();
        });
        let a = self.clone();
        ui.on_req_status_menu(move || {
            let items = a.req.locked().status_actions();
            a.show_actions(items);
        });
        let a = self.clone();
        ui.on_req_add_condition(move || {
            a.req.locked().open_draft(None);
            a.publish_draft(true);
        });
        let a = self.clone();
        ui.on_req_edit_condition(move |i| {
            a.req.locked().open_draft(Some(i.max(0) as usize));
            a.publish_draft(true);
        });
        let a = self.clone();
        ui.on_req_remove_condition(move |i| {
            a.req.locked().filters_mut().remove(i.max(0) as usize);
            a.republish();
        });
        let a = self.clone();
        ui.on_req_clear_conditions(move || {
            a.req.locked().filters_mut().conditions.clear();
            a.republish();
        });
        let a = self.clone();
        ui.on_req_select(move |id, split| a.select(id as i64, split));
        let a = self.clone();
        ui.on_req_cond_width(move |w| {
            let mut req = a.req.locked();
            if (req.cond_width - w).abs() < 1.0 {
                return;
            }
            req.cond_width = w;
            drop(req);
            a.republish();
        });
        let a = self.clone();
        // The row menu closed: the rows held while it showed catch up.
        ui.on_req_menu_closed(move || {
            ROW_MENU.store(false, Ordering::SeqCst);
            if ROWS_HELD.swap(false, Ordering::SeqCst) {
                a.republish();
                a.republish_resources();
            }
        });
        let a = self.clone();
        ui.on_req_row_menu(move |id| {
            ROW_MENU.store(true, Ordering::SeqCst);
            let (items, http) = {
                let req = a.req.locked();
                let id = id as i64;
                let http = match req.segment {
                    HTTP => req
                        .http
                        .by_id
                        .get(&id)
                        .map(crate::http_export::MenuTarget::of_summary),
                    _ => None,
                };
                (req.row_actions(req.segment, id), http)
            };
            match http {
                Some(target) => a.open_http_menu(target),
                None => a.show_actions(items),
            }
        });
        let a = self.clone();
        ui.on_req_following(move |on| {
            let trimmed = {
                let mut req = a.req.locked();
                let held = !on && req.segment == DNS;
                req.dns.hold(held)
            };
            if trimmed {
                a.republish();
            }
        });
        let a = self.clone();
        ui.on_req_detail_tab(move |i| {
            let mut req = a.req.locked();
            let seg = req.segment.clamp(0, 2) as usize;
            req.tab[seg] = i;
            drop(req);
            a.republish();
        });
        let a = self.clone();
        ui.on_req_detail_close(move || {
            let id = a.req.locked().selected[CONNECTIONS as usize];
            if let Some(id) = id {
                a.close_connections(Some(vec![id]));
            }
        });
        let a = self.clone();
        ui.on_req_detail_menu(move || {
            let mitm = a.mitm();
            let hosts = mitm.enable.then_some(mitm.hostname.as_slice());
            let (items, http) = {
                let req = a.req.locked();
                let seg = req.segment.clamp(0, 2);
                match (seg, req.selected[seg as usize]) {
                    (HTTP, Some(_)) => (
                        Vec::new(),
                        req.exchange
                            .as_ref()
                            .and_then(crate::http_export::MenuTarget::of_exchange),
                    ),
                    (CONNECTIONS, Some(id)) => (
                        req.detail_actions(id, hosts)
                            .into_iter()
                            .map(|(id, glyph, label)| ActionItem {
                                section: id.starts_with("mitm-host:"),
                                id: id.into(),
                                glyph: glyph.into(),
                                label: label.into(),
                                enabled: true,
                                ..Default::default()
                            })
                            .collect(),
                        None,
                    ),
                    (_, Some(id)) => (
                        req.row_actions(seg, id)
                            .into_iter()
                            .filter(|a| {
                                !a.id.starts_with("close:") && !a.id.starts_with("only-domain:")
                            })
                            .collect(),
                        None,
                    ),
                    _ => (Vec::new(), None),
                }
            };
            match http {
                Some(target) => a.open_http_menu(target),
                None => a.show_actions(items),
            }
        });
        let a = self.clone();
        ui.on_req_detail_row(move |arg| a.open_link(&arg));
        let a = self.clone();
        ui.on_req_body_menu(move || {
            let item = ActionItem {
                id: "body-base64".into(),
                glyph: "copy".into(),
                label: "复制为 Base64".into(),
                enabled: true,
                ..Default::default()
            };
            a.show_actions(vec![item]);
        });
        let a = self.clone();
        let w = ui.as_weak();
        ui.on_req_hex_columns(move |columns| {
            let columns = columns.max(1) as usize;
            let bytes = {
                let mut req = a.req.locked();
                let old = std::mem::replace(&mut req.hex_columns, columns);
                req.hex.clone().filter(|b| {
                    old == 0
                        || http_body::hex_per_line(b.len(), old)
                            != http_body::hex_per_line(b.len(), columns)
                })
            };
            if let (Some(bytes), Some(ui)) = (bytes, w.upgrade()) {
                ui.set_req_hex_lines(hex_lines(bytes, columns));
            }
        });
        let a = self.clone();
        // `_openSheet` ends with `_dropSelectionsBut(null)`.
        ui.on_req_sheet_closed(move || {
            a.req.locked().selected = [None; 3];
            a.republish();
        });
        let a = self.clone();
        ui.on_req_feed(move |open, feed| {
            let mut req = a.req.locked();
            if open {
                req.open_feed(feed);
            } else {
                req.close_sheet();
            }
            drop(req);
            a.republish();
        });
        let a = self.clone();
        ui.on_req_action(move |id| a.action(&id));
        let a = self.clone();
        let w = ui.as_weak();
        ui.on_cond_changed(move || {
            let Some(ui) = w.upgrade() else { return };
            {
                let mut req = a.req.locked();
                let Some(d) = req.draft.as_mut() else { return };
                d.field = ui.get_cond_field().max(0) as usize;
                d.operator = ui.get_cond_op().clamp(0, 3) as usize;
                d.value = ui.get_cond_value().into();
            }
            a.publish_draft(false);
        });
        let a = self.clone();
        ui.on_cond_submit(move || {
            if a.req.locked().submit_draft() {
                let app = a.clone();
                a.ui(move |ui| {
                    ui.set_cond_open(false);
                    // Refiltering rebuilds the list on this thread: past the fade, not in it.
                    slint::Timer::single_shot(Duration::from_millis(420), move || app.republish());
                });
            }
        });
        // Resources
        let a = self.clone();
        ui.on_res_update_all(move || a.update_all_geo());
        let a = self.clone();
        ui.on_res_set_auto(move |on| {
            a.store.locked().state.settings.geo_auto_update = on;
            a.store.locked().save_later();
            a.patch_settings();
            a.republish_resources();
        });
        let a = self.clone();
        ui.on_res_open_interval(move || {
            let hours = a.store.locked().state.settings.geo_update_interval;
            a.ui(move |ui| {
                ui.set_res_dialog_title("自动更新间隔".into());
                ui.set_res_dialog_key("".into());
                ui.set_res_dialog_default("".into());
                ui.set_res_dialog_value(hours.to_string().into());
                ui.set_res_touched(false);
                ui.set_res_dialog("interval".into());
            });
        });
        let a = self.clone();
        // A script or module row has no edit (`_ScriptItem`, `_ModuleItem`).
        ui.on_res_tapped(move |key| {
            if !key.contains(':') {
                a.open_geo_url(&key);
            }
        });
        let a = self.clone();
        ui.on_res_menu(move |key| {
            ROW_MENU.store(true, Ordering::SeqCst);
            let busy = match key.split_once(':') {
                Some(("script", id)) => a.script_syncing(id),
                Some(("module", id)) => a.module_updating(id),
                Some(_) => res_syncing().locked().contains(key.as_str()),
                None => resources::GEO
                    .iter()
                    .find(|g| g.1 == key.as_str())
                    .is_some_and(|g| a.geo_busy.locked().contains(g.0)),
            };
            let item = |id: String, glyph: &str, label: &str| ActionItem {
                id: id.into(),
                glyph: glyph.into(),
                label: label.into(),
                enabled: true,
                ..Default::default()
            };
            let mut items = Vec::new();
            if !busy {
                items.push(item(format!("res-sync:{key}"), "sync", "同步"));
            }
            if !key.contains(':') {
                items.push(item(format!("res-edit:{key}"), "edit", "编辑"));
            }
            items.push(item(format!("res-copy:{key}"), "copy", "复制链接"));
            a.show_actions(items);
        });
        let a = self.clone();
        ui.on_res_dialog_submit(move |kind, key, value| a.dialog_submitted(&kind, &key, &value));
        ui.on_res_check(|kind, value| {
            let error = match kind.as_str() {
                "interval" => resources::check_interval(&value).err(),
                _ => resources::check_url(&value).err(),
            };
            error.unwrap_or_default().into()
        });
        ui.on_res_digits(|value| resources::digits_only(&value).into());
    }
}
