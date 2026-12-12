//! The logs page wired to the window: the records, search, level filters, the menu and a
//! record's details. FlClash: lib/views/logs.dart.

use crate::logs::{self, Payload, Record};
use crate::panics::LockExt;
use crate::settings_app::Effect;
use crate::{ActionItem, App, AppWindow, LogItem};
use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

const PAUSED_MAX_LOGS: usize = 2 * logs::MAX_LOGS;
/// Above this many rows to add or drop, one `set_vec` costs less than row by row.
const PATCH_MAX: usize = 64;

#[derive(Default)]
pub(crate) struct LogsState {
    pub records: Vec<Record>,
    /// `records` as the list draws them, index for index.
    pub items: Vec<LogItem>,
    pub query: String,
    pub levels: Vec<String>,
    pub paused: bool,
    /// Records trimmed or cleared so far: an id stays with its record across trims.
    pub dropped: usize,
    pub shown: bool,
    /// Changed while the page was not shown.
    pub stale: bool,
}

impl LogsState {
    pub fn extend(&mut self, batch: Vec<(Record, LogItem)>) {
        for (record, mut item) in batch {
            item.id = (self.dropped + self.records.len()) as i32;
            self.records.push(record);
            self.items.push(item);
        }
    }

    pub fn trim(&mut self) {
        let before = self.records.len();
        logs::trim(&mut self.records);
        let gone = before - self.records.len();
        self.items.drain(..gone);
        self.dropped += gone;
    }

    pub fn clear(&mut self) {
        self.dropped += self.records.len();
        self.records.clear();
        self.items.clear();
        // The list goes away with its records, and nothing else resumes it.
        self.paused = false;
    }
}

/// A record as the list draws it; `id` is its sequence number, kept across trims.
pub fn log_item(id: usize, r: &Record) -> LogItem {
    let p = Payload::parse(&r.payload);
    let source = p.source_text();
    let route = p.route.unwrap_or_default();
    LogItem {
        id: id as i32,
        level: r.level.as_str().into(),
        time: r.date_time.as_str().into(),
        clock: logs::clock_of(&r.date_time).into(),
        minute: logs::minute_of(&r.date_time).into(),
        group: logs::clock_of(logs::minute_of(&r.date_time)).into(),
        head: false,
        text: r.payload.as_str().into(),
        tag: p.tag.into(),
        message: p.message.into(),
        has_route: !route.proxy.is_empty(),
        dest: route.destination.into(),
        error: route.error.into(),
        rule: route.rule.into(),
        proxy: route.proxy.into(),
        source: source.into(),
    }
}

/// `items` (newest first) with the first of each minute marked to draw its header.
pub fn log_heads(mut items: Vec<LogItem>) -> Vec<LogItem> {
    let minutes: Vec<&str> = items.iter().map(|l| l.minute.as_str()).collect();
    let heads = logs::minute_heads(&minutes);
    for (item, head) in items.iter_mut().zip(heads) {
        item.head = head;
    }
    items
}

/// Newest first, as `publish_logs` lists them: new rows go on top and trimmed ones leave the
/// bottom, so a burst moves only those rows while the rest keep theirs.
fn patch_logs(model: &VecModel<LogItem>, items: Vec<LogItem>) {
    let old = model.row_count();
    let top = model.row_data(0).map(|l| l.id);
    let Some(added) = top.and_then(|id| items.iter().position(|l| l.id == id)) else {
        model.set_vec(items);
        return;
    };
    let kept = items.len() - added;
    let same_id = |i: usize| model.row_data(i).map(|l| l.id) == Some(items[added + i].id);
    let in_place = kept <= old && added + (old - kept) <= PATCH_MAX && (0..kept).all(same_id);
    if !in_place {
        model.set_vec(items);
        return;
    }
    for i in (kept..old).rev() {
        model.remove(i);
    }
    // The row that was on top may now share its minute with a new one above it.
    let below = items.get(added).map(|l| l.head);
    for (i, item) in items.into_iter().take(added).enumerate() {
        model.insert(i, item);
    }
    if let (Some(head), Some(mut row)) = (below, model.row_data(added)) {
        if row.head != head {
            row.head = head;
            model.set_row_data(added, row);
        }
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl App {
    pub(crate) fn bind_logs(self: &Arc<Self>, ui: &AppWindow) {
        let a = self.clone();
        ui.on_logs_search(move |q| {
            a.logs.locked().query = q.to_string();
            a.publish_logs();
        });
        let a = self.clone();
        ui.on_logs_filter(move |level| {
            {
                let mut s = a.logs.locked();
                if !s.levels.iter().any(|l| *l == level.as_str()) {
                    s.levels.push(level.to_string());
                }
            }
            a.publish_logs();
        });
        let a = self.clone();
        ui.on_logs_unfilter(move |level| {
            a.logs.locked().levels.retain(|l| *l != level.as_str());
            a.publish_logs();
        });
        let a = self.clone();
        ui.on_logs_following(move |on| {
            let resumed = {
                let mut s = a.logs.locked();
                let resumed = s.paused && on;
                s.paused = !on;
                resumed
            };
            if resumed {
                a.publish_logs();
            }
        });
        let a = self.clone();
        ui.on_logs_open_filters(move || a.open_log_filters());
        let a = self.clone();
        ui.on_logs_open_menu(move || a.open_log_menu());
        // The row's own item: a paused list keeps drawing records already trimmed.
        let w = ui.as_weak();
        ui.on_logs_open(move |id| {
            let Some(ui) = w.upgrade() else { return };
            if let Some(item) = ui.get_logs().iter().find(|l| l.id == id) {
                ui.set_log_detail(item);
                ui.set_log_detail_open(true);
            }
        });
        let a = self.clone();
        let w = ui.as_weak();
        ui.on_logs_copy(move |id| {
            let Some(ui) = w.upgrade() else { return };
            let shown = ui.get_log_detail();
            let item = if shown.id == id {
                Some(shown)
            } else {
                ui.get_logs().iter().find(|l| l.id == id)
            };
            if let Some(l) = item {
                a.copy_to_clipboard(logs::copy_text(&Record {
                    level: l.level.to_string(),
                    date_time: l.time.to_string(),
                    payload: l.text.to_string(),
                }));
            }
        });
    }

    pub(crate) fn copy_to_clipboard(self: &Arc<Self>, text: String) {
        self.spawn(move |app| {
            match app
                .shell_bridge()
                .and_then(|b| b.shell("clipboard.set", json!({"text": text}), crate::CALL))
            {
                Ok(_) => app.toast("复制成功"),
                Err(e) => app.toast(e),
            }
        });
    }

    /// One Core log entry: {"level", "time" (ms), "text"}.
    /// `commonPrint.log`: the app's own line among the Core's, marked `[APP]`.
    pub(crate) fn app_log(self: &Arc<Self>, level: &str, text: impl AsRef<str>) {
        let line = format!("[APP] {}", text.as_ref());
        self.push_log(&serde_json::json!({"level": level, "text": line, "time": now_ms()}));
    }

    pub(crate) fn push_log(self: &Arc<Self>, entry: &Value) {
        let ms = entry.get("time").and_then(Value::as_i64).unwrap_or(0);
        let record = Record {
            level: entry
                .get("level")
                .and_then(Value::as_str)
                .unwrap_or("info")
                .into(),
            date_time: crate::full_time(if ms > 0 { ms } else { now_ms() }),
            payload: entry
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or("")
                .into(),
        };
        let item = log_item(0, &record);
        {
            let mut pending = self.pending_logs.locked();
            pending.push((record, item));
            logs::trim(&mut *pending);
        }
        if self.logs_scheduled.swap(true, Ordering::SeqCst) {
            return;
        }
        let app = self.clone();
        // One UI update per burst: the Core may log hundreds of lines a second.
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(250));
            app.logs_scheduled.store(false, Ordering::SeqCst);
            let batch = std::mem::take(&mut *app.pending_logs.locked());
            let paused = {
                let mut s = app.logs.locked();
                s.extend(batch);
                if !s.paused || s.records.len() > PAUSED_MAX_LOGS {
                    s.trim();
                }
                s.paused
            };
            if !paused {
                app.publish_logs();
            }
        });
    }

    /// The list newest first (the reversed `RecordFeedList`), the offered levels and the
    /// picked ones.
    pub(crate) fn publish_logs(self: &Arc<Self>) {
        let (items, offered, picked) = {
            let mut s = self.logs.locked();
            if !s.shown {
                s.stale = true;
                return;
            }
            s.stale = false;
            let shown = logs::visible(&s.records, &s.query, &s.levels);
            let items: Vec<LogItem> = shown
                .into_iter()
                .rev()
                .map(|i| s.items[i].clone())
                .collect();
            // An empty list has no scroll to resume from; a new one opens at the newest.
            if items.is_empty() {
                s.paused = false;
            }
            let offered: Vec<SharedString> = logs::offered(&s.records, &s.levels)
                .into_iter()
                .map(Into::into)
                .collect();
            let picked: Vec<SharedString> = s.levels.iter().map(|l| l.as_str().into()).collect();
            (items, offered, picked)
        };
        let items = log_heads(items);
        self.ui(move |ui| {
            let list = ui.get_logs();
            match list.as_any().downcast_ref::<VecModel<LogItem>>() {
                Some(model) => patch_logs(model, items),
                None => ui.set_logs(ModelRc::new(VecModel::from(items))),
            }
            if let Some(m) = crate::requests_app::set_rows(ui.get_log_offered(), offered) {
                ui.set_log_offered(m);
            }
            if let Some(m) = crate::requests_app::set_rows(ui.get_log_filters(), picked) {
                ui.set_log_filters(m);
            }
        });
    }

    pub(crate) fn logs_page_shown(self: &Arc<Self>, page: &str) {
        let stale = {
            let mut s = self.logs.locked();
            s.shown = page == "logs";
            s.shown && s.stale
        };
        if stale {
            self.publish_logs();
        }
    }

    /// `optionMenuItems`: each offered level with a check, kept open while toggling.
    fn open_log_filters(self: &Arc<Self>) {
        let items: Vec<ActionItem> = {
            let s = self.logs.locked();
            logs::offered(&s.records, &s.levels)
                .into_iter()
                .enumerate()
                .map(|(i, l)| ActionItem {
                    id: format!("log-filter:{l}").into(),
                    heading: if i == 0 {
                        "筛选".into()
                    } else {
                        SharedString::new()
                    },
                    label: l.into(),
                    check: true,
                    checked: s.levels.iter().any(|p| p == l),
                    enabled: true,
                    ..Default::default()
                })
                .collect()
        };
        self.show_menu("", items);
    }

    /// `_buildMenuItems`: export, then the log level with its choices.
    fn open_log_menu(self: &Arc<Self>) {
        let level = self.store.locked().state.settings.general.log_level.clone();
        let items = vec![
            ActionItem {
                id: "log-menu:export".into(),
                glyph: "export".into(),
                label: "导出日志".into(),
                enabled: true,
                ..Default::default()
            },
            ActionItem {
                id: "log-menu:level".into(),
                glyph: "sliders".into(),
                label: "日志等级".into(),
                subtitle: level.into(),
                enabled: true,
                ..Default::default()
            },
        ];
        self.ui(|ui| ui.set_choice_anchored(true));
        self.show_choice("", items);
    }

    fn open_log_levels(self: &Arc<Self>) {
        let level = self.store.locked().state.settings.general.log_level.clone();
        let items = logs::LEVELS
            .iter()
            .map(|l| ActionItem {
                id: format!("log-level:{l}").into(),
                label: (*l).into(),
                check: true,
                checked: *l == level,
                enabled: true,
                ..Default::default()
            })
            .collect();
        self.ui(|ui| ui.set_choice_anchored(true));
        self.show_choice("日志等级", items);
    }

    /// `ListItem.options` and the bar's menus: the choices in a menu out of the tapped spot.
    pub(crate) fn show_menu(self: &Arc<Self>, title: &str, items: Vec<ActionItem>) {
        self.ui(|ui| ui.set_choice_anchored(true));
        self.show_choice(title, items);
    }

    pub(crate) fn show_choice(self: &Arc<Self>, title: &str, items: Vec<ActionItem>) {
        let title: SharedString = title.into();
        self.ui(move |ui| {
            ui.set_choice_title(title);
            ui.set_choice_items(ModelRc::new(VecModel::from(items)));
            ui.set_choice_open(true);
        });
    }

    pub(crate) fn logs_picked(self: &Arc<Self>, key: &str, value: &str) -> bool {
        match (key, value) {
            ("log-filter", level) => {
                logs::toggle(&mut self.logs.locked().levels, level);
                self.publish_logs();
                self.open_log_filters();
            }
            ("log-menu", "export") => self.export_logs(),
            ("log-menu", "level") => self.open_log_levels(),
            ("log-level", level) => {
                let level = level.to_string();
                self.update_general(Effect::Patch, move |g| g.log_level = level);
            }
            _ => return false,
        }
        true
    }

    /// `Logs.exportLogs`: every record, written to a file the user saves.
    fn export_logs(self: &Arc<Self>) {
        let text = logs::export_text(&self.logs.locked().records);
        let date = crate::full_time(now_ms());
        let name = logs::file_name("SeasonCat", &date[..10.min(date.len())]);
        // Each export its own file: a second tap must not overwrite or remove the first's.
        static EXPORTS: AtomicU64 = AtomicU64::new(0);
        let n = EXPORTS.fetch_add(1, Ordering::SeqCst);
        let path = self.store.locked().dir.join(format!("logs.export.{n}.log"));
        self.spawn(move |app| {
            if let Err(e) = std::fs::write(&path, text) {
                app.alert("导出日志", e.to_string());
                return;
            }
            let r = app.shell_bridge().and_then(|b| {
                b.shell(
                    "file.save",
                    json!({"src": path.to_string_lossy(), "name": name}),
                    Duration::from_secs(3600),
                )
            });
            let _ = std::fs::remove_file(&path);
            match r {
                Ok(r) if r.get("cancelled").and_then(Value::as_bool) == Some(true) => {}
                Ok(_) => app.alert("提示", "导出成功"),
                Err(e) => app.alert("导出日志", e),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(ids: &[i32]) -> Vec<LogItem> {
        ids.iter()
            .map(|&id| LogItem {
                id,
                ..Default::default()
            })
            .collect()
    }

    fn ids(model: &VecModel<LogItem>) -> Vec<i32> {
        model.iter().map(|l| l.id).collect()
    }

    #[test]
    fn new_logs_go_on_top_and_trimmed_ones_leave_the_bottom() {
        let model = VecModel::from(rows(&[3, 2, 1, 0]));
        patch_logs(&model, rows(&[5, 4, 3, 2]));
        assert_eq!(ids(&model), [5, 4, 3, 2]);
        patch_logs(&model, rows(&[4, 2]));
        assert_eq!(ids(&model), [4, 2]);
        patch_logs(&model, rows(&[]));
        assert!(ids(&model).is_empty());
    }

    #[test]
    fn a_new_log_in_the_same_minute_takes_the_header_off_the_one_below() {
        let at = |id: i32, minute: &str| LogItem {
            id,
            minute: minute.into(),
            ..Default::default()
        };
        let model = VecModel::from(log_heads(vec![at(1, "17:30"), at(0, "17:29")]));
        let heads = |m: &VecModel<LogItem>| m.iter().map(|l| l.head).collect::<Vec<_>>();
        assert_eq!(heads(&model), [true, true]);
        patch_logs(
            &model,
            log_heads(vec![at(2, "17:30"), at(1, "17:30"), at(0, "17:29")]),
        );
        assert_eq!(ids(&model), [2, 1, 0]);
        assert_eq!(heads(&model), [true, false, true]);
    }

    #[test]
    fn an_item_keeps_its_id_across_trims() {
        let mut s = LogsState::default();
        let batch =
            |n: usize| -> Vec<(Record, LogItem)> { (0..n).map(|_| Default::default()).collect() };
        s.extend(batch(logs::MAX_LOGS + 2));
        s.trim();
        assert_eq!(s.items.len(), logs::MAX_LOGS);
        assert_eq!(s.items[0].id, 2);
        s.clear();
        s.extend(batch(1));
        assert_eq!(s.items[0].id as usize, logs::MAX_LOGS + 2);
    }
}
